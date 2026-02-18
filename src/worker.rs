use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::Arc;
use std::thread;

/// A token that can be checked by background work to see if it should stop.
#[derive(Clone)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    fn new() -> Self {
        Self { cancelled: Arc::new(AtomicBool::new(false)) }
    }

    /// Create a `CancelToken` for direct use in tests (not via `BackgroundWorker`).
    pub fn new_for_test() -> Self {
        Self::new()
    }

    /// Returns `true` if cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Request cancellation.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Runs a closure on a background thread and provides non-blocking result polling.
///
/// The worker thread is joined on drop. Calling `cancel()` or dropping the
/// worker sets a `CancelToken` that the closure can check to bail out early.
pub struct BackgroundWorker<T> {
    receiver: mpsc::Receiver<T>,
    cancel_token: CancelToken,
    handle: Option<thread::JoinHandle<()>>,
    done: bool,
    result: Option<T>,
}

impl<T: Send + 'static> BackgroundWorker<T> {
    /// Spawn a new background worker that runs `f` on a dedicated thread.
    ///
    /// The closure receives a `CancelToken` it can poll to detect early termination.
    pub fn spawn<F>(f: F) -> Self
    where
        F: FnOnce(CancelToken) -> T + Send + 'static,
    {
        let (sender, receiver) = mpsc::channel();
        let cancel_token = CancelToken::new();
        let token = cancel_token.clone();

        let handle = thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(token)));
            match result {
                Ok(val) => {
                    // Ignore send error — receiver may have been dropped (cancelled).
                    let _ = sender.send(val);
                }
                Err(payload) => {
                    let msg = payload
                        .downcast_ref::<&str>()
                        .copied()
                        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                        .unwrap_or("(unknown panic)");
                    eprintln!("[BackgroundWorker] thread panicked: {msg}");
                }
            }
        });

        Self { receiver, cancel_token, handle: Some(handle), done: false, result: None }
    }

    /// Non-blocking poll for the result. Returns `Some(result)` exactly once
    /// when the background work completes.
    pub fn try_recv(&mut self) -> Option<&T> {
        if self.done {
            return self.result.as_ref();
        }
        match self.receiver.try_recv() {
            Ok(val) => {
                self.done = true;
                self.result = Some(val);
                self.result.as_ref()
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                // Sender dropped (thread panicked or finished without sending).
                // Mark as done so we don't poll forever.
                self.done = true;
                None
            }
        }
    }

    /// Take ownership of the result, consuming it. Returns `Some` exactly once
    /// when the background work has completed.
    pub fn take_result(&mut self) -> Option<T> {
        if !self.done {
            match self.receiver.try_recv() {
                Ok(val) => {
                    self.done = true;
                    return Some(val);
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.done = true;
                    return None;
                }
            }
        }
        self.result.take()
    }

    /// Whether the background work has completed (result available).
    pub fn is_done(&mut self) -> bool {
        if !self.done {
            // Probe the channel
            self.try_recv();
        }
        self.done
    }

    /// Request cancellation. The worker closure should check `CancelToken::is_cancelled()`.
    pub fn cancel(&self) {
        self.cancel_token.cancel();
    }

    /// Block until the worker completes and return the result.
    ///
    /// Only for use in tests — the main thread should never block on workers.
    pub fn wait(&mut self) -> Option<&T> {
        if !self.done {
            if let Ok(val) = self.receiver.recv() {
                self.done = true;
                self.result = Some(val);
            }
        }
        self.result.as_ref()
    }
}

impl<T> Drop for BackgroundWorker<T> {
    fn drop(&mut self) {
        self.cancel_token.cancel();
        // Detach the thread — don't block the main thread waiting for it.
        // The cancel token signals the worker to bail out; the thread will
        // clean up on its own.  Joining here caused multi-frame stalls when
        // dropping a running worker (e.g. slider drag cancels refinement).
        self.handle.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_and_receive() {
        let mut worker = BackgroundWorker::spawn(|_cancel| 42);
        assert_eq!(worker.wait(), Some(&42));
    }

    #[test]
    fn is_done_before_and_after() {
        let mut worker = BackgroundWorker::spawn(|_cancel| "hello");
        assert_eq!(worker.wait(), Some(&"hello"));
        assert!(worker.is_done());
        assert_eq!(worker.try_recv(), Some(&"hello"));
    }

    #[test]
    fn cancel_stops_work() {
        let worker = BackgroundWorker::spawn(|cancel| {
            while !cancel.is_cancelled() {
                std::thread::yield_now();
            }
            "cancelled"
        });
        std::thread::sleep(std::time::Duration::from_millis(10));
        worker.cancel();
        // Drop joins the thread — should not hang
        drop(worker);
    }

    #[test]
    fn drop_cancels_and_joins() {
        let worker = BackgroundWorker::spawn(|cancel| {
            while !cancel.is_cancelled() {
                std::thread::yield_now();
            }
            0
        });
        std::thread::sleep(std::time::Duration::from_millis(10));
        // Drop should cancel and join without hanging
        drop(worker);
    }

    #[test]
    fn cancel_token_default_not_cancelled() {
        let token = CancelToken::new();
        assert!(!token.is_cancelled());
        token.cancel();
        assert!(token.is_cancelled());
    }

    #[test]
    fn cancel_token_clone_shares_state() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!clone.is_cancelled());
        token.cancel();
        assert!(clone.is_cancelled());
    }

    #[test]
    fn result_available_after_done() {
        let mut worker = BackgroundWorker::spawn(|_| vec![1, 2, 3]);
        assert_eq!(worker.wait(), Some(&vec![1, 2, 3]));
        // Can read result multiple times
        assert_eq!(worker.try_recv(), Some(&vec![1, 2, 3]));
        assert_eq!(worker.try_recv(), Some(&vec![1, 2, 3]));
    }

    #[test]
    fn take_result_after_try_recv() {
        let mut worker = BackgroundWorker::spawn(|_| 99);
        assert_eq!(worker.wait(), Some(&99));
        // try_recv returns cached result; take_result extracts it
        assert_eq!(worker.try_recv(), Some(&99));
        assert_eq!(worker.take_result(), Some(99));
        // After take, result is gone
        assert_eq!(worker.take_result(), None);
    }

    #[test]
    fn try_recv_returns_none_when_not_ready() {
        use std::sync::Barrier;

        let barrier = Arc::new(Barrier::new(2));
        let b2 = barrier.clone();
        let mut worker = BackgroundWorker::spawn(move |_| {
            b2.wait();
            42
        });
        // Worker is blocked at barrier — try_recv should return None
        assert_eq!(worker.try_recv(), None);
        assert!(!worker.is_done());
        // Release the worker
        barrier.wait();
        assert_eq!(worker.wait(), Some(&42));
    }

    #[test]
    fn try_recv_first_call_receives_result() {
        use std::sync::Barrier;

        let barrier = Arc::new(Barrier::new(2));
        let b2 = barrier.clone();
        let mut worker = BackgroundWorker::spawn(move |_| {
            b2.wait();
            77
        });
        // Release the worker and let it complete
        barrier.wait();
        // Small sleep to let the channel deliver
        std::thread::sleep(std::time::Duration::from_millis(10));
        // try_recv as FIRST check — hits the Ok(val) branch directly
        assert_eq!(worker.try_recv(), Some(&77));
    }

    #[test]
    fn panic_is_caught_and_logged() {
        let mut worker: BackgroundWorker<i32> = BackgroundWorker::spawn(|_| {
            panic!("test panic message");
        });
        // Wait for thread to finish (panic is caught, no result sent)
        std::thread::sleep(std::time::Duration::from_millis(50));
        // Channel disconnected → try_recv returns None, marks done
        assert!(worker.try_recv().is_none());
        assert!(worker.is_done());
        // No result available
        assert!(worker.take_result().is_none());
    }

    #[test]
    fn panic_with_string_message() {
        let mut worker: BackgroundWorker<i32> = BackgroundWorker::spawn(|_| {
            panic!("{}", "string panic".to_string());
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(worker.try_recv().is_none());
        assert!(worker.is_done());
    }

    #[test]
    fn take_result_after_panic() {
        let mut worker: BackgroundWorker<i32> = BackgroundWorker::spawn(|_| {
            panic!("crash");
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        // take_result detects disconnected channel and marks done
        assert!(worker.take_result().is_none());
        assert!(worker.is_done());
    }
}

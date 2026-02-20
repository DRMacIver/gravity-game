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

/// Runs a closure on a background thread that can send multiple results progressively.
///
/// Unlike `BackgroundWorker` which returns a single value, the closure receives
/// a `Sender<T>` and can send results as they become available. The consumer
/// drains all pending results each frame via `drain_available()`.
pub struct ProgressiveWorker<T> {
    receiver: mpsc::Receiver<T>,
    cancel_token: CancelToken,
    handle: Option<thread::JoinHandle<()>>,
    done: bool,
    stashed: Vec<T>,
}

impl<T: Send + 'static> ProgressiveWorker<T> {
    /// Spawn a new progressive worker.
    ///
    /// The closure receives a `CancelToken` and a `Sender<T>` to stream results.
    pub fn spawn<F>(f: F) -> Self
    where
        F: FnOnce(CancelToken, mpsc::Sender<T>) + Send + 'static,
    {
        let (sender, receiver) = mpsc::channel();
        let cancel_token = CancelToken::new();
        let token = cancel_token.clone();

        let handle = thread::spawn(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(token, sender)));
            if let Err(payload) = result {
                let msg = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("(unknown panic)");
                eprintln!("[ProgressiveWorker] thread panicked: {msg}");
            }
        });

        Self { receiver, cancel_token, handle: Some(handle), done: false, stashed: Vec::new() }
    }

    /// Non-blocking drain of all pending results.
    pub fn drain_available(&mut self) -> Vec<T> {
        let mut results = std::mem::take(&mut self.stashed);
        loop {
            match self.receiver.try_recv() {
                Ok(val) => results.push(val),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.done = true;
                    break;
                }
            }
        }
        results
    }

    /// Whether the worker thread has finished (sender dropped or thread exited).
    pub fn is_done(&mut self) -> bool {
        if !self.done {
            match self.receiver.try_recv() {
                Ok(val) => {
                    self.stashed.push(val);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.done = true;
                }
            }
        }
        self.done
    }

    /// Request cancellation.
    pub fn cancel(&self) {
        self.cancel_token.cancel();
    }
}

impl<T> Drop for ProgressiveWorker<T> {
    fn drop(&mut self) {
        self.cancel_token.cancel();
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

    // --- ProgressiveWorker tests ---

    #[test]
    fn progressive_send_multiple() {
        let mut worker = ProgressiveWorker::spawn(|_cancel, sender| {
            for i in 0..5 {
                sender.send(i).unwrap();
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        let results = worker.drain_available();
        assert_eq!(results, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn progressive_drain_empty_returns_empty() {
        let mut worker = ProgressiveWorker::spawn(|cancel, _sender: mpsc::Sender<i32>| {
            while !cancel.is_cancelled() {
                std::thread::yield_now();
            }
        });
        // Let thread start executing the loop body before draining
        std::thread::sleep(std::time::Duration::from_millis(10));
        let results = worker.drain_available();
        assert!(results.is_empty());
        worker.cancel();
    }

    #[test]
    fn progressive_is_done_after_sender_dropped() {
        let mut worker = ProgressiveWorker::spawn(|_cancel, sender| {
            sender.send(1).unwrap();
            drop(sender);
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        worker.drain_available();
        assert!(worker.is_done());
    }

    #[test]
    fn progressive_is_done_detects_disconnected() {
        // Sender drops immediately without sending anything.
        // is_done() should detect Disconnected on the empty channel.
        let mut worker = ProgressiveWorker::spawn(|_cancel, sender: mpsc::Sender<i32>| {
            drop(sender);
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        // Call is_done() directly (not drain_available) to hit the Disconnected arm
        assert!(worker.is_done());
    }

    #[test]
    fn progressive_is_done_preserves_stashed_values() {
        let mut worker = ProgressiveWorker::spawn(|_cancel, sender| {
            sender.send(42).unwrap();
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        // is_done probes channel — may receive the value and stash it
        let _done = worker.is_done();
        // drain_available should include any stashed values
        let results = worker.drain_available();
        assert!(results.contains(&42));
    }

    #[test]
    fn progressive_cancel_stops_work() {
        let mut worker = ProgressiveWorker::spawn(|cancel, sender: mpsc::Sender<i32>| {
            let mut i = 0;
            while !cancel.is_cancelled() {
                let _ = sender.send(i);
                i += 1;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(30));
        worker.cancel();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let results = worker.drain_available();
        assert!(!results.is_empty());
        assert!(worker.is_done());
    }

    #[test]
    fn progressive_drop_cancels() {
        let token = CancelToken::new();
        let t2 = token.clone();
        let worker = ProgressiveWorker::spawn(move |cancel, _sender: mpsc::Sender<()>| {
            while !cancel.is_cancelled() {
                std::thread::yield_now();
            }
            t2.cancel();
        });
        // Let thread start executing the loop body before dropping
        std::thread::sleep(std::time::Duration::from_millis(10));
        drop(worker);
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(token.is_cancelled());
    }

    #[test]
    fn progressive_incremental_drain() {
        use std::sync::Barrier;

        let b1 = Arc::new(Barrier::new(2));
        let b2 = Arc::new(Barrier::new(2));
        let b1c = b1.clone();
        let b2c = b2.clone();
        let mut worker = ProgressiveWorker::spawn(move |_cancel, sender| {
            sender.send(1).unwrap();
            sender.send(2).unwrap();
            b1c.wait();
            b2c.wait();
            sender.send(3).unwrap();
        });
        b1.wait();
        let batch1 = worker.drain_available();
        assert_eq!(batch1, vec![1, 2]);
        b2.wait();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let batch2 = worker.drain_available();
        assert_eq!(batch2, vec![3]);
    }

    #[test]
    fn progressive_panic_handled() {
        let mut worker: ProgressiveWorker<i32> = ProgressiveWorker::spawn(|_cancel, _sender| {
            panic!("progressive panic");
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        let results = worker.drain_available();
        assert!(results.is_empty());
        assert!(worker.is_done());
    }
}

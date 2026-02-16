use macroquad::prelude::*;
use std::collections::HashSet;

#[allow(missing_docs)]
/// Snapshot of all input state for one frame.
///
/// In production, call [`InputState::capture`] once per frame to read from
/// macroquad.  In tests, build synthetic input with [`InputState::empty`] and
/// the `with_*` builder methods.
pub struct InputState {
    keys_pressed: HashSet<KeyCode>,
    keys_down: HashSet<KeyCode>,
    mouse_pos: (f32, f32),
    mouse_btn_pressed: HashSet<MouseButton>,
    mouse_btn_down: HashSet<MouseButton>,
    mouse_btn_released: HashSet<MouseButton>,
    scroll_y: f32,
    dt: f32,
    typed_chars: Vec<char>,
}

/// All `KeyCode` variants the game listens for.
const CHECKED_KEYS: &[KeyCode] = &[
    KeyCode::W,
    KeyCode::A,
    KeyCode::S,
    KeyCode::D,
    KeyCode::Up,
    KeyCode::Down,
    KeyCode::Left,
    KeyCode::Right,
    KeyCode::Space,
    KeyCode::Equal,
    KeyCode::KpAdd,
    KeyCode::Minus,
    KeyCode::KpSubtract,
    KeyCode::Escape,
    KeyCode::Tab,
    KeyCode::Enter,
    KeyCode::R,
    KeyCode::O,
    KeyCode::Key1,
    KeyCode::Key2,
    KeyCode::Key3,
    KeyCode::Key4,
    KeyCode::Key5,
    KeyCode::Key6,
    KeyCode::Key7,
    KeyCode::Key8,
    KeyCode::Key9,
    KeyCode::N,
    KeyCode::C,
    KeyCode::LeftShift,
    KeyCode::RightShift,
    KeyCode::LeftControl,
    KeyCode::RightControl,
    KeyCode::LeftSuper,
    KeyCode::RightSuper,
    KeyCode::F5,
    KeyCode::Backspace,
    KeyCode::Delete,
];

const CHECKED_BUTTONS: &[MouseButton] = &[MouseButton::Left, MouseButton::Right];

#[allow(missing_docs)]
impl InputState {
    /// Capture real input from macroquad (production path).
    pub fn capture() -> Self {
        let keys_pressed: HashSet<KeyCode> =
            CHECKED_KEYS.iter().copied().filter(|&k| is_key_pressed(k)).collect();
        let keys_down: HashSet<KeyCode> =
            CHECKED_KEYS.iter().copied().filter(|&k| is_key_down(k)).collect();
        let mouse_btn_pressed: HashSet<MouseButton> =
            CHECKED_BUTTONS.iter().copied().filter(|&b| is_mouse_button_pressed(b)).collect();
        let mouse_btn_down: HashSet<MouseButton> =
            CHECKED_BUTTONS.iter().copied().filter(|&b| is_mouse_button_down(b)).collect();
        let mouse_btn_released: HashSet<MouseButton> =
            CHECKED_BUTTONS.iter().copied().filter(|&b| is_mouse_button_released(b)).collect();

        let typed_chars = std::iter::from_fn(get_char_pressed).collect();

        Self {
            keys_pressed,
            keys_down,
            mouse_pos: mouse_position(),
            mouse_btn_pressed,
            mouse_btn_down,
            mouse_btn_released,
            scroll_y: mouse_wheel().1,
            dt: get_frame_time(),
            typed_chars,
        }
    }

    /// Empty input snapshot (test path).
    pub fn empty(dt: f32) -> Self {
        Self {
            keys_pressed: HashSet::new(),
            keys_down: HashSet::new(),
            mouse_pos: (0.0, 0.0),
            mouse_btn_pressed: HashSet::new(),
            mouse_btn_down: HashSet::new(),
            mouse_btn_released: HashSet::new(),
            scroll_y: 0.0,
            dt,
            typed_chars: Vec::new(),
        }
    }

    pub fn is_key_pressed(&self, key: KeyCode) -> bool {
        self.keys_pressed.contains(&key)
    }

    pub fn is_key_down(&self, key: KeyCode) -> bool {
        self.keys_down.contains(&key)
    }

    pub fn is_mouse_button_pressed(&self, btn: MouseButton) -> bool {
        self.mouse_btn_pressed.contains(&btn)
    }

    pub fn is_mouse_button_down(&self, btn: MouseButton) -> bool {
        self.mouse_btn_down.contains(&btn)
    }

    pub fn is_mouse_button_released(&self, btn: MouseButton) -> bool {
        self.mouse_btn_released.contains(&btn)
    }

    pub const fn mouse_position(&self) -> (f32, f32) {
        self.mouse_pos
    }

    pub const fn mouse_wheel_y(&self) -> f32 {
        self.scroll_y
    }

    pub const fn frame_time(&self) -> f32 {
        self.dt
    }

    pub fn typed_chars(&self) -> &[char] {
        &self.typed_chars
    }

    /// Returns true if any modifier key (Shift, Ctrl, Cmd/Super) is held.
    /// Used to suppress WASD panning during system shortcuts like Cmd-Shift-S.
    pub fn has_modifier(&self) -> bool {
        self.keys_down.contains(&KeyCode::LeftShift)
            || self.keys_down.contains(&KeyCode::RightShift)
            || self.keys_down.contains(&KeyCode::LeftControl)
            || self.keys_down.contains(&KeyCode::RightControl)
            || self.keys_down.contains(&KeyCode::LeftSuper)
            || self.keys_down.contains(&KeyCode::RightSuper)
    }

    // Builder methods for tests

    #[must_use]
    pub fn with_key_pressed(mut self, key: KeyCode) -> Self {
        self.keys_pressed.insert(key);
        self.keys_down.insert(key);
        self
    }

    #[must_use]
    pub fn with_key_down(mut self, key: KeyCode) -> Self {
        self.keys_down.insert(key);
        self
    }

    #[must_use]
    pub const fn with_mouse_pos(mut self, x: f32, y: f32) -> Self {
        self.mouse_pos = (x, y);
        self
    }

    #[must_use]
    pub fn with_mouse_btn_pressed(mut self, btn: MouseButton) -> Self {
        self.mouse_btn_pressed.insert(btn);
        self.mouse_btn_down.insert(btn);
        self
    }

    #[must_use]
    pub fn with_mouse_btn_down(mut self, btn: MouseButton) -> Self {
        self.mouse_btn_down.insert(btn);
        self
    }

    #[must_use]
    pub fn with_mouse_btn_released(mut self, btn: MouseButton) -> Self {
        self.mouse_btn_released.insert(btn);
        self
    }

    #[must_use]
    pub const fn with_scroll_y(mut self, y: f32) -> Self {
        self.scroll_y = y;
        self
    }

    #[must_use]
    pub fn with_typed_chars(mut self, chars: Vec<char>) -> Self {
        self.typed_chars = chars;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_empty_has_no_input() {
        let input = InputState::empty(0.016);
        assert!(!input.is_key_pressed(KeyCode::W));
        assert!(!input.is_key_down(KeyCode::W));
        assert!(!input.is_mouse_button_pressed(MouseButton::Left));
        assert!(!input.is_mouse_button_down(MouseButton::Left));
        assert!(!input.is_mouse_button_released(MouseButton::Left));
        assert_eq!(input.mouse_position(), (0.0, 0.0));
        assert!((input.mouse_wheel_y() - 0.0).abs() < f32::EPSILON);
        assert!((input.frame_time() - 0.016).abs() < f32::EPSILON);
    }

    #[test]
    fn test_with_key_pressed() {
        let input = InputState::empty(0.016).with_key_pressed(KeyCode::Enter);
        assert!(input.is_key_pressed(KeyCode::Enter));
        assert!(input.is_key_down(KeyCode::Enter));
        assert!(!input.is_key_pressed(KeyCode::Space));
    }

    #[test]
    fn test_with_key_down() {
        let input = InputState::empty(0.016).with_key_down(KeyCode::W);
        assert!(!input.is_key_pressed(KeyCode::W));
        assert!(input.is_key_down(KeyCode::W));
    }

    #[test]
    fn test_with_mouse_pos() {
        let input = InputState::empty(0.016).with_mouse_pos(100.0, 200.0);
        assert_eq!(input.mouse_position(), (100.0, 200.0));
    }

    #[test]
    fn test_with_mouse_btn_pressed() {
        let input = InputState::empty(0.016).with_mouse_btn_pressed(MouseButton::Left);
        assert!(input.is_mouse_button_pressed(MouseButton::Left));
        assert!(input.is_mouse_button_down(MouseButton::Left));
        assert!(!input.is_mouse_button_released(MouseButton::Left));
    }

    #[test]
    fn test_with_mouse_btn_down() {
        let input = InputState::empty(0.016).with_mouse_btn_down(MouseButton::Right);
        assert!(!input.is_mouse_button_pressed(MouseButton::Right));
        assert!(input.is_mouse_button_down(MouseButton::Right));
    }

    #[test]
    fn test_with_mouse_btn_released() {
        let input = InputState::empty(0.016).with_mouse_btn_released(MouseButton::Left);
        assert!(input.is_mouse_button_released(MouseButton::Left));
        assert!(!input.is_mouse_button_down(MouseButton::Left));
    }

    #[test]
    fn test_with_scroll_y() {
        let input = InputState::empty(0.016).with_scroll_y(1.0);
        assert!((input.mouse_wheel_y() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_builder_chaining() {
        let input = InputState::empty(0.1)
            .with_key_pressed(KeyCode::W)
            .with_key_down(KeyCode::A)
            .with_mouse_pos(50.0, 60.0)
            .with_scroll_y(-1.0);
        assert!(input.is_key_pressed(KeyCode::W));
        assert!(input.is_key_down(KeyCode::A));
        assert_eq!(input.mouse_position(), (50.0, 60.0));
        assert!((input.mouse_wheel_y() - -1.0).abs() < f32::EPSILON);
        assert!((input.frame_time() - 0.1).abs() < f32::EPSILON);
    }

    #[test]
    fn test_with_typed_chars() {
        let input = InputState::empty(0.016).with_typed_chars(vec!['a', 'b', 'c']);
        assert_eq!(input.typed_chars(), &['a', 'b', 'c']);
    }

    #[test]
    fn test_typed_chars_empty_by_default() {
        let input = InputState::empty(0.016);
        assert!(input.typed_chars().is_empty());
    }

    #[test]
    fn test_has_modifier_empty() {
        let input = InputState::empty(0.016);
        assert!(!input.has_modifier());
    }

    #[test]
    fn test_has_modifier_shift() {
        let input = InputState::empty(0.016).with_key_down(KeyCode::LeftShift);
        assert!(input.has_modifier());
        let input = InputState::empty(0.016).with_key_down(KeyCode::RightShift);
        assert!(input.has_modifier());
    }

    #[test]
    fn test_has_modifier_control() {
        let input = InputState::empty(0.016).with_key_down(KeyCode::LeftControl);
        assert!(input.has_modifier());
        let input = InputState::empty(0.016).with_key_down(KeyCode::RightControl);
        assert!(input.has_modifier());
    }

    #[test]
    fn test_has_modifier_super() {
        let input = InputState::empty(0.016).with_key_down(KeyCode::LeftSuper);
        assert!(input.has_modifier());
        let input = InputState::empty(0.016).with_key_down(KeyCode::RightSuper);
        assert!(input.has_modifier());
    }
}

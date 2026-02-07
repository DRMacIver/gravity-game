//! Integration tests for `gravity_game`.

#[test]
fn test_version_exists() {
    assert!(!gravity_game::VERSION.is_empty());
}

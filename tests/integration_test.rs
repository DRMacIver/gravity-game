//! Integration tests for gravity_game.

use gravity_game::greet;

#[test]
fn integration_test_greet() {
    let result = greet("Integration");
    assert!(result.contains("Integration"));
}

use glam::DVec2;

use crate::game::{Game, GameState};

/// Steps in the guided tutorial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TutorialStep {
    Welcome,
    MapNavigation,
    SelectBody,
    LaunchTransfer,
    TimeWarp,
    ArrivalAndTrading,
    CheckEvents,
    Upgrades,
    Complete,
}

impl TutorialStep {
    const ALL: &'static [Self] = &[
        Self::Welcome,
        Self::MapNavigation,
        Self::SelectBody,
        Self::LaunchTransfer,
        Self::TimeWarp,
        Self::ArrivalAndTrading,
        Self::CheckEvents,
        Self::Upgrades,
        Self::Complete,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|&s| s == self).unwrap_or(0)
    }

    fn next(self) -> Self {
        let idx = self.index();
        if idx + 1 < Self::ALL.len() {
            Self::ALL[idx + 1]
        } else {
            Self::Complete
        }
    }
}

/// State for the tutorial system.
pub struct TutorialState {
    pub step: TutorialStep,
    pub step_timer: f64,
    pub initial_camera: DVec2,
}

impl TutorialState {
    pub const fn new(camera_pos: DVec2) -> Self {
        Self { step: TutorialStep::Welcome, step_timer: 0.0, initial_camera: camera_pos }
    }

    /// Check if the current step's advancement condition is met.
    pub fn check_advance(&self, game: &Game) -> bool {
        match self.step {
            TutorialStep::Welcome => self.step_timer > 2.0,
            TutorialStep::MapNavigation => {
                let moved = game.camera.center.distance(self.initial_camera) > 1e8;
                moved && self.step_timer > 1.0
            }
            TutorialStep::SelectBody => game.selected_body.is_some(),
            TutorialStep::LaunchTransfer => matches!(game.state, GameState::InTransit { .. }),
            TutorialStep::TimeWarp => game.time_warp > 1.0,
            TutorialStep::ArrivalAndTrading => game.ship.cargo_mass() > 0.0,
            TutorialStep::CheckEvents => !game.active_missions.is_empty(),
            TutorialStep::Upgrades => self.step_timer > 3.0,
            TutorialStep::Complete => false,
        }
    }

    /// Advance to the next tutorial step.
    pub fn advance(&mut self) {
        if self.step != TutorialStep::Complete {
            self.step = self.step.next();
            self.step_timer = 0.0;
        }
    }

    /// Get instruction text for the current step.
    pub const fn instruction_text(&self) -> &'static str {
        match self.step {
            TutorialStep::Welcome => "Welcome to Gravity! A space trading adventure awaits.",
            TutorialStep::MapNavigation => "Use WASD to pan the map and scroll to zoom.",
            TutorialStep::SelectBody => "Click an inhabited body (bright dot) to select it.",
            TutorialStep::LaunchTransfer => {
                "Press Enter to see transfer options, then Enter again to launch."
            }
            TutorialStep::TimeWarp => "Press +/= to speed up time, - to slow down.",
            TutorialStep::ArrivalAndTrading => "You've arrived! Buy resources with B, sell with S.",
            TutorialStep::CheckEvents => "Press Tab to see Events. Accept a mission!",
            TutorialStep::Upgrades => {
                "Press Tab to see Upgrades. Upgrade your ship when you can afford it."
            }
            TutorialStep::Complete => "Tutorial complete! Press Escape to return to menu.",
        }
    }

    /// Get optional hint text for the current step.
    pub const fn hint_text(&self) -> Option<&'static str> {
        match self.step {
            TutorialStep::Welcome => Some("Press Enter to continue."),
            TutorialStep::MapNavigation => Some("You can also right-click and drag to pan."),
            TutorialStep::SelectBody => Some("Look for dots with a small green marker."),
            TutorialStep::LaunchTransfer => {
                Some("Choose an affordable option (not red) and press Enter.")
            }
            TutorialStep::TimeWarp => Some("Higher warp speeds up travel significantly."),
            TutorialStep::ArrivalAndTrading => Some("Use keys 1-4 to change trade amounts."),
            TutorialStep::CheckEvents => Some("Missions reward credits on completion."),
            TutorialStep::Upgrades | TutorialStep::Complete => None,
        }
    }

    /// Current step number (1-indexed for display).
    pub fn step_number(&self) -> u32 {
        self.step.index() as u32 + 1
    }

    /// Total number of tutorial steps.
    #[allow(clippy::unused_self)]
    pub const fn total_steps(&self) -> u32 {
        TutorialStep::ALL.len() as u32
    }

    /// Whether the tutorial is complete.
    pub fn is_complete(&self) -> bool {
        self.step == TutorialStep::Complete
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::economy::Resource;
    use crate::events::{EventType, Mission};

    #[test]
    fn test_new_tutorial_state() {
        let tut = TutorialState::new(DVec2::ZERO);
        assert_eq!(tut.step, TutorialStep::Welcome);
        assert!((tut.step_timer - 0.0).abs() < 0.001);
        assert_eq!(tut.initial_camera, DVec2::ZERO);
    }

    #[test]
    fn test_step_progression() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        assert_eq!(tut.step, TutorialStep::Welcome);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::MapNavigation);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::SelectBody);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::LaunchTransfer);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::TimeWarp);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::ArrivalAndTrading);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::CheckEvents);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::Upgrades);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::Complete);
    }

    #[test]
    fn test_advance_from_complete_stays() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        tut.step = TutorialStep::Complete;
        tut.advance();
        assert_eq!(tut.step, TutorialStep::Complete);
    }

    #[test]
    fn test_step_timer_resets() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        tut.step_timer = 5.0;
        tut.advance();
        assert!((tut.step_timer - 0.0).abs() < 0.001);
    }

    #[test]
    fn test_instruction_text_nonempty() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        for _ in 0..TutorialStep::ALL.len() {
            assert!(!tut.instruction_text().is_empty());
            tut.advance();
        }
    }

    #[test]
    fn test_step_number_and_total() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        assert_eq!(tut.step_number(), 1);
        assert_eq!(tut.total_steps(), 9);
        tut.advance();
        assert_eq!(tut.step_number(), 2);
    }

    #[test]
    fn test_is_complete() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        assert!(!tut.is_complete());
        tut.step = TutorialStep::Complete;
        assert!(tut.is_complete());
    }

    #[test]
    fn test_welcome_advances_on_timer() {
        let game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        assert!(!tut.check_advance(&game));
        tut.step_timer = 3.0;
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_map_navigation_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::MapNavigation;
        tut.step_timer = 2.0;
        // Haven't moved
        assert!(!tut.check_advance(&game));
        // Move camera far enough
        game.camera.center.x += 5e8;
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_map_navigation_needs_timer() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::MapNavigation;
        tut.step_timer = 0.5;
        game.camera.center.x += 5e8;
        // Moved but timer too short
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_select_body_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::SelectBody;
        assert!(!tut.check_advance(&game));
        game.selected_body = Some(5);
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_launch_transfer_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::LaunchTransfer;
        assert!(!tut.check_advance(&game));

        // Set up transit
        game.ship.exhaust_velocity = 500_000.0;
        game.ship.fuel_capacity = 100_000.0;
        game.ship.fuel = 100_000.0;
        let inhabited = game.system.inhabited_indices();
        let dest = *inhabited.iter().find(|&&i| Some(i) != game.docked_at).unwrap();
        game.select_destination(dest);
        game.launch_transfer();
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_time_warp_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::TimeWarp;
        assert!(!tut.check_advance(&game));
        game.time_warp = 2.0;
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_arrival_trading_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::ArrivalAndTrading;
        assert!(!tut.check_advance(&game));
        game.ship.add_cargo(Resource::Water, 50.0);
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_check_events_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::CheckEvents;
        assert!(!tut.check_advance(&game));
        game.active_missions.push(Mission {
            description: "test".to_string(),
            event_type: EventType::Passenger { destination: 5, reward: 1000.0 },
            accepted_time: 0.0,
        });
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_upgrades_advance() {
        let game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::Upgrades;
        assert!(!tut.check_advance(&game));
        tut.step_timer = 4.0;
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_complete_never_advances() {
        let game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::Complete;
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_hint_text_coverage() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        let mut hints_found = 0;
        let mut hints_none = 0;
        for _ in 0..TutorialStep::ALL.len() {
            if tut.hint_text().is_some() {
                hints_found += 1;
            } else {
                hints_none += 1;
            }
            tut.advance();
        }
        assert!(hints_found > 0);
        assert!(hints_none > 0);
    }

    #[test]
    fn test_step_index() {
        assert_eq!(TutorialStep::Welcome.index(), 0);
        assert_eq!(TutorialStep::Complete.index(), 8);
    }

    #[test]
    fn test_step_next_from_last() {
        let next = TutorialStep::Complete.next();
        assert_eq!(next, TutorialStep::Complete);
    }
}

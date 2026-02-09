use glam::DVec2;

use crate::game::{Game, GameState, Modal};
use crate::orbit::AU;

#[allow(missing_docs)]
/// Phase of the tutorial — intro pages, then playing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TutorialPhase {
    Intro(u8),
    Playing,
}

#[allow(missing_docs)]
/// Steps in the guided tutorial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TutorialStep {
    Welcome,
    ViewMarket,
    BuyGoods,
    MapNavigation,
    SelectDestination,
    LaunchTransfer,
    InTransit,
    SellGoods,
    CheckEvents,
    AcceptMission,
    Refuel,
    ViewUpgrades,
    UseSuggestions,
    CompleteMission,
    BuyEngineUpgrade,
    ReachOuterSystem,
    Explore,
    Complete,
}

impl TutorialStep {
    const ALL: &'static [Self] = &[
        Self::Welcome,
        Self::ViewMarket,
        Self::BuyGoods,
        Self::MapNavigation,
        Self::SelectDestination,
        Self::LaunchTransfer,
        Self::InTransit,
        Self::SellGoods,
        Self::CheckEvents,
        Self::AcceptMission,
        Self::Refuel,
        Self::ViewUpgrades,
        Self::UseSuggestions,
        Self::CompleteMission,
        Self::BuyEngineUpgrade,
        Self::ReachOuterSystem,
        Self::Explore,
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

pub const INTRO_PAGES: u8 = 4;

/// Get the text for a tutorial intro page.
pub const fn intro_page_text(page: u8) -> &'static str {
    match page {
        0 => "GRAVITY\n\nYou are a space trader in a small solar system.\nBuy resources at stations where they're cheap,\nfly to stations where they're expensive,\nand sell for profit.",
        1 => "CONTROLS\n\nDrag or WASD to pan the map. Scroll to zoom.\nClick bodies to select destinations.\nPress Enter to launch transfers.\n+/- to speed up or slow down time.",
        2 => "THE PANELS\n\nThe right panel shows Market, Events, Upgrades, and Missions.\nUse Tab to switch between them.\nGreen resources are produced here (cheap to buy).\nYellow resources are consumed here (expensive).",
        _ => "YOUR MISSION\n\nAlpha Station is an Ice Harvester — Water is cheap here (green).\nFly to Beta Colony and sell it there (they need Water — yellow).\nThen explore the system and build your trading empire!\n\nPress Enter to begin.",
    }
}

#[allow(missing_docs)]
/// State for the tutorial system.
pub struct TutorialState {
    pub step: TutorialStep,
    pub step_timer: f64,
    pub initial_camera: DVec2,
    pub phase: TutorialPhase,
    pub esc_timer: f64,
    pub step_credits: f64,
}

#[allow(missing_docs)]
impl TutorialState {
    pub const fn new(camera_pos: DVec2) -> Self {
        Self {
            step: TutorialStep::Welcome,
            step_timer: 0.0,
            initial_camera: camera_pos,
            phase: TutorialPhase::Intro(0),
            esc_timer: 0.0,
            step_credits: 0.0,
        }
    }

    /// Whether the tutorial is in the intro phase.
    pub const fn is_intro(&self) -> bool {
        matches!(self.phase, TutorialPhase::Intro(_))
    }

    /// Advance the intro page, or transition to playing.
    pub fn advance_intro(&mut self) {
        if let TutorialPhase::Intro(page) = self.phase {
            if page + 1 < INTRO_PAGES {
                self.phase = TutorialPhase::Intro(page + 1);
            } else {
                self.phase = TutorialPhase::Playing;
            }
        }
    }

    /// Check if the current step's advancement condition is met.
    pub fn check_advance(&self, game: &Game) -> bool {
        match self.step {
            TutorialStep::Welcome => self.step_timer > 2.0,
            TutorialStep::ViewMarket => {
                matches!(game.active_modal, Some(Modal::Market)) && self.step_timer > 1.0
            }
            TutorialStep::BuyGoods => game.ship.cargo_mass() > 0.0,
            TutorialStep::MapNavigation => {
                let moved = game.camera.center.distance(self.initial_camera) > 1e8;
                moved && self.step_timer > 1.0
            }
            TutorialStep::SelectDestination => {
                matches!(game.state, GameState::TransferSelect { .. })
                    || !game.suggested_transfers.is_empty()
            }
            TutorialStep::LaunchTransfer => matches!(game.state, GameState::InTransit { .. }),
            TutorialStep::InTransit => {
                matches!(game.state, GameState::Docked) && self.step_timer > 0.5
            }
            TutorialStep::SellGoods => {
                matches!(game.state, GameState::Docked) && game.ship.credits > self.step_credits
            }
            TutorialStep::CheckEvents => {
                matches!(game.active_modal, Some(Modal::Missions)) && self.step_timer > 1.0
            }
            TutorialStep::AcceptMission => !game.active_missions.is_empty(),
            TutorialStep::Refuel => game.ship.fuel / game.ship.fuel_capacity > 0.9,
            TutorialStep::ViewUpgrades => {
                matches!(game.active_modal, Some(Modal::Ship)) && self.step_timer > 1.0
            }
            TutorialStep::UseSuggestions => game.show_suggestions,
            TutorialStep::CompleteMission => {
                // Advances when missions_completed increases (tracked via step_credits field)
                game.active_missions.is_empty() && self.step_timer > 0.5
            }
            TutorialStep::BuyEngineUpgrade => game.ship.engine_level >= 2,
            TutorialStep::ReachOuterSystem => {
                // Advance when docked at a body >= 2.5 AU from the star
                if !matches!(game.state, GameState::Docked) {
                    return false;
                }
                game.docked_at.is_some_and(|idx| {
                    game.system.bodies[idx]
                        .orbit
                        .as_ref()
                        .is_some_and(|o| o.semi_major_axis >= AU * 2.5)
                })
            }
            TutorialStep::Explore => self.step_timer > 3.0,
            TutorialStep::Complete => false,
        }
    }

    /// Advance to the next tutorial step, tracking credits.
    pub fn advance_with_credits(&mut self, credits: f64) {
        if self.step != TutorialStep::Complete {
            self.step = self.step.next();
            self.step_timer = 0.0;
            self.step_credits = credits;
        }
    }

    /// Advance to the next tutorial step.
    pub fn advance(&mut self) {
        self.advance_with_credits(0.0);
    }

    /// Get instruction text for the current step.
    pub const fn instruction_text(&self) -> &'static str {
        match self.step {
            TutorialStep::Welcome => {
                "You're a space trader docked at Alpha Station. Let's make some money."
            }
            TutorialStep::ViewMarket => {
                "The Market. Green = produced here (cheap). Yellow = consumed (expensive)."
            }
            TutorialStep::BuyGoods => {
                "Water is cheap here (green = produced). Buy some to sell at Beta Colony!"
            }
            TutorialStep::MapNavigation => {
                "Good. Now find somewhere to sell. Drag or WASD to pan, scroll to zoom."
            }
            TutorialStep::SelectDestination => {
                "Click on a body to plan a route, or press O for suggestions."
            }
            TutorialStep::LaunchTransfer => "Choose a transfer option and press Enter to launch.",
            TutorialStep::InTransit => {
                "You're on your way! Watch your ship follow the transfer orbit."
            }
            TutorialStep::SellGoods => {
                "You've arrived! Water is expensive here (yellow). Sell it for profit!"
            }
            TutorialStep::CheckEvents => {
                "Contracts and opportunities appear in the Events tab. Check it out."
            }
            TutorialStep::AcceptMission => {
                "Accept an event to turn it into an active mission. Boost your income!"
            }
            TutorialStep::Refuel => "Fuel costs 0.5 cr/kg. Press R to top up for longer trips.",
            TutorialStep::ViewUpgrades => {
                "Better engines reach more distant, profitable stations. Check Upgrades."
            }
            TutorialStep::UseSuggestions => {
                "Press O to see affordable destinations sorted by fuel cost."
            }
            TutorialStep::CompleteMission => {
                "Deliver to the mission destination to earn your reward. Use O for routes."
            }
            TutorialStep::BuyEngineUpgrade => {
                "You've earned enough for an engine upgrade! Open Upgrades and buy a better engine."
            }
            TutorialStep::ReachOuterSystem => {
                "Your new engine can reach Gamma Hub! Fly there to unlock high-tech trading."
            }
            TutorialStep::Explore => {
                "You've got the basics! The Profit column shows where to sell each resource."
            }
            TutorialStep::Complete => {
                "Tutorial complete! Check Stats for Trade Empire goals. Esc twice to exit."
            }
        }
    }

    /// Get optional hint text for the current step.
    pub const fn hint_text(&self) -> Option<&'static str> {
        match self.step {
            TutorialStep::ViewMarket => Some("The Market tab shows buy and sell prices."),
            TutorialStep::BuyGoods => Some("Click B next to Water to buy. Keys 1-4 set amount."),
            TutorialStep::MapNavigation => Some("You can also drag with the mouse."),
            TutorialStep::SelectDestination => {
                Some("Press O to see the cheapest transfer options.")
            }
            TutorialStep::LaunchTransfer => {
                Some("Pick an affordable option (not red) and press Enter.")
            }
            TutorialStep::InTransit => Some("Press + to speed up time, - to slow down."),
            TutorialStep::SellGoods => {
                Some("Press Tab for Market, then click S next to a resource.")
            }
            TutorialStep::CheckEvents => Some("Press Tab to cycle to the Events panel."),
            TutorialStep::AcceptMission => Some("Click Accept next to an event."),
            TutorialStep::Refuel => Some("Press R to buy fuel at 0.5 cr/kg."),
            TutorialStep::ViewUpgrades => Some("Press Tab to cycle to the Upgrades panel."),
            TutorialStep::UseSuggestions => Some("Press O while docked to see options."),
            TutorialStep::CompleteMission => Some("Click a destination or use suggestions."),
            TutorialStep::BuyEngineUpgrade => {
                Some("Press Tab to Upgrades, then click BUY next to Engine.")
            }
            TutorialStep::ReachOuterSystem => {
                Some("Click Gamma Hub on the map and launch a transfer.")
            }
            TutorialStep::Welcome | TutorialStep::Explore | TutorialStep::Complete => None,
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

    /// Handle escape key for double-press confirmation.
    /// Returns `true` if the tutorial should exit (second press within window).
    pub fn handle_escape(&mut self, esc_pressed: bool, dt: f64) -> bool {
        if self.esc_timer > 0.0 {
            self.esc_timer += dt;
            if self.esc_timer > 3.0 {
                self.esc_timer = 0.0;
            } else if esc_pressed {
                return true;
            }
        } else if esc_pressed {
            self.esc_timer = f64::MIN_POSITIVE;
        }
        false
    }

    /// Whether the first Esc was pressed and waiting for confirmation.
    pub fn is_esc_pending(&self) -> bool {
        self.esc_timer > 0.0 && self.esc_timer <= 3.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::economy::Resource;
    use crate::events::Mission;
    use crate::game::SuggestedTransfer;
    use crate::transfer::TransferOption;

    #[test]
    fn test_new_tutorial_state() {
        let tut = TutorialState::new(DVec2::ZERO);
        assert_eq!(tut.step, TutorialStep::Welcome);
        assert!((tut.step_timer - 0.0).abs() < 0.001);
        assert_eq!(tut.initial_camera, DVec2::ZERO);
        assert!(tut.is_intro());
        assert_eq!(tut.phase, TutorialPhase::Intro(0));
        assert!((tut.esc_timer - 0.0).abs() < 0.001);
        assert!((tut.step_credits - 0.0).abs() < 0.001);
    }

    #[test]
    fn test_intro_page_text_nonempty() {
        for page in 0..4 {
            assert!(!intro_page_text(page).is_empty());
        }
    }

    #[test]
    fn test_intro_page_panels_text() {
        let text = intro_page_text(2);
        assert!(text.contains("PANELS"));
    }

    #[test]
    fn test_intro_page_mission_text() {
        let text = intro_page_text(3);
        assert!(text.contains("YOUR MISSION"));
        assert!(text.contains("Water"));
    }

    #[test]
    fn test_intro_phase_progression() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        assert!(tut.is_intro());
        assert_eq!(tut.phase, TutorialPhase::Intro(0));

        tut.advance_intro();
        assert_eq!(tut.phase, TutorialPhase::Intro(1));
        assert!(tut.is_intro());

        tut.advance_intro();
        assert_eq!(tut.phase, TutorialPhase::Intro(2));

        tut.advance_intro();
        assert_eq!(tut.phase, TutorialPhase::Intro(3));
        assert!(tut.is_intro());

        tut.advance_intro();
        assert_eq!(tut.phase, TutorialPhase::Playing);
        assert!(!tut.is_intro());
    }

    #[test]
    fn test_advance_intro_from_playing_is_noop() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        tut.phase = TutorialPhase::Playing;
        tut.advance_intro();
        assert_eq!(tut.phase, TutorialPhase::Playing);
    }

    #[test]
    fn test_step_progression() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        assert_eq!(tut.step, TutorialStep::Welcome);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::ViewMarket);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::BuyGoods);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::MapNavigation);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::SelectDestination);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::LaunchTransfer);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::InTransit);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::SellGoods);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::CheckEvents);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::AcceptMission);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::Refuel);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::ViewUpgrades);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::UseSuggestions);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::CompleteMission);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::BuyEngineUpgrade);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::ReachOuterSystem);
        tut.advance();
        assert_eq!(tut.step, TutorialStep::Explore);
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
    fn test_advance_with_credits_tracks() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        tut.advance_with_credits(5000.0);
        assert!((tut.step_credits - 5000.0).abs() < 0.001);
        assert_eq!(tut.step, TutorialStep::ViewMarket);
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
        assert_eq!(tut.total_steps(), 18);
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
    fn test_view_market_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::ViewMarket;
        tut.step_timer = 2.0;
        // No modal open
        game.active_modal = None;
        assert!(!tut.check_advance(&game));
        // Open market modal
        game.active_modal = Some(Modal::Market);
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_view_market_needs_timer() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::ViewMarket;
        tut.step_timer = 0.5;
        game.active_modal = Some(Modal::Market);
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_buy_goods_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::BuyGoods;
        assert!(!tut.check_advance(&game));
        game.ship.add_cargo(Resource::Water, 50.0);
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
    fn test_select_destination_advance_transfer_select() {
        let mut game = Game::new_tutorial();
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::SelectDestination;
        assert!(!tut.check_advance(&game));
        // Enter TransferSelect
        game.select_destination(2); // Beta Colony
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_select_destination_advance_suggestions() {
        let mut game = Game::new_tutorial();
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::SelectDestination;
        assert!(!tut.check_advance(&game));
        game.suggested_transfers.push(SuggestedTransfer {
            body_idx: 2,
            option: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
        });
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_launch_transfer_advance() {
        let mut game = Game::new_tutorial();
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::LaunchTransfer;
        assert!(!tut.check_advance(&game));

        // Set up transit
        game.select_destination(2); // Beta Colony
        game.launch_transfer();
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_in_transit_advance() {
        let game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::InTransit;
        tut.step_timer = 1.0;
        // Already docked and timer > 0.5 → should advance
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_in_transit_needs_timer() {
        let game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::InTransit;
        tut.step_timer = 0.2;
        // Docked but timer too short
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_in_transit_not_while_flying() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::InTransit;
        tut.step_timer = 1.0;
        game.state = GameState::InTransit {
            from: 1,
            to: 2,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 0.0,
        };
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_sell_goods_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::SellGoods;
        tut.step_credits = 10_000.0;
        // Credits need to be higher than step_credits
        game.ship.credits = 9000.0;
        assert!(!tut.check_advance(&game));
        game.ship.credits = 11_000.0;
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_sell_goods_not_while_in_transit() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::SellGoods;
        tut.step_credits = 10_000.0;
        game.ship.credits = 20_000.0;
        game.state = GameState::InTransit {
            from: 1,
            to: 2,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 0.0,
        };
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_check_events_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::CheckEvents;
        tut.step_timer = 2.0;
        game.active_modal = None;
        assert!(!tut.check_advance(&game));
        game.active_modal = Some(Modal::Missions);
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_check_events_needs_timer() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::CheckEvents;
        tut.step_timer = 0.5;
        game.active_modal = Some(Modal::Missions);
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_accept_mission_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::AcceptMission;
        assert!(!tut.check_advance(&game));
        game.active_missions.push(Mission {
            event_type: crate::events::EventType::RareFind {
                resource: Resource::Water,
                amount_kg: 10.0,
                price: 50.0,
            },
            description: "test".to_string(),
            accepted_time: 0.0,
        });
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_refuel_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::Refuel;
        game.ship.fuel = game.ship.fuel_capacity * 0.5;
        assert!(!tut.check_advance(&game));
        game.ship.fuel = game.ship.fuel_capacity * 0.95;
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_view_upgrades_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::ViewUpgrades;
        tut.step_timer = 2.0;
        game.active_modal = None;
        assert!(!tut.check_advance(&game));
        game.active_modal = Some(Modal::Ship);
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_view_upgrades_needs_timer() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::ViewUpgrades;
        tut.step_timer = 0.5;
        game.active_modal = Some(Modal::Ship);
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_use_suggestions_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::UseSuggestions;
        assert!(!tut.check_advance(&game));
        game.show_suggestions = true;
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_complete_mission_advance() {
        let mut game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::CompleteMission;
        tut.step_timer = 1.0;
        // Has active missions → should not advance
        game.active_missions.push(Mission {
            event_type: crate::events::EventType::RareFind {
                resource: Resource::Water,
                amount_kg: 10.0,
                price: 50.0,
            },
            description: "test".to_string(),
            accepted_time: 0.0,
        });
        assert!(!tut.check_advance(&game));
        // No active missions + timer > 0.5 → should advance
        game.active_missions.clear();
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_complete_mission_needs_timer() {
        let game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::CompleteMission;
        tut.step_timer = 0.2;
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_buy_engine_upgrade_advance() {
        let mut game = Game::new_tutorial();
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::BuyEngineUpgrade;
        // Engine level 1 → should not advance
        assert_eq!(game.ship.engine_level, 1);
        assert!(!tut.check_advance(&game));
        // Upgrade engine
        game.ship.engine_level = 2;
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_reach_outer_system_advance() {
        let mut game = Game::new_tutorial();
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::ReachOuterSystem;
        // Docked at Alpha (0.8 AU) → should not advance
        assert!(!tut.check_advance(&game));
        // Dock at Gamma Hub (3.0 AU, body index 3)
        game.docked_at = Some(3);
        assert!(tut.check_advance(&game));
    }

    #[test]
    fn test_reach_outer_system_not_while_in_transit() {
        let mut game = Game::new_tutorial();
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::ReachOuterSystem;
        game.docked_at = Some(3);
        game.state = GameState::InTransit {
            from: 1,
            to: 3,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 0.0,
        };
        assert!(!tut.check_advance(&game));
    }

    #[test]
    fn test_explore_advance() {
        let game = Game::new(42);
        let mut tut = TutorialState::new(game.camera.center);
        tut.step = TutorialStep::Explore;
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
    fn test_esc_single_no_exit() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        let exit = tut.handle_escape(true, 0.016);
        assert!(!exit);
        assert!(tut.is_esc_pending());
    }

    #[test]
    fn test_esc_double_exits() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        tut.handle_escape(true, 0.016);
        let exit = tut.handle_escape(true, 0.5);
        assert!(exit);
    }

    #[test]
    fn test_esc_timeout_resets() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        tut.handle_escape(true, 0.016);
        assert!(tut.is_esc_pending());
        // Accumulate time beyond 3 seconds
        tut.handle_escape(false, 3.5);
        assert!(!tut.is_esc_pending());
        assert!((tut.esc_timer - 0.0).abs() < 0.001);
    }

    #[test]
    fn test_esc_no_press() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        let exit = tut.handle_escape(false, 0.016);
        assert!(!exit);
        assert!(!tut.is_esc_pending());
    }

    #[test]
    fn test_esc_pending_increments_timer() {
        let mut tut = TutorialState::new(DVec2::ZERO);
        tut.handle_escape(true, 0.016);
        let initial = tut.esc_timer;
        assert!(initial > 0.0);
        // Tick without pressing
        tut.handle_escape(false, 1.0);
        assert!(tut.is_esc_pending());
        assert!(tut.esc_timer >= initial + 1.0);
    }

    #[test]
    fn test_step_index() {
        assert_eq!(TutorialStep::Welcome.index(), 0);
        assert_eq!(TutorialStep::Complete.index(), 17);
    }

    #[test]
    fn test_step_next_from_last() {
        let next = TutorialStep::Complete.next();
        assert_eq!(next, TutorialStep::Complete);
    }

    #[test]
    fn test_tutorial_transit_flow_complete() {
        let mut game = Game::new_tutorial();
        let mut tut = TutorialState::new(game.camera.center);

        // Advance to InTransit step
        tut.step = TutorialStep::InTransit;

        // Set up and launch a transfer
        let inhabited = game.system.inhabited_indices();
        let dest = *inhabited.iter().find(|&&i| Some(i) != game.docked_at).unwrap();
        game.select_destination(dest);
        game.launch_transfer();
        assert!(matches!(game.state, GameState::InTransit { .. }));

        // InTransit step should NOT advance while still flying
        tut.step_timer = 1.0;
        assert!(!tut.check_advance(&game));

        // Simulate arrival
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        assert!(matches!(game.state, GameState::Docked));

        // Now InTransit should advance (docked + timer > 0.5)
        tut.step_timer = 1.0;
        assert!(tut.check_advance(&game));

        // Advance to SellGoods
        tut.advance_with_credits(game.ship.credits);
        assert_eq!(tut.step, TutorialStep::SellGoods);

        // Credits same as step_credits → should not advance
        assert!(!tut.check_advance(&game));

        // Sell something to increase credits
        game.ship.credits += 500.0;
        assert!(tut.check_advance(&game));
    }
}

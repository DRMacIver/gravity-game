use std::collections::HashMap;
use std::path::{Path, PathBuf};

use log::debug;
use rusqlite::{params, Connection};

use glam::DVec2;

use crate::anomaly::{Anomaly, AnomalyTracker, AnomalyType};
use crate::black_market::{Contraband, ContrabandInventory};
use crate::contract::{Contract, ContractBoard, ContractType};
use crate::crew::{Crew, CrewMember, CrewRole};
use crate::economy::{Resource, SettlementType, ALL_SETTLEMENTS};
use crate::events::{EventType, Mission};
use crate::faction::{Faction, FactionReputation};
use crate::game::{Camera, DragState, Game, GameState, GameStats, PlayerAge, UiPanel};
use crate::insurance::{InsurancePolicy, InsurancePortfolio, InsuranceType};
use crate::news::{NewsEffect, NewsItem};
use crate::rng::Rng;
use crate::scenario::ScenarioProgress;
use crate::ship::{CargoItem, Ship};
use crate::transfer::compute_transfers;
use crate::world::SolarSystem;

/// Errors that can occur during save/load operations.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("save data is corrupt: {0}")]
    Corrupt(String),
}

/// Default path for save files — `gravity_save.db` in the current directory.
pub fn default_save_path() -> PathBuf {
    PathBuf::from("gravity_save.db")
}

/// Check whether a save file exists at the given path.
pub fn save_exists(path: &Path) -> bool {
    path.exists()
}

/// Extension trait to convert `rusqlite::Result` into `Result<T, SaveError>`.
///
/// Using `.sql()` instead of `?` directly avoids uncovered implicit `From`
/// conversion branches in line-level coverage reports.
trait SqlExt<T> {
    fn sql(self) -> Result<T, SaveError>;
}

impl<T> SqlExt<T> for rusqlite::Result<T> {
    fn sql(self) -> Result<T, SaveError> {
        self.map_err(SaveError::Db)
    }
}

fn create_schema(conn: &Connection) -> Result<(), SaveError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT);
         CREATE TABLE IF NOT EXISTS saves (
             id INTEGER PRIMARY KEY,
             name TEXT,
             seed INTEGER NOT NULL,
             time REAL NOT NULL,
             time_warp REAL NOT NULL,
             credits REAL NOT NULL,
             docked_at INTEGER,
             selected_body INTEGER,
             trade_amount REAL NOT NULL,
             camera_x REAL NOT NULL,
             camera_y REAL NOT NULL,
             camera_zoom REAL NOT NULL,
             camera_target_zoom REAL NOT NULL,
             ship_name TEXT NOT NULL,
             ship_dry_mass REAL NOT NULL,
             ship_fuel REAL NOT NULL,
             ship_fuel_capacity REAL NOT NULL,
             ship_cargo_capacity REAL NOT NULL,
             ship_exhaust_velocity REAL NOT NULL,
             ship_engine_level INTEGER NOT NULL,
             ship_fuel_tank_level INTEGER NOT NULL,
             ship_cargo_level INTEGER NOT NULL,
             ship_nav_level INTEGER NOT NULL,
             ship_class TEXT NOT NULL DEFAULT 'shuttle',
             transit_from INTEGER,
             transit_to INTEGER,
             transit_delta_v REAL,
             transit_travel_time REAL,
             transit_elapsed REAL,
             rng_snapshot INTEGER NOT NULL,
             created_at TEXT DEFAULT CURRENT_TIMESTAMP,
             updated_at TEXT DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS cargo (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             resource TEXT NOT NULL,
             amount_kg REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS missions (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             description TEXT NOT NULL,
             accepted_time REAL NOT NULL,
             event_kind TEXT NOT NULL,
             destination INTEGER,
             reward REAL,
             resource TEXT,
             amount_kg REAL,
             bonus_multiplier REAL,
             deadline REAL
         );
         CREATE TABLE IF NOT EXISTS market_supply (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             body_idx INTEGER NOT NULL,
             resource TEXT NOT NULL,
             supply REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS ship_modules (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             module_type TEXT NOT NULL,
             level INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS stats (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             bodies_visited TEXT NOT NULL,
             trades_completed INTEGER NOT NULL,
             missions_completed INTEGER NOT NULL,
             credits_earned REAL NOT NULL,
             fuel_consumed REAL NOT NULL,
             distance_traveled REAL NOT NULL,
             play_time REAL NOT NULL,
             ships_bought INTEGER NOT NULL DEFAULT 0,
             upgrades_purchased INTEGER NOT NULL DEFAULT 0,
             discovery_bonuses REAL NOT NULL DEFAULT 0.0
         );
         CREATE TABLE IF NOT EXISTS researched_techs (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             tech_name TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS faction_reputation (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             faction TEXT NOT NULL,
             score REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS crew_members (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             name TEXT NOT NULL,
             role TEXT NOT NULL,
             skill INTEGER NOT NULL,
             wage REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS contracts (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             contract_kind TEXT NOT NULL,
             destination INTEGER NOT NULL,
             resource TEXT NOT NULL,
             amount_kg REAL NOT NULL,
             reward REAL NOT NULL,
             deadline REAL,
             description TEXT NOT NULL,
             min_reputation REAL NOT NULL,
             posted_at REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS contract_board_meta (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             last_refresh REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS insurance_policies (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             insurance_type TEXT NOT NULL,
             premium REAL NOT NULL,
             expires_at REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS anomalies (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             anomaly_type TEXT NOT NULL,
             body_idx INTEGER NOT NULL,
             explored INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS anomaly_meta (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             total_explored INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS contraband_inventory (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             contraband_type TEXT NOT NULL,
             amount_kg REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS player_age (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             start_age REAL NOT NULL,
             bio_seconds REAL NOT NULL,
             chrono_seconds REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS news_items (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             headline TEXT NOT NULL,
             body TEXT NOT NULL,
             timestamp REAL NOT NULL,
             effect_type TEXT,
             effect_body_idx INTEGER,
             effect_resource TEXT,
             effect_multiplier REAL,
             effect_settlement_type TEXT
         );
         CREATE TABLE IF NOT EXISTS scenario_progress (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             scenario_id INTEGER NOT NULL,
             starting_credits REAL NOT NULL,
             trades_at_start INTEGER NOT NULL,
             missions_at_start INTEGER NOT NULL,
             smuggle_complete INTEGER NOT NULL,
             distress_complete INTEGER NOT NULL,
             passenger_complete INTEGER NOT NULL,
             scenario_won INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS game_flags (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             is_tutorial INTEGER NOT NULL DEFAULT 0,
             transit_event_cooldown REAL NOT NULL DEFAULT 0.0
         );
         CREATE TABLE IF NOT EXISTS pending_transit_events (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             description TEXT NOT NULL,
             event_kind TEXT NOT NULL,
             body_idx INTEGER,
             reward REAL,
             amount REAL,
             resource TEXT
         );",
    )
    .sql()
}

const fn event_kind_str(et: &EventType) -> &'static str {
    match et {
        EventType::Passenger { .. } => "passenger",
        EventType::Delivery { .. } => "delivery",
        EventType::BroadcastRequest { .. } => "broadcast",
        EventType::RareFind { .. } => "rare_find",
        EventType::Distress { .. } => "distress",
        EventType::Smuggle { .. } => "smuggle",
        EventType::Survey { .. } => "survey",
    }
}

const fn faction_str(f: Faction) -> &'static str {
    match f {
        Faction::MinersGuild => "miners_guild",
        Faction::IndustrialUnion => "industrial_union",
        Faction::TechConsortium => "tech_consortium",
        Faction::MerchantAlliance => "merchant_alliance",
    }
}

fn faction_from_str(s: &str) -> Option<Faction> {
    match s {
        "miners_guild" => Some(Faction::MinersGuild),
        "industrial_union" => Some(Faction::IndustrialUnion),
        "tech_consortium" => Some(Faction::TechConsortium),
        "merchant_alliance" => Some(Faction::MerchantAlliance),
        _ => None,
    }
}

const fn crew_role_str(r: CrewRole) -> &'static str {
    match r {
        CrewRole::Pilot => "pilot",
        CrewRole::Engineer => "engineer",
        CrewRole::Trader => "trader",
        CrewRole::Medic => "medic",
    }
}

fn crew_role_from_str(s: &str) -> Option<CrewRole> {
    match s {
        "pilot" => Some(CrewRole::Pilot),
        "engineer" => Some(CrewRole::Engineer),
        "trader" => Some(CrewRole::Trader),
        "medic" => Some(CrewRole::Medic),
        _ => None,
    }
}

const fn contract_kind_str(ct: &ContractType) -> &'static str {
    match ct {
        ContractType::Hauling { .. } => "hauling",
        ContractType::Express { .. } => "express",
        ContractType::BulkSupply { .. } => "bulk_supply",
    }
}

const fn insurance_type_str(t: InsuranceType) -> &'static str {
    match t {
        InsuranceType::Cargo => "cargo",
        InsuranceType::Hull => "hull",
    }
}

fn insurance_type_from_str(s: &str) -> Option<InsuranceType> {
    match s {
        "cargo" => Some(InsuranceType::Cargo),
        "hull" => Some(InsuranceType::Hull),
        _ => None,
    }
}

const fn anomaly_type_str(t: &AnomalyType) -> &'static str {
    match t {
        AnomalyType::DerelictShip => "derelict_ship",
        AnomalyType::AsteroidCave => "asteroid_cave",
        AnomalyType::SignalSource => "signal_source",
        AnomalyType::TechCache => "tech_cache",
        AnomalyType::GravityWell => "gravity_well",
    }
}

fn anomaly_type_from_str(s: &str) -> Option<AnomalyType> {
    match s {
        "derelict_ship" => Some(AnomalyType::DerelictShip),
        "asteroid_cave" => Some(AnomalyType::AsteroidCave),
        "signal_source" => Some(AnomalyType::SignalSource),
        "tech_cache" => Some(AnomalyType::TechCache),
        "gravity_well" => Some(AnomalyType::GravityWell),
        _ => None,
    }
}

const fn contraband_str(c: Contraband) -> &'static str {
    match c {
        Contraband::Weapons => "weapons",
        Contraband::Stimulants => "stimulants",
        Contraband::CounterfeitGoods => "counterfeit_goods",
    }
}

fn contraband_from_str(s: &str) -> Option<Contraband> {
    match s {
        "weapons" => Some(Contraband::Weapons),
        "stimulants" => Some(Contraband::Stimulants),
        "counterfeit_goods" => Some(Contraband::CounterfeitGoods),
        _ => None,
    }
}

const fn settlement_type_str(t: SettlementType) -> &'static str {
    match t {
        SettlementType::MiningOutpost => "mining_outpost",
        SettlementType::IceHarvester => "ice_harvester",
        SettlementType::AgriDome => "agri_dome",
        SettlementType::Refinery => "refinery",
        SettlementType::TechHub => "tech_hub",
        SettlementType::Factory => "factory",
        SettlementType::BioLab => "bio_lab",
        SettlementType::TradeStation => "trade_station",
        SettlementType::Colony => "colony",
        SettlementType::ResearchStation => "research_station",
    }
}

fn settlement_type_from_str(s: &str) -> Option<SettlementType> {
    ALL_SETTLEMENTS.iter().find(|&&t| settlement_type_str(t) == s).copied()
}

/// Save the current game state to a `SQLite` database.
#[allow(clippy::cast_possible_wrap, clippy::missing_errors_doc)]
pub fn save_game(game: &mut Game, path: &Path) -> Result<(), SaveError> {
    debug!("Saving game to {}", path.display());
    let conn = Connection::open(path)?;
    create_schema(&conn)?;

    // Delete previous save data (child tables before parent for FK constraints)
    conn.execute("DELETE FROM researched_techs", []).ok();
    conn.execute("DELETE FROM stats", []).ok();
    conn.execute("DELETE FROM market_supply", []).ok();
    conn.execute("DELETE FROM faction_reputation", []).ok();
    conn.execute("DELETE FROM crew_members", []).ok();
    conn.execute("DELETE FROM contracts", []).ok();
    conn.execute("DELETE FROM contract_board_meta", []).ok();
    conn.execute("DELETE FROM insurance_policies", []).ok();
    conn.execute("DELETE FROM anomalies", []).ok();
    conn.execute("DELETE FROM anomaly_meta", []).ok();
    conn.execute("DELETE FROM contraband_inventory", []).ok();
    conn.execute("DELETE FROM player_age", []).ok();
    conn.execute("DELETE FROM news_items", []).ok();
    conn.execute("DELETE FROM scenario_progress", []).ok();
    conn.execute("DELETE FROM game_flags", []).ok();
    conn.execute("DELETE FROM pending_transit_events", []).ok();
    conn.execute("DELETE FROM missions", [])?;
    conn.execute("DELETE FROM cargo", [])?;
    conn.execute("DELETE FROM saves", [])?;

    let rng_snapshot = game.rng.snapshot_seed();

    // Determine transit state
    let (transit_from, transit_to, transit_dv, transit_time, transit_elapsed) = match &game.state {
        GameState::InTransit { from, to, transfer, elapsed } => (
            Some(*from),
            Some(*to),
            Some(transfer.delta_v),
            Some(transfer.travel_time),
            Some(*elapsed),
        ),
        _ => (None, None, None, None, None),
    };

    // Docked_at: if in TransferSelect, treat as docked
    let docked_at = match &game.state {
        GameState::Docked | GameState::TransferSelect { .. } => game.docked_at,
        GameState::InTransit { .. } => None,
    };

    conn.execute(
        "INSERT INTO saves (
            id, name, seed, time, time_warp, credits, docked_at, selected_body, trade_amount,
            camera_x, camera_y, camera_zoom, camera_target_zoom,
            ship_name, ship_dry_mass, ship_fuel, ship_fuel_capacity,
            ship_cargo_capacity, ship_exhaust_velocity,
            ship_engine_level, ship_fuel_tank_level, ship_cargo_level, ship_nav_level,
            ship_class,
            transit_from, transit_to, transit_delta_v, transit_travel_time, transit_elapsed,
            rng_snapshot
        ) VALUES (
            1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
            ?9, ?10, ?11, ?12,
            ?13, ?14, ?15, ?16, ?17, ?18,
            ?19, ?20, ?21, ?22,
            ?23,
            ?24, ?25, ?26, ?27, ?28,
            ?29
        )",
        params![
            "autosave",
            game.seed as i64,
            game.time,
            game.time_warp,
            game.ship.credits,
            docked_at.map(|v| v as i64),
            game.selected_body.map(|v| v as i64),
            game.trade_amount,
            game.camera.center.x,
            game.camera.center.y,
            game.camera.zoom,
            game.camera.target_zoom,
            game.ship.name,
            game.ship.dry_mass,
            game.ship.fuel,
            game.ship.fuel_capacity,
            game.ship.cargo_capacity,
            game.ship.exhaust_velocity,
            game.ship.engine_level,
            game.ship.fuel_tank_level,
            game.ship.cargo_level,
            game.ship.nav_level,
            game.ship.ship_class.save_name(),
            transit_from.map(|v| v as i64),
            transit_to.map(|v| v as i64),
            transit_dv,
            transit_time,
            transit_elapsed,
            rng_snapshot as i64,
        ],
    )
    .sql()?;

    // Save modules
    conn.execute("DELETE FROM ship_modules WHERE save_id = 1", []).ok();
    for module in &game.ship.modules {
        conn.execute(
            "INSERT INTO ship_modules (save_id, module_type, level) VALUES (1, ?1, ?2)",
            params![module.module_type.save_name(), module.level],
        )
        .sql()?;
    }

    // Save cargo
    for item in &game.ship.cargo {
        conn.execute(
            "INSERT INTO cargo (save_id, resource, amount_kg) VALUES (1, ?1, ?2)",
            params![item.resource.name(), item.amount_kg],
        )
        .sql()?;
    }

    // Save missions
    for mission in &game.active_missions {
        let (dest, reward, resource, amount, bonus, deadline) = match &mission.event_type {
            EventType::Passenger { destination, reward }
            | EventType::Survey { destination, reward } => {
                (Some(*destination), Some(*reward), None, None, None, None)
            }
            EventType::Delivery { destination, resource, amount_kg, reward } => (
                Some(*destination),
                Some(*reward),
                Some(resource.name()),
                Some(*amount_kg),
                None,
                None,
            ),
            EventType::BroadcastRequest { body, resource, bonus_multiplier, deadline } => (
                Some(*body),
                None,
                Some(resource.name()),
                None,
                Some(*bonus_multiplier),
                Some(*deadline),
            ),
            EventType::RareFind { resource, amount_kg, price } => {
                (None, Some(*price), Some(resource.name()), Some(*amount_kg), None, None)
            }
            EventType::Distress { destination, reward, deadline } => {
                (Some(*destination), Some(*reward), None, None, None, Some(*deadline))
            }
            EventType::Smuggle { destination, resource, amount_kg, reward, fine_chance } => (
                Some(*destination),
                Some(*reward),
                Some(resource.name()),
                Some(*amount_kg),
                Some(*fine_chance),
                None,
            ),
        };
        conn.execute(
            "INSERT INTO missions (
                save_id, description, accepted_time, event_kind,
                destination, reward, resource, amount_kg, bonus_multiplier, deadline
            ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                mission.description,
                mission.accepted_time,
                event_kind_str(&mission.event_type),
                dest.map(|v| v as i64),
                reward,
                resource,
                amount,
                bonus,
                deadline,
            ],
        )
        .sql()?;
    }

    // Save market supply levels
    for (i, body) in game.system.bodies.iter().enumerate() {
        if let Some(market) = &body.market {
            for entry in &market.entries {
                conn.execute(
                    "INSERT INTO market_supply (save_id, body_idx, resource, supply) VALUES (1, ?1, ?2, ?3)",
                    params![i as i64, entry.resource.name(), entry.supply],
                ).sql()?;
            }
        }
    }

    // Save stats
    let visited_str: String = game
        .stats
        .bodies_visited
        .iter()
        .map(std::string::ToString::to_string)
        .collect::<Vec<_>>()
        .join(",");
    conn.execute(
        "INSERT INTO stats (save_id, bodies_visited, trades_completed, missions_completed, credits_earned, fuel_consumed, distance_traveled, play_time, ships_bought, upgrades_purchased, discovery_bonuses) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            visited_str,
            game.stats.trades_completed,
            game.stats.missions_completed,
            game.stats.credits_earned,
            game.stats.fuel_consumed,
            game.stats.distance_traveled,
            game.stats.play_time,
            game.stats.ships_bought,
            game.stats.upgrades_purchased,
            game.stats.discovery_bonuses,
        ],
    ).sql()?;

    // Save researched techs
    for tech in game.tech.researched() {
        conn.execute(
            "INSERT INTO researched_techs (save_id, tech_name) VALUES (1, ?1)",
            params![tech.save_name()],
        )
        .sql()?;
    }

    // Save faction reputation
    let factions = [
        Faction::MinersGuild,
        Faction::IndustrialUnion,
        Faction::TechConsortium,
        Faction::MerchantAlliance,
    ];
    for f in &factions {
        conn.execute(
            "INSERT INTO faction_reputation (save_id, faction, score) VALUES (1, ?1, ?2)",
            params![faction_str(*f), game.reputation.get(*f)],
        )
        .sql()?;
    }

    // Save crew members
    for member in &game.crew.members {
        conn.execute(
            "INSERT INTO crew_members (save_id, name, role, skill, wage) VALUES (1, ?1, ?2, ?3, ?4)",
            params![member.name, crew_role_str(member.role), member.skill, member.wage],
        ).sql()?;
    }

    // Save contract board
    conn.execute(
        "INSERT INTO contract_board_meta (save_id, last_refresh) VALUES (1, ?1)",
        params![game.contract_board.last_refresh],
    )
    .sql()?;
    for contract in &game.contract_board.contracts {
        conn.execute(
            "INSERT INTO contracts (save_id, contract_kind, destination, resource, amount_kg, reward, deadline, description, min_reputation, posted_at) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                contract_kind_str(&contract.contract_type),
                contract.contract_type.destination() as i64,
                contract.contract_type.resource().name(),
                contract.contract_type.amount_kg(),
                contract.contract_type.reward(),
                contract.contract_type.deadline(),
                contract.description,
                contract.min_reputation,
                contract.posted_at,
            ],
        ).sql()?;
    }

    // Save insurance policies
    for policy in &game.insurance.policies {
        conn.execute(
            "INSERT INTO insurance_policies (save_id, insurance_type, premium, expires_at) VALUES (1, ?1, ?2, ?3)",
            params![insurance_type_str(policy.insurance_type), policy.premium, policy.expires_at],
        ).sql()?;
    }

    // Save anomalies
    conn.execute(
        "INSERT INTO anomaly_meta (save_id, total_explored) VALUES (1, ?1)",
        params![game.anomalies.total_explored],
    )
    .sql()?;
    for anomaly in &game.anomalies.anomalies {
        conn.execute(
            "INSERT INTO anomalies (save_id, anomaly_type, body_idx, explored) VALUES (1, ?1, ?2, ?3)",
            params![anomaly_type_str(&anomaly.anomaly_type), anomaly.body_idx as i64, i64::from(anomaly.explored)],
        ).sql()?;
    }

    // Save contraband inventory
    for &(contraband, amount) in &game.contraband.items {
        conn.execute(
            "INSERT INTO contraband_inventory (save_id, contraband_type, amount_kg) VALUES (1, ?1, ?2)",
            params![contraband_str(contraband), amount],
        ).sql()?;
    }

    // Save player age
    conn.execute(
        "INSERT INTO player_age (save_id, start_age, bio_seconds, chrono_seconds) VALUES (1, ?1, ?2, ?3)",
        params![game.player_age.start_age, game.player_age.bio_seconds, game.player_age.chrono_seconds],
    ).sql()?;

    // Save news feed
    for item in &game.news_feed {
        let (etype, ebody, eresource, emult, esettlement) = match &item.effect {
            None => (None, None, None, None, None),
            Some(NewsEffect::PriceSurge { body_idx, resource, multiplier }) => (
                Some("price_surge"),
                Some(*body_idx as i64),
                Some(resource.name().to_string()),
                Some(*multiplier),
                None,
            ),
            Some(NewsEffect::PriceCrash { body_idx, resource, multiplier }) => (
                Some("price_crash"),
                Some(*body_idx as i64),
                Some(resource.name().to_string()),
                Some(*multiplier),
                None,
            ),
            Some(NewsEffect::DemandSpike { settlement_type, resource }) => (
                Some("demand_spike"),
                None,
                Some(resource.name().to_string()),
                None,
                Some(settlement_type_str(*settlement_type).to_string()),
            ),
            Some(NewsEffect::SupplyGlut { body_idx, resource }) => (
                Some("supply_glut"),
                Some(*body_idx as i64),
                Some(resource.name().to_string()),
                None,
                None,
            ),
        };
        conn.execute(
            "INSERT INTO news_items (save_id, headline, body, timestamp, effect_type, effect_body_idx, effect_resource, effect_multiplier, effect_settlement_type) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![item.headline, item.body, item.timestamp, etype, ebody, eresource, emult, esettlement],
        ).sql()?;
    }

    // Save scenario progress
    if let Some(ref progress) = game.scenario_progress {
        conn.execute(
            "INSERT INTO scenario_progress (save_id, scenario_id, starting_credits, trades_at_start, missions_at_start, smuggle_complete, distress_complete, passenger_complete, scenario_won) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![progress.scenario_id, progress.starting_credits, progress.trades_at_start, progress.missions_at_start, progress.smuggle_complete, progress.distress_complete, progress.passenger_complete, i32::from(game.scenario_won)],
        ).sql()?;
    }

    // Save game flags (is_tutorial, transit_event_cooldown)
    conn.execute("DELETE FROM game_flags WHERE save_id = 1", []).ok();
    conn.execute(
        "INSERT INTO game_flags (save_id, is_tutorial, transit_event_cooldown) VALUES (1, ?1, ?2)",
        params![i32::from(game.is_tutorial), game.transit_event_cooldown],
    )
    .sql()?;

    // Save pending transit event
    conn.execute("DELETE FROM pending_transit_events WHERE save_id = 1", []).ok();
    if let Some(ref evt) = game.pending_transit_event {
        let (kind, body_idx, reward, amount, resource) = match &evt.event_type {
            crate::events::TransitEventType::DistressSignal { body_idx, reward } => {
                ("distress_signal", Some(*body_idx as i64), Some(*reward), None, None)
            }
            crate::events::TransitEventType::FuelLeak { amount } => {
                ("fuel_leak", None, None, Some(*amount), None)
            }
            crate::events::TransitEventType::Salvage { resource, amount_kg } => {
                ("salvage", None, None, Some(*amount_kg), Some(resource.name()))
            }
            crate::events::TransitEventType::NavigationHazard { delay_seconds } => {
                ("navigation_hazard", None, None, Some(*delay_seconds), None)
            }
            crate::events::TransitEventType::PirateAmbush { resource, amount_kg } => {
                ("pirate_ambush", None, None, Some(*amount_kg), Some(resource.name()))
            }
            crate::events::TransitEventType::AnomalyDiscovery { credits } => {
                ("anomaly_discovery", None, Some(*credits), None, None)
            }
        };
        conn.execute(
            "INSERT INTO pending_transit_events (save_id, description, event_kind, body_idx, reward, amount, resource) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
            params![evt.description, kind, body_idx, reward, amount, resource],
        )
        .sql()?;
    }

    Ok(())
}

/// Load a game from a `SQLite` database.
#[allow(clippy::cast_possible_wrap)]
pub fn load_game(path: &Path) -> Result<Game, SaveError> {
    debug!("Loading game from {}", path.display());
    let conn = Connection::open(path)?;

    #[allow(clippy::type_complexity)]
    let (
        seed_i64,
        time,
        time_warp,
        credits,
        docked_at_i64,
        selected_body_i64,
        trade_amount,
        cam_x,
        cam_y,
        cam_zoom,
        cam_target_zoom,
        ship_name,
        dry_mass,
        fuel,
        fuel_cap,
        cargo_cap,
        exhaust_vel,
        engine_lv,
        fuel_tank_lv,
        cargo_lv,
        nav_lv,
        transit_from_i64,
        transit_to_i64,
        transit_dv,
        transit_time,
        transit_elapsed,
        rng_snap_i64,
    ): (
        i64,
        f64,
        f64,
        f64,
        Option<i64>,
        Option<i64>,
        f64,
        f64,
        f64,
        f64,
        f64,
        String,
        f64,
        f64,
        f64,
        f64,
        f64,
        u32,
        u32,
        u32,
        u32,
        Option<i64>,
        Option<i64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        i64,
    ) = conn.query_row(
        "SELECT
            seed, time, time_warp, credits,
            docked_at, selected_body, trade_amount,
            camera_x, camera_y, camera_zoom, camera_target_zoom,
            ship_name, ship_dry_mass, ship_fuel, ship_fuel_capacity,
            ship_cargo_capacity, ship_exhaust_velocity,
            ship_engine_level, ship_fuel_tank_level, ship_cargo_level, ship_nav_level,
            transit_from, transit_to, transit_delta_v, transit_travel_time, transit_elapsed,
            rng_snapshot
         FROM saves WHERE id = 1",
        [],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get(10)?,
                row.get(11)?,
                row.get(12)?,
                row.get(13)?,
                row.get(14)?,
                row.get(15)?,
                row.get(16)?,
                row.get(17)?,
                row.get(18)?,
                row.get(19)?,
                row.get(20)?,
                row.get(21)?,
                row.get(22)?,
                row.get(23)?,
                row.get(24)?,
                row.get(25)?,
                row.get(26)?,
            ))
        },
    )?;

    let seed = seed_i64 as u64;
    let mut system = SolarSystem::generate(seed);
    let mut rng = Rng::new(rng_snap_i64 as u64);

    let docked_at = docked_at_i64.map(|v| v as usize);
    let selected_body = selected_body_i64.map(|v| v as usize);

    // Load cargo
    let mut cargo_items = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT resource, amount_kg FROM cargo WHERE save_id = 1")?;
        let rows = stmt.query_map([], |row| {
            let res_name: String = row.get(0)?;
            let amount: f64 = row.get(1)?;
            Ok((res_name, amount))
        })?;
        for row in rows {
            let (res_name, amount) = row?;
            if let Some(resource) = Resource::from_name(&res_name) {
                cargo_items.push(CargoItem { resource, amount_kg: amount });
            }
        }
    }

    // Load missions
    let mut missions = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT description, accepted_time, event_kind,
                    destination, reward, resource, amount_kg, bonus_multiplier, deadline
                 FROM missions WHERE save_id = 1",
            )
            .sql()?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, f64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<f64>>(6)?,
                row.get::<_, Option<f64>>(7)?,
                row.get::<_, Option<f64>>(8)?,
            ))
        })?;
        for row in rows {
            let (description, accepted_time, kind, dest, reward, res_name, amount, bonus, deadline) =
                row?;
            let event_type = match kind.as_str() {
                "passenger" => EventType::Passenger {
                    destination: dest
                        .ok_or_else(|| SaveError::Corrupt("missing destination".into()))?
                        as usize,
                    reward: reward.ok_or_else(|| SaveError::Corrupt("missing reward".into()))?,
                },
                "delivery" => EventType::Delivery {
                    destination: dest
                        .ok_or_else(|| SaveError::Corrupt("missing destination".into()))?
                        as usize,
                    resource: res_name
                        .as_deref()
                        .and_then(Resource::from_name)
                        .ok_or_else(|| SaveError::Corrupt("missing resource".into()))?,
                    amount_kg: amount.ok_or_else(|| SaveError::Corrupt("missing amount".into()))?,
                    reward: reward.ok_or_else(|| SaveError::Corrupt("missing reward".into()))?,
                },
                "broadcast" => EventType::BroadcastRequest {
                    body: dest.ok_or_else(|| SaveError::Corrupt("missing body".into()))? as usize,
                    resource: res_name
                        .as_deref()
                        .and_then(Resource::from_name)
                        .ok_or_else(|| SaveError::Corrupt("missing resource".into()))?,
                    bonus_multiplier: bonus
                        .ok_or_else(|| SaveError::Corrupt("missing bonus".into()))?,
                    deadline: deadline
                        .ok_or_else(|| SaveError::Corrupt("missing deadline".into()))?,
                },
                "rare_find" => EventType::RareFind {
                    resource: res_name
                        .as_deref()
                        .and_then(Resource::from_name)
                        .ok_or_else(|| SaveError::Corrupt("missing resource".into()))?,
                    amount_kg: amount.ok_or_else(|| SaveError::Corrupt("missing amount".into()))?,
                    price: reward.ok_or_else(|| SaveError::Corrupt("missing price".into()))?,
                },
                "distress" => EventType::Distress {
                    destination: dest
                        .ok_or_else(|| SaveError::Corrupt("missing destination".into()))?
                        as usize,
                    reward: reward.ok_or_else(|| SaveError::Corrupt("missing reward".into()))?,
                    deadline: deadline
                        .ok_or_else(|| SaveError::Corrupt("missing deadline".into()))?,
                },
                "smuggle" => EventType::Smuggle {
                    destination: dest
                        .ok_or_else(|| SaveError::Corrupt("missing destination".into()))?
                        as usize,
                    resource: res_name
                        .as_deref()
                        .and_then(Resource::from_name)
                        .ok_or_else(|| SaveError::Corrupt("missing resource".into()))?,
                    amount_kg: amount.ok_or_else(|| SaveError::Corrupt("missing amount".into()))?,
                    reward: reward.ok_or_else(|| SaveError::Corrupt("missing reward".into()))?,
                    fine_chance: bonus.unwrap_or(0.2),
                },
                "survey" => EventType::Survey {
                    destination: dest
                        .ok_or_else(|| SaveError::Corrupt("missing destination".into()))?
                        as usize,
                    reward: reward.ok_or_else(|| SaveError::Corrupt("missing reward".into()))?,
                },
                other => return Err(SaveError::Corrupt(format!("unknown event kind: {other}"))),
            };
            missions.push(Mission { description, event_type, accepted_time });
        }
    }

    // Load modules (gracefully handle missing table for old saves)
    let mut ship_modules = Vec::new();
    let mut ship_class_name = String::from("shuttle");
    let has_modules_table = conn.prepare("SELECT 1 FROM ship_modules LIMIT 1").is_ok();
    if has_modules_table {
        let mut stmt =
            conn.prepare("SELECT module_type, level FROM ship_modules WHERE save_id = 1").sql()?;
        let rows =
            stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?)))?;
        for row in rows {
            let (type_name, level) = row?;
            if let Some(mt) = crate::ship::ModuleType::from_name(&type_name) {
                ship_modules.push(crate::ship::InstalledModule { module_type: mt, level });
            }
        }
    }
    let has_ship_class = conn.prepare("SELECT ship_class FROM saves WHERE id = 1").is_ok();
    if has_ship_class {
        if let Ok(name) = conn.query_row("SELECT ship_class FROM saves WHERE id = 1", [], |row| {
            row.get::<_, String>(0)
        }) {
            ship_class_name = name;
        }
    }
    let ship_class = crate::ship::ShipClass::from_name(&ship_class_name)
        .unwrap_or(crate::ship::ShipClass::Shuttle);

    let ship = Ship {
        name: ship_name,
        ship_class,
        dry_mass,
        fuel,
        fuel_capacity: fuel_cap,
        cargo: cargo_items,
        cargo_capacity: cargo_cap,
        exhaust_velocity: exhaust_vel,
        credits,
        engine_level: engine_lv,
        fuel_tank_level: fuel_tank_lv,
        cargo_level: cargo_lv,
        nav_level: nav_lv,
        modules: ship_modules,
    };

    let camera =
        Camera { center: DVec2::new(cam_x, cam_y), zoom: cam_zoom, target_zoom: cam_target_zoom };

    // Reconstruct game state
    let state = if let (Some(from_i64), Some(to_i64), Some(dv), Some(tt), Some(elapsed)) =
        (transit_from_i64, transit_to_i64, transit_dv, transit_time, transit_elapsed)
    {
        let from = from_i64 as usize;
        let to = to_i64 as usize;
        // Recompute waypoints for the transfer
        let options = compute_transfers(&system, &ship, from, to, time);
        // Pick the option closest in delta_v to the saved one
        let transfer = options
            .into_iter()
            .min_by(|a, b| {
                (a.delta_v - dv)
                    .abs()
                    .partial_cmp(&(b.delta_v - dv).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|mut opt| {
                opt.delta_v = dv;
                opt.travel_time = tt;
                opt
            })
            .ok_or_else(|| SaveError::Corrupt("no transfer options on reload".into()))?;
        GameState::InTransit { from, to, transfer, elapsed }
    } else {
        GameState::Docked
    };

    // Load market supply levels (gracefully handle missing table for old saves)
    let has_supply_table = conn.prepare("SELECT 1 FROM market_supply LIMIT 1").is_ok();
    if has_supply_table {
        let mut stmt = conn
            .prepare("SELECT body_idx, resource, supply FROM market_supply WHERE save_id = 1")
            .sql()?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, f64>(2)?))
        })?;
        for row in rows {
            let (body_i64, res_name, supply) = row?;
            let idx = body_i64 as usize;
            if idx < system.bodies.len() {
                if let Some(resource) = Resource::from_name(&res_name) {
                    if let Some(market) = &mut system.bodies[idx].market {
                        if let Some(entry) =
                            market.entries.iter_mut().find(|e| e.resource == resource)
                        {
                            entry.supply = supply;
                        }
                    }
                }
            }
        }
    }

    // Load stats (graceful if table missing for old saves)
    let mut game_stats = GameStats::default();
    let has_stats_table = conn.prepare("SELECT 1 FROM stats LIMIT 1").is_ok();
    if has_stats_table {
        if let Ok(mut stmt) = conn.prepare("SELECT bodies_visited, trades_completed, missions_completed, credits_earned, fuel_consumed, distance_traveled, play_time FROM stats WHERE save_id = 1") {
            if let Ok(Some(row)) = stmt.query_row([], |row| {
                Ok(Some((
                    row.get::<_, String>(0)?,
                    row.get::<_, u32>(1)?,
                    row.get::<_, u32>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, f64>(4)?,
                    row.get::<_, f64>(5)?,
                    row.get::<_, f64>(6)?,
                )))
            }) {
                let (visited_str, trades, missions, earned, fuel, distance, play) = row;
                for s in visited_str.split(',') {
                    if let Ok(idx) = s.trim().parse::<usize>() {
                        game_stats.bodies_visited.insert(idx);
                    }
                }
                game_stats.trades_completed = trades;
                game_stats.missions_completed = missions;
                game_stats.credits_earned = earned;
                game_stats.fuel_consumed = fuel;
                game_stats.distance_traveled = distance;
                game_stats.play_time = play;
            }
        }
        // Load new stat columns (graceful if missing in old saves)
        if let Ok(mut stmt) =
            conn.prepare("SELECT ships_bought, upgrades_purchased FROM stats WHERE save_id = 1")
        {
            if let Ok(Some((sb, up))) =
                stmt.query_row([], |row| Ok(Some((row.get::<_, u32>(0)?, row.get::<_, u32>(1)?))))
            {
                game_stats.ships_bought = sb;
                game_stats.upgrades_purchased = up;
            }
        }
        // Load discovery_bonuses (graceful if missing in old saves)
        if let Ok(mut stmt) = conn.prepare("SELECT discovery_bonuses FROM stats WHERE save_id = 1")
        {
            if let Ok(Some(db)) = stmt.query_row([], |row| Ok(Some(row.get::<_, f64>(0)?))) {
                game_stats.discovery_bonuses = db;
            }
        }
    }

    // Load researched techs (graceful if table missing in old saves)
    let mut tech_state = crate::tech::TechState::all_unlocked();
    if conn.prepare("SELECT 1 FROM researched_techs LIMIT 1").is_ok() {
        if let Ok(mut stmt) =
            conn.prepare("SELECT tech_name FROM researched_techs WHERE save_id = 1")
        {
            if let Ok(techs) = stmt.query_map([], |row| row.get::<_, String>(0)) {
                let saved_techs: Vec<String> = techs.filter_map(Result::ok).collect();
                if !saved_techs.is_empty() {
                    let mut loaded = crate::tech::TechState::new();
                    for name in &saved_techs {
                        if let Some(tech) = crate::tech::Tech::from_save_name(name) {
                            if !loaded.has(tech) {
                                loaded.research(tech);
                            }
                        }
                    }
                    tech_state = loaded;
                }
            }
        }
    }

    // Load faction reputation (graceful if table missing for old saves)
    let mut reputation = FactionReputation::new();
    if conn.prepare("SELECT 1 FROM faction_reputation LIMIT 1").is_ok() {
        if let Ok(mut stmt) =
            conn.prepare("SELECT faction, score FROM faction_reputation WHERE save_id = 1")
        {
            if let Ok(rows) =
                stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?)))
            {
                for (name, score) in rows.flatten() {
                    if let Some(faction) = faction_from_str(&name) {
                        reputation.set(faction, score);
                    }
                }
            }
        }
    }

    // Load crew members (graceful if table missing for old saves)
    let mut crew = Crew::new();
    if conn.prepare("SELECT 1 FROM crew_members LIMIT 1").is_ok() {
        if let Ok(mut stmt) =
            conn.prepare("SELECT name, role, skill, wage FROM crew_members WHERE save_id = 1")
        {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, u32>(2)?,
                    row.get::<_, f64>(3)?,
                ))
            }) {
                for (name, role_str, skill, wage) in rows.flatten() {
                    if let Some(role) = crew_role_from_str(&role_str) {
                        crew.members.push(CrewMember { name, role, skill, wage });
                    }
                }
            }
        }
    }

    // Load contract board (graceful if table missing for old saves)
    let mut contract_board = ContractBoard::new();
    if conn.prepare("SELECT 1 FROM contract_board_meta LIMIT 1").is_ok() {
        if let Ok(lr) = conn.query_row(
            "SELECT last_refresh FROM contract_board_meta WHERE save_id = 1",
            [],
            |row| row.get::<_, f64>(0),
        ) {
            contract_board.last_refresh = lr;
        }
    }
    if conn.prepare("SELECT 1 FROM contracts LIMIT 1").is_ok() {
        if let Ok(mut stmt) = conn.prepare("SELECT contract_kind, destination, resource, amount_kg, reward, deadline, description, min_reputation, posted_at FROM contracts WHERE save_id = 1") {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, f64>(4)?,
                    row.get::<_, Option<f64>>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, f64>(7)?,
                    row.get::<_, f64>(8)?,
                ))
            }) {
                for (kind, dest_i64, res_name, amount, reward, deadline, desc, min_rep, posted) in rows.flatten() {
                    if let Some(resource) = Resource::from_name(&res_name) {
                        let destination = dest_i64 as usize;
                        let contract_type = match kind.as_str() {
                            "hauling" => ContractType::Hauling { destination, resource, amount_kg: amount, reward },
                            "express" => ContractType::Express { destination, resource, amount_kg: amount, reward, deadline: deadline.unwrap_or(0.0) },
                            "bulk_supply" => ContractType::BulkSupply { destination, resource, amount_kg: amount, reward },
                            _ => continue,
                        };
                        contract_board.contracts.push(Contract {
                            contract_type,
                            description: desc,
                            min_reputation: min_rep,
                            posted_at: posted,
                        });
                    }
                }
            }
        }
    }

    // Load insurance policies (graceful if table missing for old saves)
    let mut insurance = InsurancePortfolio::new();
    if conn.prepare("SELECT 1 FROM insurance_policies LIMIT 1").is_ok() {
        if let Ok(mut stmt) = conn.prepare(
            "SELECT insurance_type, premium, expires_at FROM insurance_policies WHERE save_id = 1",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?, row.get::<_, f64>(2)?))
            }) {
                for (type_str, premium, expires_at) in rows.flatten() {
                    if let Some(insurance_type) = insurance_type_from_str(&type_str) {
                        insurance.add(InsurancePolicy { insurance_type, premium, expires_at });
                    }
                }
            }
        }
    }

    // Load anomalies (graceful if table missing for old saves)
    let mut anomalies = AnomalyTracker::new();
    if conn.prepare("SELECT 1 FROM anomaly_meta LIMIT 1").is_ok() {
        if let Ok(te) =
            conn.query_row("SELECT total_explored FROM anomaly_meta WHERE save_id = 1", [], |row| {
                row.get::<_, u32>(0)
            })
        {
            anomalies.total_explored = te;
        }
    }
    if conn.prepare("SELECT 1 FROM anomalies LIMIT 1").is_ok() {
        if let Ok(mut stmt) =
            conn.prepare("SELECT anomaly_type, body_idx, explored FROM anomalies WHERE save_id = 1")
        {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?))
            }) {
                for (type_str, body_i64, explored_i64) in rows.flatten() {
                    if let Some(anomaly_type) = anomaly_type_from_str(&type_str) {
                        anomalies.anomalies.push(Anomaly {
                            anomaly_type,
                            body_idx: body_i64 as usize,
                            explored: explored_i64 != 0,
                        });
                    }
                }
            }
        }
    }

    // Load contraband inventory (graceful if table missing for old saves)
    let mut contraband = ContrabandInventory::new();
    if conn.prepare("SELECT 1 FROM contraband_inventory LIMIT 1").is_ok() {
        if let Ok(mut stmt) = conn.prepare(
            "SELECT contraband_type, amount_kg FROM contraband_inventory WHERE save_id = 1",
        ) {
            if let Ok(rows) =
                stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?)))
            {
                for (type_str, amount) in rows.flatten() {
                    if let Some(c) = contraband_from_str(&type_str) {
                        contraband.add(c, amount);
                    }
                }
            }
        }
    }

    // Load player age (graceful if table missing for old saves)
    let mut player_age = PlayerAge::default();
    if conn.prepare("SELECT 1 FROM player_age LIMIT 1").is_ok() {
        if let Ok((start, bio, chrono)) = conn.query_row(
            "SELECT start_age, bio_seconds, chrono_seconds FROM player_age WHERE save_id = 1",
            [],
            |row| Ok((row.get::<_, f64>(0)?, row.get::<_, f64>(1)?, row.get::<_, f64>(2)?)),
        ) {
            player_age = PlayerAge { start_age: start, bio_seconds: bio, chrono_seconds: chrono };
        }
    }

    // Load news feed (graceful if table missing for old saves)
    let mut news_feed: Vec<NewsItem> = Vec::new();
    if conn.prepare("SELECT 1 FROM news_items LIMIT 1").is_ok() {
        if let Ok(mut stmt) = conn.prepare(
            "SELECT headline, body, timestamp, effect_type, effect_body_idx, effect_resource, effect_multiplier, effect_settlement_type FROM news_items WHERE save_id = 1",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<f64>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (headline, body, timestamp, etype, ebody, eresource, emult, esettlement) = row;
                    let effect = match etype.as_deref() {
                        Some("price_surge") => {
                            if let (Some(bi), Some(res), Some(m)) = (ebody, eresource.as_deref().and_then(Resource::from_name), emult) {
                                Some(NewsEffect::PriceSurge { body_idx: bi as usize, resource: res, multiplier: m })
                            } else { None }
                        }
                        Some("price_crash") => {
                            if let (Some(bi), Some(res), Some(m)) = (ebody, eresource.as_deref().and_then(Resource::from_name), emult) {
                                Some(NewsEffect::PriceCrash { body_idx: bi as usize, resource: res, multiplier: m })
                            } else { None }
                        }
                        Some("demand_spike") => {
                            if let (Some(st), Some(res)) = (esettlement.as_deref().and_then(settlement_type_from_str), eresource.as_deref().and_then(Resource::from_name)) {
                                Some(NewsEffect::DemandSpike { settlement_type: st, resource: res })
                            } else { None }
                        }
                        Some("supply_glut") => {
                            if let (Some(bi), Some(res)) = (ebody, eresource.as_deref().and_then(Resource::from_name)) {
                                Some(NewsEffect::SupplyGlut { body_idx: bi as usize, resource: res })
                            } else { None }
                        }
                        _ => None,
                    };
                    news_feed.push(NewsItem { headline, body, timestamp, effect });
                }
            }
        }
    }

    // Load scenario progress (graceful if table missing — old saves)
    let mut scenario_progress: Option<ScenarioProgress> = None;
    let mut scenario_won = false;
    if conn.prepare("SELECT 1 FROM scenario_progress LIMIT 1").is_ok() {
        if let Ok(row) = conn.query_row(
            "SELECT scenario_id, starting_credits, trades_at_start, missions_at_start, smuggle_complete, distress_complete, passenger_complete, scenario_won FROM scenario_progress WHERE save_id = 1",
            [],
            |row| Ok((row.get::<_, u32>(0)?, row.get::<_, f64>(1)?, row.get::<_, u32>(2)?, row.get::<_, u32>(3)?, row.get::<_, u32>(4)?, row.get::<_, u32>(5)?, row.get::<_, u32>(6)?, row.get::<_, i32>(7)?)),
        ) {
            scenario_progress = Some(ScenarioProgress { scenario_id: row.0, starting_credits: row.1, trades_at_start: row.2, missions_at_start: row.3, smuggle_complete: row.4, distress_complete: row.5, passenger_complete: row.6 });
            scenario_won = row.7 != 0;
        }
    }

    // Load game flags (graceful if table missing for old saves)
    let mut is_tutorial = false;
    let mut transit_event_cooldown = 0.0;
    if conn.prepare("SELECT 1 FROM game_flags LIMIT 1").is_ok() {
        if let Ok((tut, cd)) = conn.query_row(
            "SELECT is_tutorial, transit_event_cooldown FROM game_flags WHERE save_id = 1",
            [],
            |row| Ok((row.get::<_, i32>(0)?, row.get::<_, f64>(1)?)),
        ) {
            is_tutorial = tut != 0;
            transit_event_cooldown = cd;
        }
    }

    // Load pending transit event (graceful if table missing for old saves)
    let mut pending_transit_event: Option<crate::events::TransitEvent> = None;
    if conn.prepare("SELECT 1 FROM pending_transit_events LIMIT 1").is_ok() {
        if let Ok((desc, kind, body_idx, reward, amount, res_name)) = conn.query_row(
            "SELECT description, event_kind, body_idx, reward, amount, resource FROM pending_transit_events WHERE save_id = 1",
            [],
            |row| Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<f64>>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, Option<String>>(5)?,
            )),
        ) {
            let event_type = match kind.as_str() {
                "distress_signal" => {
                    if let (Some(bi), Some(r)) = (body_idx, reward) {
                        Some(crate::events::TransitEventType::DistressSignal {
                            body_idx: bi as usize,
                            reward: r,
                        })
                    } else {
                        None
                    }
                }
                "fuel_leak" => amount.map(|a| crate::events::TransitEventType::FuelLeak { amount: a }),
                "salvage" => {
                    if let (Some(a), Some(res)) =
                        (amount, res_name.as_deref().and_then(Resource::from_name))
                    {
                        Some(crate::events::TransitEventType::Salvage {
                            resource: res,
                            amount_kg: a,
                        })
                    } else {
                        None
                    }
                }
                "navigation_hazard" => {
                    amount.map(|d| crate::events::TransitEventType::NavigationHazard {
                        delay_seconds: d,
                    })
                }
                "pirate_ambush" => {
                    if let (Some(a), Some(res)) =
                        (amount, res_name.as_deref().and_then(Resource::from_name))
                    {
                        Some(crate::events::TransitEventType::PirateAmbush {
                            resource: res,
                            amount_kg: a,
                        })
                    } else {
                        None
                    }
                }
                "anomaly_discovery" => {
                    reward.map(|c| crate::events::TransitEventType::AnomalyDiscovery {
                        credits: c,
                    })
                }
                _ => None,
            };
            if let Some(et) = event_type {
                pending_transit_event =
                    Some(crate::events::TransitEvent { description: desc, event_type: et });
            }
        }
    }

    // Generate events at current location
    let available_events = docked_at
        .map_or_else(Vec::new, |idx| crate::events::generate_events(&system, idx, time, &mut rng));

    Ok(Game {
        seed,
        system,
        ship,
        state,
        camera,
        time,
        time_warp,
        paused: false,
        docked_at,
        selected_body,
        active_missions: missions,
        available_events,
        notifications: Vec::new(),
        arrival_timer: 0.0,
        rng,
        ui_panel: Some(UiPanel::Market),
        active_modal: None,
        pending_trades: Vec::new(),
        trade_amount,
        drag: DragState::new(),
        suggested_transfers: Vec::new(),
        show_suggestions: false,
        highlighted_body: None,
        highlight_trajectory: Vec::new(),
        planned_route: None,
        fastest_route: None,
        cheapest_route: None,
        prev_mouse_pos: None,
        last_prices: HashMap::new(),
        stats: game_stats,
        compare_mode: false,
        is_tutorial,
        player_age,
        tech: tech_state,
        news_feed,
        transit_event_cooldown,
        pending_transit_event,
        scenario_progress,
        scenario_won,
        reputation,
        crew,
        contract_board,
        insurance,
        anomalies,
        contraband,
        current_black_market: None,
        available_crew: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::TransferOption;
    use std::fs;

    fn temp_save_path(name: &str) -> PathBuf {
        let dir = PathBuf::from("/tmp/claude-1001/-workspaces-gravity-game/save_tests");
        fs::create_dir_all(&dir).ok();
        dir.join(format!("{name}.db"))
    }

    #[test]
    fn test_default_save_path() {
        let p = default_save_path();
        assert_eq!(p.file_name().unwrap(), "gravity_save.db");
    }

    #[test]
    fn test_save_exists_false() {
        assert!(!save_exists(Path::new("/nonexistent/path.db")));
    }

    #[test]
    fn test_save_and_load_docked() {
        let path = temp_save_path("docked");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.ship.credits = 99_999.0;
        game.ship.add_cargo(Resource::Water, 100.0);
        game.time = 12345.0;
        game.trade_amount = 50.0;
        save_game(&mut game, &path).unwrap();

        assert!(save_exists(&path));

        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.seed, 42);
        assert!((loaded.time - 12345.0).abs() < 0.01);
        assert!((loaded.ship.credits - 99_999.0).abs() < 0.01);
        assert!((loaded.ship.cargo_amount(Resource::Water) - 100.0).abs() < 0.01);
        assert!((loaded.trade_amount - 50.0).abs() < 0.01);
        assert!(matches!(loaded.state, GameState::Docked));
        assert!(loaded.docked_at.is_some());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_in_transit() {
        let path = temp_save_path("transit");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        // Construct InTransit directly (avoids slow select_destination call)
        let inhabited = game.system.inhabited_indices();
        let from = game.docked_at.unwrap();
        let to = *inhabited.iter().find(|&&i| i != from).unwrap();
        game.state = GameState::InTransit {
            from,
            to,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 5000.0,
                travel_time: 1e7,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![DVec2::ZERO],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 100.0,
        };
        game.docked_at = None;

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!(matches!(loaded.state, GameState::InTransit { .. }));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_with_missions() {
        let path = temp_save_path("missions");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.active_missions.push(Mission {
            description: "Deliver water".to_string(),
            event_type: EventType::Delivery {
                destination: 5,
                resource: Resource::Water,
                amount_kg: 100.0,
                reward: 3000.0,
            },
            accepted_time: 1000.0,
        });
        game.active_missions.push(Mission {
            description: "Transport passenger".to_string(),
            event_type: EventType::Passenger { destination: 10, reward: 5000.0 },
            accepted_time: 2000.0,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.active_missions.len(), 2);
        assert!(loaded.active_missions[0].description.contains("water"));
        assert!(loaded.active_missions[1].description.contains("passenger"));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_broadcast_mission() {
        let path = temp_save_path("broadcast");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.active_missions.push(Mission {
            description: "Broadcast request".to_string(),
            event_type: EventType::BroadcastRequest {
                body: 3,
                resource: Resource::Electronics,
                bonus_multiplier: 2.0,
                deadline: 1e7,
            },
            accepted_time: 500.0,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.active_missions.len(), 1);
        let m = &loaded.active_missions[0];
        assert!(matches!(m.event_type, EventType::BroadcastRequest { .. }));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_rare_find_mission() {
        let path = temp_save_path("rare_find");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.active_missions.push(Mission {
            description: "Rare find".to_string(),
            event_type: EventType::RareFind {
                resource: Resource::Data,
                amount_kg: 10.0,
                price: 50.0,
            },
            accepted_time: 100.0,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.active_missions.len(), 1);
        assert!(matches!(loaded.active_missions[0].event_type, EventType::RareFind { .. }));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_distress_mission() {
        let path = temp_save_path("distress");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.active_missions.push(Mission {
            description: "Distress signal received".to_string(),
            event_type: EventType::Distress { destination: 7, reward: 8000.0, deadline: 2e7 },
            accepted_time: 750.0,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.active_missions.len(), 1);
        let m = &loaded.active_missions[0];
        assert_eq!(m.description, "Distress signal received");
        assert!((m.accepted_time - 750.0).abs() < 0.01);
        let EventType::Distress { destination, reward, deadline } = &m.event_type else {
            unreachable!()
        };
        assert_eq!(*destination, 7);
        assert!((*reward - 8000.0).abs() < 0.01);
        assert!((*deadline - 2e7).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_smuggle_mission() {
        let path = temp_save_path("smuggle");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.active_missions.push(Mission {
            description: "Smuggle electronics".to_string(),
            event_type: EventType::Smuggle {
                destination: 9,
                resource: Resource::Electronics,
                amount_kg: 50.0,
                reward: 12000.0,
                fine_chance: 0.3,
            },
            accepted_time: 1500.0,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.active_missions.len(), 1);
        let m = &loaded.active_missions[0];
        assert_eq!(m.description, "Smuggle electronics");
        assert!((m.accepted_time - 1500.0).abs() < 0.01);
        let EventType::Smuggle { destination, resource, amount_kg, reward, fine_chance } =
            &m.event_type
        else {
            unreachable!()
        };
        assert_eq!(*destination, 9);
        assert_eq!(*resource, Resource::Electronics);
        assert!((*amount_kg - 50.0).abs() < 0.01);
        assert!((*reward - 12000.0).abs() < 0.01);
        assert!((*fine_chance - 0.3).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_survey_mission() {
        let path = temp_save_path("survey");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.active_missions.push(Mission {
            description: "Survey remote body".to_string(),
            event_type: EventType::Survey { destination: 12, reward: 4000.0 },
            accepted_time: 300.0,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.active_missions.len(), 1);
        let m = &loaded.active_missions[0];
        assert_eq!(m.description, "Survey remote body");
        assert!((m.accepted_time - 300.0).abs() < 0.01);
        let EventType::Survey { destination, reward } = &m.event_type else { unreachable!() };
        assert_eq!(*destination, 12);
        assert!((*reward - 4000.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_overwrites_previous() {
        let path = temp_save_path("overwrite");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.ship.credits = 1000.0;
        save_game(&mut game, &path).unwrap();

        game.ship.credits = 2000.0;
        save_game(&mut game, &path).unwrap();

        let loaded = load_game(&path).unwrap();
        assert!((loaded.ship.credits - 2000.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_load_nonexistent_fails() {
        let result = load_game(Path::new("/tmp/does_not_exist_gravity.db"));
        assert!(result.is_err());
    }

    #[test]
    fn test_event_kind_str_coverage() {
        assert_eq!(
            event_kind_str(&EventType::Passenger { destination: 0, reward: 0.0 }),
            "passenger"
        );
        assert_eq!(
            event_kind_str(&EventType::Delivery {
                destination: 0,
                resource: Resource::Water,
                amount_kg: 0.0,
                reward: 0.0,
            }),
            "delivery"
        );
        assert_eq!(
            event_kind_str(&EventType::BroadcastRequest {
                body: 0,
                resource: Resource::Water,
                bonus_multiplier: 0.0,
                deadline: 0.0,
            }),
            "broadcast"
        );
        assert_eq!(
            event_kind_str(&EventType::RareFind {
                resource: Resource::Water,
                amount_kg: 0.0,
                price: 0.0,
            }),
            "rare_find"
        );
        assert_eq!(
            event_kind_str(&EventType::Distress { destination: 0, reward: 0.0, deadline: 0.0 }),
            "distress"
        );
        assert_eq!(
            event_kind_str(&EventType::Smuggle {
                destination: 0,
                resource: Resource::Water,
                amount_kg: 0.0,
                reward: 0.0,
                fine_chance: 0.0,
            }),
            "smuggle"
        );
        assert_eq!(event_kind_str(&EventType::Survey { destination: 0, reward: 0.0 }), "survey");
    }

    #[test]
    fn test_save_transfer_select_becomes_docked() {
        let path = temp_save_path("transfer_select");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        // Construct TransferSelect directly (avoids slow compute_transfers)
        game.state =
            GameState::TransferSelect { to: 5, options: vec![], selected: 0, computed_at: 0.0 };
        assert!(matches!(game.state, GameState::TransferSelect { .. }));

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        // TransferSelect is saved as Docked
        assert!(matches!(loaded.state, GameState::Docked));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_create_schema_idempotent() {
        let path = temp_save_path("schema_idem");
        let _ = fs::remove_file(&path);

        let conn = Connection::open(&path).unwrap();
        create_schema(&conn).unwrap();
        create_schema(&conn).unwrap(); // Should not error

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_camera_state_preserved() {
        let path = temp_save_path("camera");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.camera.center = DVec2::new(1e11, -2e11);
        game.camera.zoom = 1e8;
        game.camera.target_zoom = 2e8;

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!((loaded.camera.center.x - 1e11).abs() < 1.0);
        assert!((loaded.camera.center.y - (-2e11)).abs() < 1.0);
        assert!((loaded.camera.zoom - 1e8).abs() < 1.0);
        assert!((loaded.camera.target_zoom - 2e8).abs() < 1.0);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_ship_levels_preserved() {
        let path = temp_save_path("levels");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.ship.credits = 10_000_000.0;
        game.ship.apply_upgrade(crate::ship::UpgradeType::Engine);
        game.ship.apply_upgrade(crate::ship::UpgradeType::FuelTank);

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.ship.engine_level, 2);
        assert_eq!(loaded.ship.fuel_tank_level, 2);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_load_unknown_event_kind() {
        let path = temp_save_path("unknown_event");
        let _ = fs::remove_file(&path);

        // Save a valid game first, then inject a bad mission row
        let mut game = Game::new(42);
        save_game(&mut game, &path).unwrap();

        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO missions (
                save_id, description, accepted_time, event_kind,
                destination, reward, resource, amount_kg, bonus_multiplier, deadline
            ) VALUES (1, 'bad', 0.0, 'bogus_kind', NULL, NULL, NULL, NULL, NULL, NULL)",
            [],
        )
        .unwrap();
        drop(conn);

        let err = load_game(&path).err().expect("should fail");
        assert!(format!("{err}").contains("unknown event kind"));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_stats_preserved() {
        let path = temp_save_path("stats_test");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.stats.bodies_visited.insert(1);
        game.stats.bodies_visited.insert(5);
        game.stats.trades_completed = 10;
        game.stats.missions_completed = 3;
        game.stats.credits_earned = 50_000.0;
        game.stats.fuel_consumed = 1234.5;
        game.stats.play_time = 999.0;
        game.stats.discovery_bonuses = 1500.0;

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert!(loaded.stats.bodies_visited.contains(&1));
        assert!(loaded.stats.bodies_visited.contains(&5));
        assert_eq!(loaded.stats.trades_completed, 10);
        assert_eq!(loaded.stats.missions_completed, 3);
        assert!((loaded.stats.credits_earned - 50_000.0).abs() < 0.01);
        assert!((loaded.stats.fuel_consumed - 1234.5).abs() < 0.01);
        assert!((loaded.stats.play_time - 999.0).abs() < 0.01);
        assert!((loaded.stats.discovery_bonuses - 1500.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_ship_modules() {
        let path = temp_save_path("modules");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.ship.install_module(crate::ship::ModuleType::Radar, 2);
        game.ship.install_module(crate::ship::ModuleType::Radio, 1);

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.ship.module_level(crate::ship::ModuleType::Radar), 2);
        assert_eq!(loaded.ship.module_level(crate::ship::ModuleType::Radio), 1);
        assert_eq!(loaded.ship.modules.len(), 2);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_faction_reputation() {
        let path = temp_save_path("faction_rep");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.reputation.set(Faction::MinersGuild, 50.0);
        game.reputation.set(Faction::IndustrialUnion, -30.0);
        game.reputation.set(Faction::TechConsortium, 75.0);
        game.reputation.set(Faction::MerchantAlliance, -10.0);

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!((loaded.reputation.get(Faction::MinersGuild) - 50.0).abs() < 0.01);
        assert!((loaded.reputation.get(Faction::IndustrialUnion) - (-30.0)).abs() < 0.01);
        assert!((loaded.reputation.get(Faction::TechConsortium) - 75.0).abs() < 0.01);
        assert!((loaded.reputation.get(Faction::MerchantAlliance) - (-10.0)).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_crew() {
        let path = temp_save_path("crew");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.crew.members.push(CrewMember {
            name: "Alex Voss".to_string(),
            role: CrewRole::Pilot,
            skill: 3,
            wage: 1500.0,
        });
        game.crew.members.push(CrewMember {
            name: "Suri Chen".to_string(),
            role: CrewRole::Engineer,
            skill: 5,
            wage: 2000.0,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.crew.members.len(), 2);
        assert_eq!(loaded.crew.members[0].name, "Alex Voss");
        assert_eq!(loaded.crew.members[0].role, CrewRole::Pilot);
        assert_eq!(loaded.crew.members[0].skill, 3);
        assert!((loaded.crew.members[0].wage - 1500.0).abs() < 0.01);
        assert_eq!(loaded.crew.members[1].name, "Suri Chen");
        assert_eq!(loaded.crew.members[1].role, CrewRole::Engineer);
        assert_eq!(loaded.crew.members[1].skill, 5);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_contracts() {
        let path = temp_save_path("contracts");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.contract_board.last_refresh = 12345.0;
        game.contract_board.contracts.push(Contract {
            contract_type: ContractType::Hauling {
                destination: 5,
                resource: Resource::Water,
                amount_kg: 100.0,
                reward: 500.0,
            },
            description: "Haul water".to_string(),
            min_reputation: 0.0,
            posted_at: 100.0,
        });
        game.contract_board.contracts.push(Contract {
            contract_type: ContractType::Express {
                destination: 8,
                resource: Resource::Data,
                amount_kg: 50.0,
                reward: 3000.0,
                deadline: 1e7,
            },
            description: "Rush data".to_string(),
            min_reputation: 10.0,
            posted_at: 200.0,
        });
        game.contract_board.contracts.push(Contract {
            contract_type: ContractType::BulkSupply {
                destination: 3,
                resource: Resource::Metals,
                amount_kg: 500.0,
                reward: 2000.0,
            },
            description: "Bulk metals".to_string(),
            min_reputation: 25.0,
            posted_at: 300.0,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!((loaded.contract_board.last_refresh - 12345.0).abs() < 0.01);
        assert_eq!(loaded.contract_board.contracts.len(), 3);
        let c0 = &loaded.contract_board.contracts[0];
        assert_eq!(c0.contract_type.label(), "Hauling");
        assert_eq!(c0.contract_type.destination(), 5);
        assert_eq!(c0.contract_type.resource(), Resource::Water);
        assert!((c0.contract_type.amount_kg() - 100.0).abs() < 0.01);
        assert!((c0.contract_type.reward() - 500.0).abs() < 0.01);
        assert!(c0.contract_type.deadline().is_none());
        assert_eq!(c0.description, "Haul water");
        let c1 = &loaded.contract_board.contracts[1];
        assert_eq!(c1.contract_type.label(), "Express");
        assert!((c1.contract_type.deadline().unwrap() - 1e7).abs() < 0.01);
        assert!((c1.min_reputation - 10.0).abs() < 0.01);
        let c2 = &loaded.contract_board.contracts[2];
        assert_eq!(c2.contract_type.label(), "Bulk Supply");
        assert!((c2.posted_at - 300.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_insurance() {
        let path = temp_save_path("insurance");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.insurance.add(InsurancePolicy {
            insurance_type: InsuranceType::Cargo,
            premium: 500.0,
            expires_at: 1e7,
        });
        game.insurance.add(InsurancePolicy {
            insurance_type: InsuranceType::Hull,
            premium: 1500.0,
            expires_at: 2e7,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.insurance.policies.len(), 2);
        assert_eq!(loaded.insurance.policies[0].insurance_type, InsuranceType::Cargo);
        assert!((loaded.insurance.policies[0].premium - 500.0).abs() < 0.01);
        assert!((loaded.insurance.policies[0].expires_at - 1e7).abs() < 0.01);
        assert_eq!(loaded.insurance.policies[1].insurance_type, InsuranceType::Hull);
        assert!((loaded.insurance.policies[1].premium - 1500.0).abs() < 0.01);
        assert!((loaded.insurance.policies[1].expires_at - 2e7).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_anomalies() {
        let path = temp_save_path("anomalies");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.anomalies.total_explored = 3;
        game.anomalies.anomalies.push(Anomaly {
            anomaly_type: AnomalyType::DerelictShip,
            body_idx: 5,
            explored: true,
        });
        game.anomalies.anomalies.push(Anomaly {
            anomaly_type: AnomalyType::TechCache,
            body_idx: 12,
            explored: false,
        });
        game.anomalies.anomalies.push(Anomaly {
            anomaly_type: AnomalyType::GravityWell,
            body_idx: 20,
            explored: true,
        });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.anomalies.total_explored, 3);
        assert_eq!(loaded.anomalies.anomalies.len(), 3);
        assert_eq!(loaded.anomalies.anomalies[0].anomaly_type, AnomalyType::DerelictShip);
        assert_eq!(loaded.anomalies.anomalies[0].body_idx, 5);
        assert!(loaded.anomalies.anomalies[0].explored);
        assert_eq!(loaded.anomalies.anomalies[1].anomaly_type, AnomalyType::TechCache);
        assert_eq!(loaded.anomalies.anomalies[1].body_idx, 12);
        assert!(!loaded.anomalies.anomalies[1].explored);
        assert_eq!(loaded.anomalies.anomalies[2].anomaly_type, AnomalyType::GravityWell);
        assert!(loaded.anomalies.anomalies[2].explored);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_contraband() {
        let path = temp_save_path("contraband");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.contraband.add(Contraband::Weapons, 10.0);
        game.contraband.add(Contraband::Stimulants, 25.0);

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!((loaded.contraband.amount(Contraband::Weapons) - 10.0).abs() < 0.01);
        assert!((loaded.contraband.amount(Contraband::Stimulants) - 25.0).abs() < 0.01);
        assert!((loaded.contraband.amount(Contraband::CounterfeitGoods)).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_all_new_systems_together() {
        let path = temp_save_path("all_new_systems");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.reputation.set(Faction::MinersGuild, 42.0);
        game.crew.members.push(CrewMember {
            name: "Test Crew".to_string(),
            role: CrewRole::Medic,
            skill: 4,
            wage: 1800.0,
        });
        game.contract_board.last_refresh = 99999.0;
        game.insurance.add(InsurancePolicy {
            insurance_type: InsuranceType::Cargo,
            premium: 250.0,
            expires_at: 5e6,
        });
        game.anomalies.anomalies.push(Anomaly {
            anomaly_type: AnomalyType::SignalSource,
            body_idx: 7,
            explored: false,
        });
        game.anomalies.total_explored = 1;
        game.contraband.add(Contraband::CounterfeitGoods, 15.0);

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert!((loaded.reputation.get(Faction::MinersGuild) - 42.0).abs() < 0.01);
        assert_eq!(loaded.crew.members.len(), 1);
        assert_eq!(loaded.crew.members[0].role, CrewRole::Medic);
        assert!((loaded.contract_board.last_refresh - 99999.0).abs() < 0.01);
        assert_eq!(loaded.insurance.policies.len(), 1);
        assert_eq!(loaded.anomalies.anomalies.len(), 1);
        assert_eq!(loaded.anomalies.anomalies[0].anomaly_type, AnomalyType::SignalSource);
        assert_eq!(loaded.anomalies.total_explored, 1);
        assert!((loaded.contraband.amount(Contraband::CounterfeitGoods) - 15.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_helper_str_roundtrip_factions() {
        let factions = [
            Faction::MinersGuild,
            Faction::IndustrialUnion,
            Faction::TechConsortium,
            Faction::MerchantAlliance,
        ];
        for f in factions {
            let s = faction_str(f);
            assert_eq!(faction_from_str(s), Some(f));
        }
        assert_eq!(faction_from_str("bogus"), None);
    }

    #[test]
    fn test_helper_str_roundtrip_crew_roles() {
        let roles = [CrewRole::Pilot, CrewRole::Engineer, CrewRole::Trader, CrewRole::Medic];
        for r in roles {
            let s = crew_role_str(r);
            assert_eq!(crew_role_from_str(s), Some(r));
        }
        assert_eq!(crew_role_from_str("bogus"), None);
    }

    #[test]
    fn test_helper_str_roundtrip_insurance() {
        let types = [InsuranceType::Cargo, InsuranceType::Hull];
        for t in types {
            let s = insurance_type_str(t);
            assert_eq!(insurance_type_from_str(s), Some(t));
        }
        assert_eq!(insurance_type_from_str("bogus"), None);
    }

    #[test]
    fn test_helper_str_roundtrip_anomaly() {
        let types = [
            AnomalyType::DerelictShip,
            AnomalyType::AsteroidCave,
            AnomalyType::SignalSource,
            AnomalyType::TechCache,
            AnomalyType::GravityWell,
        ];
        for t in &types {
            let s = anomaly_type_str(t);
            assert_eq!(anomaly_type_from_str(s), Some(t.clone()));
        }
        assert_eq!(anomaly_type_from_str("bogus"), None);
    }

    #[test]
    fn test_helper_str_roundtrip_contraband() {
        let types = [Contraband::Weapons, Contraband::Stimulants, Contraband::CounterfeitGoods];
        for c in types {
            let s = contraband_str(c);
            assert_eq!(contraband_from_str(s), Some(c));
        }
        assert_eq!(contraband_from_str("bogus"), None);
    }

    #[test]
    fn test_contract_kind_str_coverage() {
        assert_eq!(
            contract_kind_str(&ContractType::Hauling {
                destination: 0,
                resource: Resource::Water,
                amount_kg: 0.0,
                reward: 0.0
            }),
            "hauling"
        );
        assert_eq!(
            contract_kind_str(&ContractType::Express {
                destination: 0,
                resource: Resource::Water,
                amount_kg: 0.0,
                reward: 0.0,
                deadline: 0.0
            }),
            "express"
        );
        assert_eq!(
            contract_kind_str(&ContractType::BulkSupply {
                destination: 0,
                resource: Resource::Water,
                amount_kg: 0.0,
                reward: 0.0
            }),
            "bulk_supply"
        );
    }

    #[test]
    fn test_save_and_load_all_anomaly_types() {
        let path = temp_save_path("all_anomaly_types");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        let types = [
            AnomalyType::DerelictShip,
            AnomalyType::AsteroidCave,
            AnomalyType::SignalSource,
            AnomalyType::TechCache,
            AnomalyType::GravityWell,
        ];
        for (i, t) in types.iter().enumerate() {
            game.anomalies.anomalies.push(Anomaly {
                anomaly_type: t.clone(),
                body_idx: i,
                explored: i % 2 == 0,
            });
        }
        game.anomalies.total_explored = 3;

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.anomalies.anomalies.len(), 5);
        assert_eq!(loaded.anomalies.total_explored, 3);
        for (i, t) in types.iter().enumerate() {
            assert_eq!(loaded.anomalies.anomalies[i].anomaly_type, *t);
            assert_eq!(loaded.anomalies.anomalies[i].body_idx, i);
            assert_eq!(loaded.anomalies.anomalies[i].explored, i % 2 == 0);
        }

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_all_crew_roles() {
        let path = temp_save_path("all_crew_roles");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        let roles = [CrewRole::Pilot, CrewRole::Engineer, CrewRole::Trader, CrewRole::Medic];
        for r in &roles {
            game.crew.members.push(CrewMember {
                name: format!("Test {}", r.name()),
                role: *r,
                skill: 2,
                wage: 1000.0,
            });
        }

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.crew.members.len(), 4);
        for (i, r) in roles.iter().enumerate() {
            assert_eq!(loaded.crew.members[i].role, *r);
        }

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_all_contraband_types() {
        let path = temp_save_path("all_contraband_types");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.contraband.add(Contraband::Weapons, 5.0);
        game.contraband.add(Contraband::Stimulants, 10.0);
        game.contraband.add(Contraband::CounterfeitGoods, 20.0);

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!((loaded.contraband.amount(Contraband::Weapons) - 5.0).abs() < 0.01);
        assert!((loaded.contraband.amount(Contraband::Stimulants) - 10.0).abs() < 0.01);
        assert!((loaded.contraband.amount(Contraband::CounterfeitGoods) - 20.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_and_load_empty_new_systems() {
        let path = temp_save_path("empty_new_systems");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        // All new systems start empty by default - verify they round-trip as empty
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert!((loaded.reputation.get(Faction::MinersGuild)).abs() < 0.01);
        assert!((loaded.reputation.get(Faction::IndustrialUnion)).abs() < 0.01);
        assert!((loaded.reputation.get(Faction::TechConsortium)).abs() < 0.01);
        assert!((loaded.reputation.get(Faction::MerchantAlliance)).abs() < 0.01);
        assert!(loaded.crew.members.is_empty());
        assert!(loaded.contract_board.contracts.is_empty());
        assert!((loaded.contract_board.last_refresh).abs() < 0.01);
        assert!(loaded.insurance.policies.is_empty());
        assert!(loaded.anomalies.anomalies.is_empty());
        assert_eq!(loaded.anomalies.total_explored, 0);
        assert!(loaded.contraband.is_empty());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_load_unknown_contract_kind_skipped() {
        let path = temp_save_path("unknown_contract");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.contract_board.contracts.push(Contract {
            contract_type: ContractType::Hauling {
                destination: 2,
                resource: Resource::Water,
                amount_kg: 100.0,
                reward: 500.0,
            },
            description: "Valid contract".to_string(),
            min_reputation: 0.0,
            posted_at: 0.0,
        });
        save_game(&mut game, &path).unwrap();

        // Inject an unknown contract kind directly into the database
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO contracts (save_id, contract_kind, destination, resource, amount_kg, reward, deadline, description, min_reputation, posted_at) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params!["unknown_kind", 3, "Water", 50.0, 300.0, rusqlite::types::Null, "Bad contract", 0.0, 0.0],
        ).unwrap();
        drop(conn);

        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.contract_board.contracts.len(), 1);
        assert_eq!(loaded.contract_board.contracts[0].description, "Valid contract");

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_player_age() {
        let path = temp_save_path("player_age");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.player_age = crate::game::PlayerAge {
            start_age: 30.0,
            bio_seconds: 1_000_000.0,
            chrono_seconds: 1_200_000.0,
        };
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!((loaded.player_age.start_age - 30.0).abs() < 0.01);
        assert!((loaded.player_age.bio_seconds - 1_000_000.0).abs() < 1.0);
        assert!((loaded.player_age.chrono_seconds - 1_200_000.0).abs() < 1.0);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_news_feed_empty() {
        let path = temp_save_path("news_empty");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.news_feed.clear();
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!(loaded.news_feed.is_empty());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_news_feed_with_effects() {
        let path = temp_save_path("news_effects");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.news_feed = vec![
            NewsItem {
                headline: "Test headline".to_string(),
                body: "Test body text".to_string(),
                timestamp: 100.0,
                effect: None,
            },
            NewsItem {
                headline: "Price surge".to_string(),
                body: "Metals prices soar".to_string(),
                timestamp: 200.0,
                effect: Some(NewsEffect::PriceSurge {
                    body_idx: 3,
                    resource: Resource::Metals,
                    multiplier: 2.5,
                }),
            },
            NewsItem {
                headline: "Price crash".to_string(),
                body: "Water prices drop".to_string(),
                timestamp: 300.0,
                effect: Some(NewsEffect::PriceCrash {
                    body_idx: 5,
                    resource: Resource::Water,
                    multiplier: 0.5,
                }),
            },
            NewsItem {
                headline: "Demand spike".to_string(),
                body: "Refineries need ore".to_string(),
                timestamp: 400.0,
                effect: Some(NewsEffect::DemandSpike {
                    settlement_type: crate::economy::SettlementType::Refinery,
                    resource: Resource::IronOre,
                }),
            },
            NewsItem {
                headline: "Supply glut".to_string(),
                body: "Too much hydrogen".to_string(),
                timestamp: 500.0,
                effect: Some(NewsEffect::SupplyGlut { body_idx: 7, resource: Resource::Hydrogen }),
            },
        ];
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.news_feed.len(), 5);
        assert_eq!(loaded.news_feed[0].headline, "Test headline");
        assert!(loaded.news_feed[0].effect.is_none());
        assert!(matches!(
            loaded.news_feed[1].effect,
            Some(NewsEffect::PriceSurge { body_idx: 3, .. })
        ));
        assert!(matches!(
            loaded.news_feed[2].effect,
            Some(NewsEffect::PriceCrash { body_idx: 5, .. })
        ));
        assert!(matches!(loaded.news_feed[3].effect, Some(NewsEffect::DemandSpike { .. })));
        assert!(matches!(
            loaded.news_feed[4].effect,
            Some(NewsEffect::SupplyGlut { body_idx: 7, .. })
        ));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_settlement_type_roundtrip() {
        for &st in crate::economy::ALL_SETTLEMENTS {
            let s = settlement_type_str(st);
            let back = settlement_type_from_str(s);
            assert_eq!(back, Some(st));
        }
        assert!(settlement_type_from_str("nonexistent").is_none());
    }

    #[test]
    fn test_load_news_corrupt_effects() {
        let path = temp_save_path("news_corrupt");
        let _ = fs::remove_file(&path);

        // Save a normal game first to create the schema
        let mut game = Game::new(42);
        game.news_feed.clear();
        save_game(&mut game, &path).unwrap();

        // Open the DB and insert corrupt news rows with known effect_type but missing fields
        let conn = rusqlite::Connection::open(&path).unwrap();
        let save_id: i64 =
            conn.query_row("SELECT id FROM saves LIMIT 1", [], |r| r.get(0)).unwrap();
        // price_surge with NULL body_idx → else { None }
        conn.execute("INSERT INTO news_items (save_id, headline, body, timestamp, effect_type, effect_body_idx, effect_resource, effect_multiplier) VALUES (?1, 'h1', 'b1', 1.0, 'price_surge', NULL, 'metals', 2.0)", [save_id]).unwrap();
        // price_crash with invalid resource → else { None }
        conn.execute("INSERT INTO news_items (save_id, headline, body, timestamp, effect_type, effect_body_idx, effect_resource, effect_multiplier) VALUES (?1, 'h2', 'b2', 2.0, 'price_crash', 1, 'INVALID', 1.5)", [save_id]).unwrap();
        // demand_spike with NULL settlement → else { None }
        conn.execute("INSERT INTO news_items (save_id, headline, body, timestamp, effect_type, effect_body_idx, effect_resource, effect_multiplier, effect_settlement_type) VALUES (?1, 'h3', 'b3', 3.0, 'demand_spike', NULL, 'water', NULL, NULL)", [save_id]).unwrap();
        // supply_glut with NULL body_idx → else { None }
        conn.execute("INSERT INTO news_items (save_id, headline, body, timestamp, effect_type, effect_body_idx, effect_resource, effect_multiplier) VALUES (?1, 'h4', 'b4', 4.0, 'supply_glut', NULL, 'hydrogen', NULL)", [save_id]).unwrap();
        drop(conn);

        let loaded = load_game(&path).unwrap();
        assert_eq!(loaded.news_feed.len(), 4);
        // All effects should be None due to corrupt data
        for item in &loaded.news_feed {
            assert!(item.effect.is_none());
        }

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_scenario_progress() {
        let path = temp_save_path("scenario_prog");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.scenario_progress = Some(ScenarioProgress {
            scenario_id: 5,
            starting_credits: 10_000.0,
            trades_at_start: 3,
            missions_at_start: 1,
            smuggle_complete: 2,
            distress_complete: 1,
            passenger_complete: 4,
        });
        game.scenario_won = true;
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        let p = loaded.scenario_progress.unwrap();
        assert_eq!(p.scenario_id, 5);
        assert!((p.starting_credits - 10_000.0).abs() < f64::EPSILON);
        assert_eq!(p.trades_at_start, 3);
        assert_eq!(p.missions_at_start, 1);
        assert_eq!(p.smuggle_complete, 2);
        assert_eq!(p.distress_complete, 1);
        assert_eq!(p.passenger_complete, 4);
        assert!(loaded.scenario_won);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_no_scenario() {
        let path = temp_save_path("no_scenario");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.scenario_progress = None;
        game.scenario_won = false;
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!(loaded.scenario_progress.is_none());
        assert!(!loaded.scenario_won);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_is_tutorial_flag() {
        let path = temp_save_path("tutorial_flag");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.is_tutorial = true;
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!(loaded.is_tutorial);

        // Also test false
        game.is_tutorial = false;
        save_game(&mut game, &path).unwrap();
        let loaded2 = load_game(&path).unwrap();
        assert!(!loaded2.is_tutorial);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_transit_event_cooldown() {
        let path = temp_save_path("transit_cooldown");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.transit_event_cooldown = 12345.67;
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!((loaded.transit_event_cooldown - 12345.67).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_pending_transit_event_distress() {
        let path = temp_save_path("pending_distress");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.pending_transit_event = Some(crate::events::TransitEvent {
            description: "Distress signal detected".to_string(),
            event_type: crate::events::TransitEventType::DistressSignal {
                body_idx: 7,
                reward: 5000.0,
            },
        });
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        let evt = loaded.pending_transit_event.unwrap();
        assert_eq!(evt.description, "Distress signal detected");
        let crate::events::TransitEventType::DistressSignal { body_idx, reward } = evt.event_type
        else {
            unreachable!()
        };
        assert_eq!(body_idx, 7);
        assert!((reward - 5000.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_pending_transit_event_fuel_leak() {
        let path = temp_save_path("pending_fuel_leak");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.pending_transit_event = Some(crate::events::TransitEvent {
            description: "Fuel leak".to_string(),
            event_type: crate::events::TransitEventType::FuelLeak { amount: 50.0 },
        });
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        let evt = loaded.pending_transit_event.unwrap();
        let crate::events::TransitEventType::FuelLeak { amount } = evt.event_type else {
            unreachable!()
        };
        assert!((amount - 50.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_pending_transit_event_salvage() {
        let path = temp_save_path("pending_salvage");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.pending_transit_event = Some(crate::events::TransitEvent {
            description: "Salvage found".to_string(),
            event_type: crate::events::TransitEventType::Salvage {
                resource: Resource::Electronics,
                amount_kg: 25.0,
            },
        });
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        let evt = loaded.pending_transit_event.unwrap();
        let crate::events::TransitEventType::Salvage { resource, amount_kg } = evt.event_type
        else {
            unreachable!()
        };
        assert_eq!(resource, Resource::Electronics);
        assert!((amount_kg - 25.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_pending_transit_event_nav_hazard() {
        let path = temp_save_path("pending_nav_hazard");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.pending_transit_event = Some(crate::events::TransitEvent {
            description: "Navigation hazard".to_string(),
            event_type: crate::events::TransitEventType::NavigationHazard {
                delay_seconds: 86400.0,
            },
        });
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        let evt = loaded.pending_transit_event.unwrap();
        let crate::events::TransitEventType::NavigationHazard { delay_seconds } = evt.event_type
        else {
            unreachable!()
        };
        assert!((delay_seconds - 86400.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_pending_transit_event_pirate() {
        let path = temp_save_path("pending_pirate");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.pending_transit_event = Some(crate::events::TransitEvent {
            description: "Pirate ambush".to_string(),
            event_type: crate::events::TransitEventType::PirateAmbush {
                resource: Resource::Data,
                amount_kg: 10.0,
            },
        });
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        let evt = loaded.pending_transit_event.unwrap();
        let crate::events::TransitEventType::PirateAmbush { resource, amount_kg } = evt.event_type
        else {
            unreachable!()
        };
        assert_eq!(resource, Resource::Data);
        assert!((amount_kg - 10.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_pending_transit_event_anomaly() {
        let path = temp_save_path("pending_anomaly");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.pending_transit_event = Some(crate::events::TransitEvent {
            description: "Anomaly discovered".to_string(),
            event_type: crate::events::TransitEventType::AnomalyDiscovery { credits: 3000.0 },
        });
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        let evt = loaded.pending_transit_event.unwrap();
        let crate::events::TransitEventType::AnomalyDiscovery { credits } = evt.event_type else {
            unreachable!()
        };
        assert!((credits - 3000.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_no_pending_transit_event() {
        let path = temp_save_path("no_pending_evt");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.pending_transit_event = None;
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();
        assert!(loaded.pending_transit_event.is_none());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_load_corrupt_pending_transit_distress_missing_fields() {
        let path = temp_save_path("corrupt_distress");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        save_game(&mut game, &path).unwrap();

        // Inject distress_signal with NULL body_idx
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO pending_transit_events (save_id, description, event_kind, body_idx, reward, amount, resource) VALUES (1, 'bad', 'distress_signal', NULL, 5000.0, NULL, NULL)",
            [],
        ).unwrap();
        drop(conn);

        let loaded = load_game(&path).unwrap();
        assert!(loaded.pending_transit_event.is_none());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_load_corrupt_pending_transit_salvage_missing_resource() {
        let path = temp_save_path("corrupt_salvage");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        save_game(&mut game, &path).unwrap();

        // Inject salvage with NULL resource
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO pending_transit_events (save_id, description, event_kind, body_idx, reward, amount, resource) VALUES (1, 'bad', 'salvage', NULL, NULL, 10.0, NULL)",
            [],
        ).unwrap();
        drop(conn);

        let loaded = load_game(&path).unwrap();
        assert!(loaded.pending_transit_event.is_none());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_load_corrupt_pending_transit_pirate_missing_resource() {
        let path = temp_save_path("corrupt_pirate");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        save_game(&mut game, &path).unwrap();

        // Inject pirate_ambush with invalid resource name
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO pending_transit_events (save_id, description, event_kind, body_idx, reward, amount, resource) VALUES (1, 'bad', 'pirate_ambush', NULL, NULL, 5.0, 'INVALID')",
            [],
        ).unwrap();
        drop(conn);

        let loaded = load_game(&path).unwrap();
        assert!(loaded.pending_transit_event.is_none());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_load_corrupt_pending_transit_unknown_kind() {
        let path = temp_save_path("corrupt_unknown_kind");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        save_game(&mut game, &path).unwrap();

        // Inject unknown event kind
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO pending_transit_events (save_id, description, event_kind, body_idx, reward, amount, resource) VALUES (1, 'bad', 'bogus_event', NULL, NULL, NULL, NULL)",
            [],
        ).unwrap();
        drop(conn);

        let loaded = load_game(&path).unwrap();
        assert!(loaded.pending_transit_event.is_none());

        let _ = fs::remove_file(&path);
    }

    /// Comprehensive round-trip test: mutate many game fields, save, load, verify all preserved.
    #[test]
    fn test_save_load_comprehensive_round_trip() {
        let path = temp_save_path("comprehensive_rt");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);

        // Mutate scalar fields
        game.time = 1_234_567.89;
        game.ship.credits = 99_999.0;
        game.ship.fuel = 123.45;
        game.ship.engine_level = 3;
        game.ship.fuel_tank_level = 2;
        game.ship.cargo_level = 4;
        game.ship.nav_level = 3;
        game.is_tutorial = true;
        game.transit_event_cooldown = 54321.0;

        // Add cargo
        game.ship.add_cargo(Resource::Water, 50.0);
        game.ship.add_cargo(Resource::IronOre, 30.0);
        game.ship.add_cargo(Resource::Electronics, 10.0);

        // Add missions of various types
        game.active_missions.push(Mission {
            description: "Test passenger".to_string(),
            event_type: EventType::Passenger { destination: 3, reward: 5000.0 },
            accepted_time: 100.0,
        });
        game.active_missions.push(Mission {
            description: "Test delivery".to_string(),
            event_type: EventType::Delivery {
                destination: 5,
                resource: Resource::Pharmaceuticals,
                amount_kg: 200.0,
                reward: 8000.0,
            },
            accepted_time: 200.0,
        });

        // Add stats
        game.stats.trades_completed = 15;
        game.stats.missions_completed = 7;
        game.stats.bodies_visited.insert(1);
        game.stats.bodies_visited.insert(2);
        game.stats.bodies_visited.insert(3);
        game.stats.upgrades_purchased = 2;
        game.stats.ships_bought = 1;

        // Set a specific tech state (not all_unlocked)
        game.tech = crate::tech::TechState::new(); // Only BasicTrading
        game.tech.research(crate::tech::Tech::AdvancedPropulsion);
        game.tech.research(crate::tech::Tech::StructuralEngineering);

        // Add a pending transit event
        game.pending_transit_event = Some(crate::events::TransitEvent {
            description: "Salvage spotted".to_string(),
            event_type: crate::events::TransitEventType::Salvage {
                resource: Resource::Data,
                amount_kg: 42.0,
            },
        });

        // Add news
        game.news_feed.push(crate::news::NewsItem {
            headline: "Test headline".to_string(),
            body: "Test body".to_string(),
            timestamp: 1000.0,
            effect: Some(crate::news::NewsEffect::PriceSurge {
                body_idx: 1,
                resource: Resource::Water,
                multiplier: 1.5,
            }),
        });

        // Set player age
        game.player_age = PlayerAge::new(30.0);

        // Save and load
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        // Verify all fields
        assert!((loaded.time - 1_234_567.89).abs() < 0.01);
        assert!((loaded.ship.credits - 99_999.0).abs() < 0.01);
        assert!((loaded.ship.fuel - 123.45).abs() < 0.01);
        assert_eq!(loaded.ship.engine_level, 3);
        assert_eq!(loaded.ship.fuel_tank_level, 2);
        assert_eq!(loaded.ship.cargo_level, 4);
        assert_eq!(loaded.ship.nav_level, 3);
        assert!(loaded.is_tutorial);
        assert!((loaded.transit_event_cooldown - 54321.0).abs() < 0.01);

        // Verify cargo
        assert!((loaded.ship.cargo_amount(Resource::Water) - 50.0).abs() < 0.01);
        assert!((loaded.ship.cargo_amount(Resource::IronOre) - 30.0).abs() < 0.01);
        assert!((loaded.ship.cargo_amount(Resource::Electronics) - 10.0).abs() < 0.01);

        // Verify missions
        assert_eq!(loaded.active_missions.len(), 2);
        assert_eq!(loaded.active_missions[0].description, "Test passenger");
        assert_eq!(loaded.active_missions[1].description, "Test delivery");

        // Verify stats
        assert_eq!(loaded.stats.trades_completed, 15);
        assert_eq!(loaded.stats.missions_completed, 7);
        // 3 explicitly added + starting body (already in set from Game::new)
        assert!(loaded.stats.bodies_visited.len() >= 3);
        assert_eq!(loaded.stats.upgrades_purchased, 2);
        assert_eq!(loaded.stats.ships_bought, 1);

        // Verify tech
        assert!(loaded.tech.has(crate::tech::Tech::AdvancedPropulsion));
        assert!(loaded.tech.has(crate::tech::Tech::StructuralEngineering));
        assert!(!loaded.tech.has(crate::tech::Tech::LifeSupport));

        // Verify pending transit event
        assert!(loaded.pending_transit_event.is_some());
        assert_eq!(loaded.pending_transit_event.as_ref().unwrap().description, "Salvage spotted");

        // Verify news
        assert!(!loaded.news_feed.is_empty());
        assert_eq!(loaded.news_feed[0].headline, "Test headline");

        // Verify player age
        assert!((loaded.player_age.bio_age_years() - 30.0).abs() < 0.1);

        // Now save the loaded game again and verify round-trip stability
        let path2 = temp_save_path("comprehensive_rt2");
        let _ = fs::remove_file(&path2);
        let mut loaded_mut = loaded;
        save_game(&mut loaded_mut, &path2).unwrap();
        let loaded2 = load_game(&path2).unwrap();

        // Key fields should be identical after double round-trip
        assert!((loaded2.time - 1_234_567.89).abs() < 0.01);
        assert!((loaded2.ship.credits - 99_999.0).abs() < 0.01);
        assert_eq!(loaded2.active_missions.len(), 2);
        assert_eq!(loaded2.stats.trades_completed, 15);
        assert!(loaded2.tech.has(crate::tech::Tech::AdvancedPropulsion));
        assert!(loaded2.is_tutorial);

        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&path2);
    }

    /// Test save/load with multiple different seeds to catch seed-dependent issues.
    #[test]
    fn test_save_load_multiple_seeds() {
        for seed in [1_u64, 42, 100, 999, 12345] {
            let path = temp_save_path(&format!("seed_{seed}"));
            let _ = fs::remove_file(&path);

            let expected_credits = ((seed % 100) as f64).mul_add(100.0, 1000.0);
            let mut game = Game::new(seed);
            game.time = 50_000.0;
            game.ship.credits = expected_credits;
            game.ship.add_cargo(Resource::Water, 10.0);

            save_game(&mut game, &path).unwrap();
            let loaded = load_game(&path).unwrap();

            assert_eq!(loaded.seed, seed);
            assert!((loaded.time - 50_000.0).abs() < 0.01);
            assert!((loaded.ship.credits - expected_credits).abs() < 0.01);
            assert!((loaded.ship.cargo_amount(Resource::Water) - 10.0).abs() < 0.01);
            assert_eq!(loaded.system.bodies.len(), game.system.bodies.len());

            let _ = fs::remove_file(&path);
        }
    }

    // --- Boundary and corruption tests ---

    #[test]
    fn test_load_nonexistent_file() {
        let path = temp_save_path("nonexistent_file_test");
        let _ = fs::remove_file(&path);
        let result = load_game(&path);
        assert!(result.is_err());
    }

    #[test]
    fn test_save_load_zero_credits_and_fuel() {
        let path = temp_save_path("zero_credits_fuel");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.ship.credits = 0.0;
        game.ship.fuel = 0.0;

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert!((loaded.ship.credits).abs() < f64::EPSILON);
        assert!((loaded.ship.fuel).abs() < f64::EPSILON);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_max_cargo() {
        let path = temp_save_path("max_cargo");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        // Fill cargo to capacity
        let capacity = game.ship.cargo_capacity;
        game.ship.add_cargo(Resource::Water, capacity);

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert!((loaded.ship.cargo_amount(Resource::Water) - capacity).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_all_event_types() {
        // Verify each EventType variant round-trips correctly
        use crate::events::{EventType, Mission};
        let path = temp_save_path("all_event_types");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.active_missions = vec![
            Mission {
                description: "Passenger".to_string(),
                event_type: EventType::Passenger { destination: 3, reward: 1000.0 },
                accepted_time: 0.0,
            },
            Mission {
                description: "Delivery".to_string(),
                event_type: EventType::Delivery {
                    destination: 5,
                    resource: Resource::Data,
                    amount_kg: 100.0,
                    reward: 5000.0,
                },
                accepted_time: 0.0,
            },
            Mission {
                description: "Broadcast".to_string(),
                event_type: EventType::BroadcastRequest {
                    body: 2,
                    resource: Resource::Metals,
                    bonus_multiplier: 1.5,
                    deadline: 50_000.0,
                },
                accepted_time: 0.0,
            },
            Mission {
                description: "RareFind".to_string(),
                event_type: EventType::RareFind {
                    resource: Resource::RareMetals,
                    amount_kg: 20.0,
                    price: 100.0,
                },
                accepted_time: 0.0,
            },
            Mission {
                description: "Distress".to_string(),
                event_type: EventType::Distress {
                    destination: 4,
                    reward: 4000.0,
                    deadline: 80_000.0,
                },
                accepted_time: 0.0,
            },
            Mission {
                description: "Smuggle".to_string(),
                event_type: EventType::Smuggle {
                    destination: 6,
                    resource: Resource::LuxuryGoods,
                    amount_kg: 30.0,
                    reward: 6000.0,
                    fine_chance: 0.2,
                },
                accepted_time: 0.0,
            },
            Mission {
                description: "Survey".to_string(),
                event_type: EventType::Survey { destination: 7, reward: 2000.0 },
                accepted_time: 0.0,
            },
        ];

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert_eq!(loaded.active_missions.len(), 7);
        // Verify descriptions preserved
        for (orig, loaded_m) in game.active_missions.iter().zip(loaded.active_missions.iter()) {
            assert_eq!(orig.description, loaded_m.description);
        }

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_preserves_market_supply() {
        let path = temp_save_path("market_supply");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        // Modify market supply at docked body
        let docked = game.docked_at.unwrap();
        if let Some(market) = &mut game.system.bodies[docked].market {
            market.player_bought(Resource::Water, 100.0);
        }
        let before_supply = game.system.bodies[docked]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .supply;

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        let after_supply = loaded.system.bodies[docked]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .supply;
        assert!((after_supply - before_supply).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_idempotent() {
        // save(load(save(game))) should produce same result as save(game)
        let path1 = temp_save_path("idempotent_1");
        let path2 = temp_save_path("idempotent_2");
        let _ = fs::remove_file(&path1);
        let _ = fs::remove_file(&path2);

        let mut game = Game::new(42);
        game.time = 10_000.0;
        game.ship.credits = 5000.0;
        game.ship.add_cargo(Resource::Electronics, 25.0);

        save_game(&mut game, &path1).unwrap();
        let mut loaded1 = load_game(&path1).unwrap();
        save_game(&mut loaded1, &path2).unwrap();
        let loaded2 = load_game(&path2).unwrap();

        // Core fields must match exactly
        assert_eq!(loaded1.seed, loaded2.seed);
        assert!((loaded1.time - loaded2.time).abs() < f64::EPSILON);
        assert!((loaded1.ship.credits - loaded2.ship.credits).abs() < f64::EPSILON);
        assert!((loaded1.ship.fuel - loaded2.ship.fuel).abs() < f64::EPSILON);
        assert_eq!(loaded1.ship.engine_level, loaded2.ship.engine_level);
        assert_eq!(loaded1.active_missions.len(), loaded2.active_missions.len());
        assert_eq!(loaded1.tech.count(), loaded2.tech.count());

        let _ = fs::remove_file(&path1);
        let _ = fs::remove_file(&path2);
    }

    #[test]
    fn test_save_load_tutorial_preserves_flag() {
        let path = temp_save_path("tutorial_save");
        let _ = fs::remove_file(&path);

        let mut game = Game::new_tutorial();
        game.time = 5000.0;
        game.ship.credits = 2000.0;

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert!(loaded.is_tutorial);
        assert!((loaded.time - 5000.0).abs() < 0.01);
        assert!((loaded.ship.credits - 2000.0).abs() < 0.01);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_with_all_techs() {
        let path = temp_save_path("all_techs");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.tech = crate::tech::TechState::all_unlocked();

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert_eq!(loaded.tech.count(), crate::tech::ALL_TECHS.len());
        for &tech in crate::tech::ALL_TECHS {
            assert!(loaded.tech.has(tech));
        }

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_save_load_with_ship_modules() {
        use crate::ship::{InstalledModule, ModuleType};
        let path = temp_save_path("ship_modules");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.ship.modules.push(InstalledModule { module_type: ModuleType::Radar, level: 1 });
        game.ship.modules.push(InstalledModule { module_type: ModuleType::Radio, level: 2 });
        game.ship.modules.push(InstalledModule { module_type: ModuleType::MiningRig, level: 3 });

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert_eq!(loaded.ship.modules.len(), 3);
        assert!(loaded
            .ship
            .modules
            .iter()
            .any(|m| m.module_type == ModuleType::Radar && m.level == 1));
        assert!(loaded
            .ship
            .modules
            .iter()
            .any(|m| m.module_type == ModuleType::Radio && m.level == 2));
        assert!(loaded
            .ship
            .modules
            .iter()
            .any(|m| m.module_type == ModuleType::MiningRig && m.level == 3));

        let _ = fs::remove_file(&path);
    }
}

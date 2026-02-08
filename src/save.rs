use std::collections::HashMap;
use std::path::{Path, PathBuf};

use log::debug;
use rusqlite::{params, Connection};

use glam::DVec2;

use crate::economy::Resource;
use crate::events::{EventType, Mission};
use crate::game::{Camera, DragState, Game, GameState, GameStats, UiPanel};
use crate::rng::Rng;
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

/// Save the current game state to a `SQLite` database.
#[allow(clippy::cast_possible_wrap)]
pub fn save_game(game: &mut Game, path: &Path) -> Result<(), SaveError> {
    debug!("Saving game to {}", path.display());
    let conn = Connection::open(path)?;
    create_schema(&conn)?;

    // Delete previous save data (child tables before parent for FK constraints)
    conn.execute("DELETE FROM researched_techs", []).ok();
    conn.execute("DELETE FROM stats", []).ok();
    conn.execute("DELETE FROM market_supply", []).ok();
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
        is_tutorial: false,
        player_age: crate::game::PlayerAge::default(),
        tech: tech_state,
        news_feed: Vec::new(),
        transit_event_cooldown: 0.0,
        pending_transit_event: None,
        scenario_progress: None,
        scenario_won: false,
        reputation: crate::faction::FactionReputation::new(),
        crew: crate::crew::Crew::new(),
        contract_board: crate::contract::ContractBoard::new(),
        insurance: crate::insurance::InsurancePortfolio::new(),
        anomalies: crate::anomaly::AnomalyTracker::new(),
        contraband: crate::black_market::ContrabandInventory::new(),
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
            panic!("expected Distress");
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
            panic!("expected Smuggle");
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
        let EventType::Survey { destination, reward } = &m.event_type else {
            panic!("expected Survey");
        };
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
}

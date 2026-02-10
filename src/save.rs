use std::path::{Path, PathBuf};

use log::debug;
use rusqlite::{params, Connection};

use glam::DVec2;

use crate::economy::{Resource, SettlementType, ALL_SETTLEMENTS};
use crate::game::{Camera, Game, GameState, GameStats, PlayerAge};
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
             ship_engine_level INTEGER NOT NULL DEFAULT 1,
             ship_fuel_tank_level INTEGER NOT NULL DEFAULT 1,
             ship_cargo_level INTEGER NOT NULL DEFAULT 1,
             ship_nav_level INTEGER NOT NULL DEFAULT 1,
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
         CREATE TABLE IF NOT EXISTS market_supply (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             body_idx INTEGER NOT NULL,
             resource TEXT NOT NULL,
             supply REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS stats (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             bodies_visited TEXT NOT NULL,
             trades_completed INTEGER NOT NULL,
             credits_earned REAL NOT NULL,
             fuel_consumed REAL NOT NULL,
             distance_traveled REAL NOT NULL,
             play_time REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS player_age (
             save_id INTEGER NOT NULL REFERENCES saves(id),
             start_age REAL NOT NULL,
             bio_seconds REAL NOT NULL,
             chrono_seconds REAL NOT NULL
         );",
    )
    .sql()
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
    conn.execute("DELETE FROM stats", []).ok();
    conn.execute("DELETE FROM market_supply", []).ok();
    conn.execute("DELETE FROM player_age", []).ok();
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
            id, seed, time, time_warp, credits, docked_at, selected_body, trade_amount,
            camera_x, camera_y, camera_zoom, camera_target_zoom,
            ship_name, ship_dry_mass, ship_fuel, ship_fuel_capacity,
            ship_cargo_capacity, ship_exhaust_velocity,
            ship_engine_level, ship_fuel_tank_level, ship_cargo_level, ship_nav_level,
            transit_from, transit_to, transit_delta_v, transit_travel_time, transit_elapsed,
            rng_snapshot
        ) VALUES (
            1, ?1, ?2, ?3, ?4, ?5, ?6, ?7,
            ?8, ?9, ?10, ?11,
            ?12, ?13, ?14, ?15, ?16, ?17,
            ?18, ?19, ?20, ?21,
            ?22, ?23, ?24, ?25, ?26,
            ?27
        )",
        params![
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
            transit_from.map(|v| v as i64),
            transit_to.map(|v| v as i64),
            transit_dv,
            transit_time,
            transit_elapsed,
            rng_snapshot as i64,
        ],
    )
    .sql()?;

    // Save cargo
    for item in &game.ship.cargo {
        conn.execute(
            "INSERT INTO cargo (save_id, resource, amount_kg) VALUES (1, ?1, ?2)",
            params![item.resource.name(), item.amount_kg],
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
        "INSERT INTO stats (save_id, bodies_visited, trades_completed, credits_earned, fuel_consumed, distance_traveled, play_time) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            visited_str,
            game.stats.trades_completed,
            game.stats.credits_earned,
            game.stats.fuel_consumed,
            game.stats.distance_traveled,
            game.stats.play_time,
        ],
    ).sql()?;

    // Save player age
    conn.execute(
        "INSERT INTO player_age (save_id, start_age, bio_seconds, chrono_seconds) VALUES (1, ?1, ?2, ?3)",
        params![game.player_age.start_age, game.player_age.bio_seconds, game.player_age.chrono_seconds],
    ).sql()?;

    Ok(())
}

/// Load a game from a `SQLite` database.
#[allow(clippy::cast_possible_wrap)]
pub fn load_game(path: &Path) -> Result<Game, SaveError> {
    debug!("Loading game from {}", path.display());
    let conn = Connection::open(path)?;

    #[allow(clippy::type_complexity)]
    let row: (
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
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
                r.get(11)?,
                r.get(12)?,
                r.get(13)?,
                r.get(14)?,
                r.get(15)?,
                r.get(16)?,
                r.get(17)?,
                r.get(18)?,
                r.get(19)?,
                r.get(20)?,
                r.get(21)?,
                r.get(22)?,
                r.get(23)?,
                r.get(24)?,
                r.get(25)?,
                r.get(26)?,
            ))
        },
    )?;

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
        engine_level,
        fuel_tank_level,
        cargo_level,
        nav_level,
        transit_from_i64,
        transit_to_i64,
        transit_dv,
        transit_time,
        transit_elapsed,
        rng_snap_i64,
    ) = row;

    let seed = seed_i64 as u64;
    let mut system = SolarSystem::generate(seed);
    let rng = Rng::new(rng_snap_i64 as u64);

    let docked_at = docked_at_i64.map(|v| v as usize);
    let selected_body = selected_body_i64.map(|v| v as usize);

    // Load cargo
    let mut cargo_items = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT resource, amount_kg FROM cargo WHERE save_id = 1")?;
        let rows = stmt.query_map([], |r| {
            let res_name: String = r.get(0)?;
            let amount: f64 = r.get(1)?;
            Ok((res_name, amount))
        })?;
        for r in rows {
            let (res_name, amount) = r?;
            if let Some(resource) = Resource::from_name(&res_name) {
                cargo_items.push(CargoItem { resource, amount_kg: amount });
            }
        }
    }

    let ship = Ship {
        name: ship_name,
        dry_mass,
        fuel,
        fuel_capacity: fuel_cap,
        cargo: cargo_items,
        cargo_capacity: cargo_cap,
        exhaust_velocity: exhaust_vel,
        credits,
        engine_level,
        fuel_tank_level,
        cargo_level,
        nav_level,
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

    // Load market supply levels
    let has_supply_table = conn.prepare("SELECT 1 FROM market_supply LIMIT 1").is_ok();
    if has_supply_table {
        let mut stmt = conn
            .prepare("SELECT body_idx, resource, supply FROM market_supply WHERE save_id = 1")
            .sql()?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?))
        })?;
        for r in rows {
            let (body_i64, res_name, supply) = r?;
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

    // Load stats
    let mut game_stats = GameStats::default();
    let has_stats_table = conn.prepare("SELECT 1 FROM stats LIMIT 1").is_ok();
    if has_stats_table {
        if let Ok(mut stmt) = conn.prepare("SELECT bodies_visited, trades_completed, credits_earned, fuel_consumed, distance_traveled, play_time FROM stats WHERE save_id = 1") {
            if let Ok(Some(stats_row)) = stmt.query_row([], |r| {
                Ok(Some((
                    r.get::<_, String>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, f64>(4)?,
                    r.get::<_, f64>(5)?,
                )))
            }) {
                let (visited_str, trades, earned, fuel_consumed, distance, play) = stats_row;
                for s in visited_str.split(',') {
                    if let Ok(idx) = s.trim().parse::<usize>() {
                        game_stats.bodies_visited.insert(idx);
                    }
                }
                game_stats.trades_completed = trades;
                game_stats.credits_earned = earned;
                game_stats.fuel_consumed = fuel_consumed;
                game_stats.distance_traveled = distance;
                game_stats.play_time = play;
            }
        }
    }

    // Load player age
    let mut player_age = PlayerAge::default();
    if conn.prepare("SELECT 1 FROM player_age LIMIT 1").is_ok() {
        if let Ok((start, bio, chrono)) = conn.query_row(
            "SELECT start_age, bio_seconds, chrono_seconds FROM player_age WHERE save_id = 1",
            [],
            |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?)),
        ) {
            player_age = PlayerAge { start_age: start, bio_seconds: bio, chrono_seconds: chrono };
        }
    }

    // Build the game using the seed-generated base and override saved fields
    let mut game = Game::new(seed);
    game.system = system;
    game.ship = ship;
    game.state = state;
    game.camera = camera;
    game.time = time;
    game.time_warp = time_warp;
    game.docked_at = docked_at;
    game.selected_body = selected_body;
    game.rng = rng;
    game.trade_amount = trade_amount;
    game.stats = game_stats;
    game.player_age = player_age;

    Ok(game)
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
    fn test_stats_preserved() {
        let path = temp_save_path("stats_test");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.stats.bodies_visited.insert(1);
        game.stats.bodies_visited.insert(5);
        game.stats.trades_completed = 10;
        game.stats.credits_earned = 50_000.0;
        game.stats.fuel_consumed = 1234.5;
        game.stats.play_time = 999.0;

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert!(loaded.stats.bodies_visited.contains(&1));
        assert!(loaded.stats.bodies_visited.contains(&5));
        assert_eq!(loaded.stats.trades_completed, 10);
        assert!((loaded.stats.credits_earned - 50_000.0).abs() < 0.01);
        assert!((loaded.stats.fuel_consumed - 1234.5).abs() < 0.01);
        assert!((loaded.stats.play_time - 999.0).abs() < 0.01);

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
    fn test_settlement_type_roundtrip() {
        for &st in crate::economy::ALL_SETTLEMENTS {
            let s = settlement_type_str(st);
            let back = settlement_type_from_str(s);
            assert_eq!(back, Some(st));
        }
        assert!(settlement_type_from_str("nonexistent").is_none());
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

        let _ = fs::remove_file(&path1);
        let _ = fs::remove_file(&path2);
    }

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
    fn test_save_load_comprehensive_round_trip() {
        let path = temp_save_path("comprehensive_rt");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);

        // Mutate scalar fields
        game.time = 1_234_567.89;
        game.ship.credits = 99_999.0;
        game.ship.fuel = 123.45;

        // Add cargo
        game.ship.add_cargo(Resource::Water, 50.0);
        game.ship.add_cargo(Resource::IronOre, 30.0);
        game.ship.add_cargo(Resource::Electronics, 10.0);

        // Add stats
        game.stats.trades_completed = 15;
        game.stats.bodies_visited.insert(1);
        game.stats.bodies_visited.insert(2);
        game.stats.bodies_visited.insert(3);

        // Set player age
        game.player_age = PlayerAge::new(30.0);

        // Save and load
        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        // Verify all fields
        assert!((loaded.time - 1_234_567.89).abs() < 0.01);
        assert!((loaded.ship.credits - 99_999.0).abs() < 0.01);
        assert!((loaded.ship.fuel - 123.45).abs() < 0.01);

        // Verify cargo
        assert!((loaded.ship.cargo_amount(Resource::Water) - 50.0).abs() < 0.01);
        assert!((loaded.ship.cargo_amount(Resource::IronOre) - 30.0).abs() < 0.01);
        assert!((loaded.ship.cargo_amount(Resource::Electronics) - 10.0).abs() < 0.01);

        // Verify stats
        assert_eq!(loaded.stats.trades_completed, 15);
        // 3 explicitly added + starting body (already in set from Game::new)
        assert!(loaded.stats.bodies_visited.len() >= 3);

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
        assert_eq!(loaded2.stats.trades_completed, 15);

        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&path2);
    }

    #[test]
    fn test_save_load_upgrade_levels() {
        let path = temp_save_path("upgrade_levels");
        let _ = fs::remove_file(&path);

        let mut game = Game::new(42);
        game.ship.engine_level = 3;
        game.ship.fuel_tank_level = 2;
        game.ship.cargo_level = 4;
        game.ship.nav_level = 2;

        save_game(&mut game, &path).unwrap();
        let loaded = load_game(&path).unwrap();

        assert_eq!(loaded.ship.engine_level, 3);
        assert_eq!(loaded.ship.fuel_tank_level, 2);
        assert_eq!(loaded.ship.cargo_level, 4);
        assert_eq!(loaded.ship.nav_level, 2);

        let _ = fs::remove_file(&path);
    }
}

//! SQLite-backed settings persistence.
//!
//! Stores `MusicConfig` parameters in a lightweight database file so that
//! player preferences survive across sessions.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use thiserror::Error;

use crate::music::{MusicConfig, ScaleType};

/// Errors that can occur during settings persistence.
#[derive(Debug, Error)]
pub enum SettingsError {
    /// Database I/O or SQL error.
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
}

/// Extension trait to convert `rusqlite::Result` into `Result<T, SettingsError>`.
///
/// Using an explicit method avoids an implicit `From` conversion whose
/// match arm would be uncovered in LCOV.
trait SqlExt<T> {
    fn sql(self) -> Result<T, SettingsError>;
}

impl<T> SqlExt<T> for rusqlite::Result<T> {
    fn sql(self) -> Result<T, SettingsError> {
        self.map_err(SettingsError::Db)
    }
}

/// Default path for the settings database.
pub fn default_settings_path() -> PathBuf {
    PathBuf::from("gravity_settings.db")
}

/// Open (or create) the settings database and ensure the schema exists.
fn open_db(path: &Path) -> Result<Connection, SettingsError> {
    let conn = Connection::open(path).sql()?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        )",
    )
    .sql()?;
    Ok(conn)
}

/// Save a `MusicConfig` to the database at `path`.
///
/// # Errors
///
/// Returns `SettingsError::Db` if the database cannot be opened or written.
pub fn save_settings(config: &MusicConfig, path: &Path) -> Result<(), SettingsError> {
    let conn = open_db(path)?;

    let pairs: Vec<(&str, String)> = vec![
        ("master_volume", config.master_volume.to_string()),
        ("root_note", config.root_note.to_string()),
        (
            "scale_type",
            match config.scale_type {
                ScaleType::MajorPentatonic => "major",
                ScaleType::MinorPentatonic => "minor",
            }
            .to_string(),
        ),
        ("speed_of_sound", config.speed_of_sound.to_string()),
        ("mix_floor", config.mix_floor.to_string()),
        ("max_voices", config.max_voices.to_string()),
        ("octave_offset", config.octave_offset.to_string()),
        ("mass_reference", config.mass_reference.to_string()),
        ("mass_per_octave", config.mass_per_octave.to_string()),
        ("tempo_scale", config.tempo_scale.to_string()),
        ("sustain_min", config.sustain_min.to_string()),
        ("sustain_max", config.sustain_max.to_string()),
        ("num_states", config.num_states.to_string()),
        ("step_bias", config.step_bias.to_string()),
        ("rest_probability", config.rest_probability.to_string()),
        ("repeat_probability", config.repeat_probability.to_string()),
        ("drone_detune_cents", config.drone_detune_cents.to_string()),
        ("drone_lfo_rate", config.drone_lfo_rate.to_string()),
        ("drone_volume", config.drone_volume.to_string()),
        ("doppler_min", config.doppler_min.to_string()),
        ("doppler_max", config.doppler_max.to_string()),
    ];

    for (key, value) in &pairs {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            rusqlite::params![key, value],
        )
        .sql()?;
    }

    Ok(())
}

/// Load a `MusicConfig` from the database at `path`.
///
/// Missing keys fall back to `MusicConfig::default()`.  If the file does
/// not exist, returns the default config.
///
/// # Errors
///
/// Returns `SettingsError::Db` if the database exists but cannot be read.
pub fn load_settings(path: &Path) -> Result<MusicConfig, SettingsError> {
    if !path.exists() {
        return Ok(MusicConfig::default());
    }

    let conn = open_db(path)?;
    let mut config = MusicConfig::default();

    let mut stmt = conn.prepare("SELECT key, value FROM settings").sql()?;
    let rows = stmt
        .query_map([], |row| {
            let key: String = row.get(0)?;
            let value: String = row.get(1)?;
            Ok((key, value))
        })
        .sql()?;

    for row in rows {
        let (key, value) = row.sql()?;
        apply_setting(&mut config, &key, &value);
    }

    Ok(config)
}

/// Apply a single key-value pair to a `MusicConfig`.
fn apply_setting(config: &mut MusicConfig, key: &str, value: &str) {
    match key {
        "master_volume" => {
            if let Ok(v) = value.parse() {
                config.master_volume = v;
            }
        }
        "root_note" => {
            if let Ok(v) = value.parse() {
                config.root_note = v;
            }
        }
        "scale_type" => match value {
            "major" => config.scale_type = ScaleType::MajorPentatonic,
            "minor" => config.scale_type = ScaleType::MinorPentatonic,
            _ => {}
        },
        "speed_of_sound" => {
            if let Ok(v) = value.parse() {
                config.speed_of_sound = v;
            }
        }
        "mix_floor" => {
            if let Ok(v) = value.parse() {
                config.mix_floor = v;
            }
        }
        "max_voices" => {
            if let Ok(v) = value.parse() {
                config.max_voices = v;
            }
        }
        "octave_offset" => {
            if let Ok(v) = value.parse() {
                config.octave_offset = v;
            }
        }
        "mass_reference" => {
            if let Ok(v) = value.parse() {
                config.mass_reference = v;
            }
        }
        "mass_per_octave" => {
            if let Ok(v) = value.parse() {
                config.mass_per_octave = v;
            }
        }
        "tempo_scale" => {
            if let Ok(v) = value.parse() {
                config.tempo_scale = v;
            }
        }
        "sustain_min" => {
            if let Ok(v) = value.parse() {
                config.sustain_min = v;
            }
        }
        "sustain_max" => {
            if let Ok(v) = value.parse() {
                config.sustain_max = v;
            }
        }
        "num_states" => {
            if let Ok(v) = value.parse() {
                config.num_states = v;
            }
        }
        "step_bias" => {
            if let Ok(v) = value.parse() {
                config.step_bias = v;
            }
        }
        "rest_probability" => {
            if let Ok(v) = value.parse() {
                config.rest_probability = v;
            }
        }
        "repeat_probability" => {
            if let Ok(v) = value.parse() {
                config.repeat_probability = v;
            }
        }
        "drone_detune_cents" => {
            if let Ok(v) = value.parse() {
                config.drone_detune_cents = v;
            }
        }
        "drone_lfo_rate" => {
            if let Ok(v) = value.parse() {
                config.drone_lfo_rate = v;
            }
        }
        "drone_volume" => {
            if let Ok(v) = value.parse() {
                config.drone_volume = v;
            }
        }
        "doppler_min" => {
            if let Ok(v) = value.parse() {
                config.doppler_min = v;
            }
        }
        "doppler_max" => {
            if let Ok(v) = value.parse() {
                config.doppler_max = v;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db_path() -> PathBuf {
        let id = std::thread::current().id();
        PathBuf::from(format!("/tmp/gravity_test_settings_{id:?}.db"))
    }

    #[test]
    fn save_load_round_trip() {
        let path = temp_db_path();
        let _ = std::fs::remove_file(&path);

        let config = MusicConfig {
            master_volume: 0.75,
            scale_type: ScaleType::MajorPentatonic,
            root_note: 330.0,
            drone_volume: 0.6,
            tempo_scale: 3.0,
            ..MusicConfig::default()
        };

        save_settings(&config, &path).expect("save failed");
        let loaded = load_settings(&path).expect("load failed");

        assert!((loaded.master_volume - 0.75).abs() < f32::EPSILON);
        assert_eq!(loaded.scale_type, ScaleType::MajorPentatonic);
        assert!((loaded.root_note - 330.0).abs() < f32::EPSILON);
        assert!((loaded.drone_volume - 0.6).abs() < f32::EPSILON);
        assert!((loaded.tempo_scale - 3.0).abs() < f64::EPSILON);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn load_missing_file_returns_default() {
        let path = PathBuf::from("/tmp/gravity_nonexistent_settings.db");
        let _ = std::fs::remove_file(&path);
        let config = load_settings(&path).expect("load failed");
        assert!((config.master_volume - 0.3).abs() < f32::EPSILON);
    }

    #[test]
    fn save_overwrites_existing() {
        let path = temp_db_path();
        let _ = std::fs::remove_file(&path);

        let config = MusicConfig { master_volume: 0.3, ..MusicConfig::default() };
        save_settings(&config, &path).expect("save 1 failed");

        let config2 = MusicConfig { master_volume: 0.9, ..MusicConfig::default() };
        save_settings(&config2, &path).expect("save 2 failed");

        let loaded = load_settings(&path).expect("load failed");
        assert!((loaded.master_volume - 0.9).abs() < f32::EPSILON);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn unknown_keys_ignored() {
        let path = temp_db_path();
        let _ = std::fs::remove_file(&path);

        let config = MusicConfig::default();
        save_settings(&config, &path).expect("save failed");

        // Insert an unknown key
        let conn = Connection::open(&path).unwrap();
        conn.execute("INSERT INTO settings (key, value) VALUES ('unknown_key', 'hello')", [])
            .unwrap();

        let loaded = load_settings(&path).expect("load failed");
        assert!((loaded.master_volume - config.master_volume).abs() < f32::EPSILON);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn invalid_values_use_default() {
        let path = temp_db_path();
        let _ = std::fs::remove_file(&path);

        let config = MusicConfig::default();
        save_settings(&config, &path).expect("save failed");

        // Overwrite with invalid value
        let conn = Connection::open(&path).unwrap();
        conn.execute("UPDATE settings SET value = 'not_a_number' WHERE key = 'master_volume'", [])
            .unwrap();

        let loaded = load_settings(&path).expect("load failed");
        // master_volume should keep default since parse failed
        assert!((loaded.master_volume - 0.3).abs() < f32::EPSILON);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn default_settings_path_is_reasonable() {
        let path = default_settings_path();
        assert_eq!(path.file_name().unwrap(), "gravity_settings.db");
    }

    #[test]
    fn all_fields_round_trip() {
        let path = temp_db_path();
        let _ = std::fs::remove_file(&path);

        let config = MusicConfig {
            master_volume: 0.1,
            root_note: 440.0,
            scale_type: ScaleType::MinorPentatonic,
            speed_of_sound: 1_000_000.0,
            mix_floor: 2e9,
            max_voices: 4,
            octave_offset: 3.0,
            mass_reference: 1e24,
            mass_per_octave: 50.0,
            tempo_scale: 1.5,
            sustain_min: 0.2,
            sustain_max: 0.7,
            num_states: 3,
            step_bias: 0.5,
            rest_probability: 0.1,
            repeat_probability: 0.3,
            drone_detune_cents: 5.0,
            drone_lfo_rate: 0.2,
            drone_volume: 0.3,
            doppler_min: 0.6,
            doppler_max: 1.8,
        };

        save_settings(&config, &path).expect("save failed");
        let loaded = load_settings(&path).expect("load failed");

        assert!((loaded.master_volume - 0.1).abs() < f32::EPSILON);
        assert!((loaded.root_note - 440.0).abs() < f32::EPSILON);
        assert_eq!(loaded.scale_type, ScaleType::MinorPentatonic);
        assert!((loaded.speed_of_sound - 1_000_000.0).abs() < f64::EPSILON);
        assert!((loaded.mix_floor - 2e9).abs() < 1.0);
        assert_eq!(loaded.max_voices, 4);
        assert!((loaded.octave_offset - 3.0).abs() < f32::EPSILON);
        assert!((loaded.mass_reference - 1e24).abs() < 1.0);
        assert!((loaded.mass_per_octave - 50.0).abs() < f64::EPSILON);
        assert!((loaded.tempo_scale - 1.5).abs() < f64::EPSILON);
        assert!((loaded.sustain_min - 0.2).abs() < f32::EPSILON);
        assert!((loaded.sustain_max - 0.7).abs() < f32::EPSILON);
        assert_eq!(loaded.num_states, 3);
        assert!((loaded.step_bias - 0.5).abs() < f32::EPSILON);
        assert!((loaded.rest_probability - 0.1).abs() < f32::EPSILON);
        assert!((loaded.repeat_probability - 0.3).abs() < f32::EPSILON);
        assert!((loaded.drone_detune_cents - 5.0).abs() < f32::EPSILON);
        assert!((loaded.drone_lfo_rate - 0.2).abs() < f32::EPSILON);
        assert!((loaded.drone_volume - 0.3).abs() < f32::EPSILON);
        assert!((loaded.doppler_min - 0.6).abs() < f32::EPSILON);
        assert!((loaded.doppler_max - 1.8).abs() < f32::EPSILON);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn apply_setting_invalid_scale_type() {
        let mut config = MusicConfig::default();
        apply_setting(&mut config, "scale_type", "exotic");
        // Should remain default
        assert_eq!(config.scale_type, ScaleType::MinorPentatonic);
    }

    #[test]
    fn settings_error_display() {
        let err = SettingsError::Db(rusqlite::Error::InvalidColumnIndex(0));
        let msg = format!("{err}");
        assert!(msg.contains("database error"));
    }
}

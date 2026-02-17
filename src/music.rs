//! Procedural "Music of the Spheres" soundtrack engine.
//!
//! Each celestial body generates a musical voice with three layers:
//! - Potential (1/r) — ambient drone
//! - Force (1/r²) — Markov-chain melody
//! - Tidal (1/r³) — fast percussive detail
//!
//! Voices are mixed based on distance from the player's ship.

use std::sync::{Arc, Mutex};

use glam::DVec2;

/// Pentatonic scale type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScaleType {
    MajorPentatonic,
    MinorPentatonic,
}

/// All tunable music parameters.
#[derive(Clone, Debug)]
pub struct MusicConfig {
    /// Master volume (0.0 = silent, 1.0 = full).
    pub master_volume: f32,
    /// Root frequency in Hz.
    pub root_note: f32,
    /// Pentatonic scale type.
    pub scale_type: ScaleType,
    /// Artificial speed of sound for Doppler effect (m/s in game units).
    pub speed_of_sound: f64,
    /// Minimum distance for mix weight calculation (prevents singularity).
    pub mix_floor: f64,
    /// Maximum number of simultaneously audible bodies.
    pub max_voices: usize,
    /// Octave offset for mass-to-pitch mapping.
    pub octave_offset: f32,
    /// Reference mass for octave calculation (kg).
    pub mass_reference: f64,
    /// Mass ratio per octave step.
    pub mass_per_octave: f64,
    /// Tempo scaling factor.
    pub tempo_scale: f64,
    /// Sustain range: minimum fraction of beat period.
    pub sustain_min: f32,
    /// Sustain range: maximum fraction of beat period.
    pub sustain_max: f32,
    /// Markov chain: number of pitch states per body.
    pub num_states: u32,
    /// Markov chain: bias toward step-wise motion (0-1).
    pub step_bias: f32,
    /// Markov chain: probability of a rest beat.
    pub rest_probability: f32,
    /// Markov chain: probability of repeating the same note.
    pub repeat_probability: f32,
    /// Drone: detuning in cents for shimmer effect.
    pub drone_detune_cents: f32,
    /// Drone: amplitude LFO rate in Hz.
    pub drone_lfo_rate: f32,
    /// Drone: volume relative to melody layer.
    pub drone_volume: f32,
    /// Doppler pitch shift clamp minimum.
    pub doppler_min: f32,
    /// Doppler pitch shift clamp maximum.
    pub doppler_max: f32,
}

impl Default for MusicConfig {
    fn default() -> Self {
        Self {
            master_volume: 0.0,
            root_note: 55.0,
            scale_type: ScaleType::MinorPentatonic,
            speed_of_sound: 500_000.0,
            mix_floor: 1e9,
            max_voices: 8,
            octave_offset: 3.0,
            mass_reference: 5.972e24,
            mass_per_octave: 100.0,
            tempo_scale: 0.5,
            sustain_min: 0.1,
            sustain_max: 0.4,
            num_states: 4,
            step_bias: 0.7,
            rest_probability: 0.3,
            repeat_probability: 0.3,
            drone_detune_cents: 5.0,
            drone_lfo_rate: 0.05,
            drone_volume: 0.3,
            doppler_min: 0.5,
            doppler_max: 2.0,
        }
    }
}

/// Pentatonic scale intervals (semitones from root).
const fn scale_intervals(scale_type: ScaleType) -> &'static [u32] {
    match scale_type {
        ScaleType::MajorPentatonic => &[0, 2, 4, 7, 9],
        ScaleType::MinorPentatonic => &[0, 3, 5, 7, 10],
    }
}

/// Convert a pentatonic scale degree + octave to frequency.
fn degree_to_freq(root: f32, scale_type: ScaleType, degree: u32, octave: i32) -> f32 {
    let intervals = scale_intervals(scale_type);
    let deg_in_scale = degree as usize % intervals.len();
    let extra_octaves = degree as usize / intervals.len();
    let semitones = (extra_octaves as f32).mul_add(12.0, intervals[deg_in_scale] as f32);
    let total_semitones = (octave as f32).mul_add(12.0, semitones);
    root * (total_semitones / 12.0).exp2()
}

/// Simple seeded RNG for deterministic per-body voice generation.
const fn body_rng(body_index: usize, seed: u64) -> u64 {
    let mut h = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(body_index as u64);
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h
}

/// Advance a simple RNG state and return a float in [0, 1).
fn rng_next(state: &mut u64) -> f32 {
    *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    ((*state >> 33) as f32) / (1u64 << 31) as f32
}

/// Markov chain for melody generation.
#[derive(Clone, Debug)]
struct MarkovChain {
    /// Pitch degrees in the pentatonic scale.
    pitches: Vec<u32>,
    /// Transition matrix (row-major, `n x n` where n = `pitches.len()`).
    transitions: Vec<f32>,
    /// Current state index.
    current: usize,
    /// RNG state.
    rng: u64,
}

impl MarkovChain {
    fn new(config: &MusicConfig, body_index: usize, seed: u64) -> Self {
        let mut rng = body_rng(body_index, seed);
        let n = config.num_states.max(2) as usize;
        let scale_len = scale_intervals(config.scale_type).len();

        let start = (rng_next(&mut rng) * scale_len as f32) as usize % scale_len;
        let pitches: Vec<u32> = (0..n).map(|i| ((start + i) % scale_len) as u32).collect();

        let mut transitions = vec![1.0_f32; n * n];
        let step_weight = config.step_bias / (1.0 - config.step_bias).max(0.01);
        for i in 0..n {
            if i > 0 {
                transitions[i * n + i - 1] *= step_weight;
            }
            if i + 1 < n {
                transitions[i * n + i + 1] *= step_weight;
            }
            transitions[i * n + i] += config.repeat_probability;
        }

        for i in 0..n {
            let row_sum: f32 = transitions[i * n..(i + 1) * n].iter().sum();
            if row_sum > 0.0 {
                for j in 0..n {
                    transitions[i * n + j] /= row_sum;
                }
            }
        }

        let current = (rng_next(&mut rng) * n as f32) as usize % n;
        Self { pitches, transitions, current, rng }
    }

    /// Advance the chain and return the next pitch degree (or `None` for a rest).
    fn next_pitch(&mut self, rest_prob: f32) -> Option<u32> {
        if rng_next(&mut self.rng) < rest_prob {
            return None;
        }

        let n = self.pitches.len();
        let row_start = self.current * n;
        let r2 = rng_next(&mut self.rng);
        let mut cumulative = 0.0;
        for j in 0..n {
            cumulative += self.transitions[row_start + j];
            if r2 < cumulative {
                self.current = j;
                return Some(self.pitches[j]);
            }
        }
        Some(self.pitches[self.current])
    }
}

/// Per-body voice state.
#[derive(Clone, Debug)]
struct Voice {
    body_index: usize,
    mass: f64,
    octave: i32,
    beat_period: f64,
    melody_chain: MarkovChain,
    melody_freq: f32,
    melody_phase: f32,
    drone_freq: f32,
    drone_phase: f32,
    drone_phase_detune: f32,
    tidal_phase: f32,
    tidal_freq: f32,
    beat_time: f64,
    sustain_frac: f32,
    mix_weights: [f32; 3],
    doppler: f32,
    smooth_volume: f32,
}

impl Voice {
    fn new(
        config: &MusicConfig,
        body_index: usize,
        mass: f64,
        orbital_period: f64,
        seed: u64,
    ) -> Self {
        let octave = config.octave_offset as i32
            - (mass / config.mass_reference).log(config.mass_per_octave).floor() as i32;

        let beat_period = if orbital_period > 0.0 {
            config.tempo_scale * orbital_period / (2.0 * std::f64::consts::PI)
        } else {
            config.tempo_scale * 10.0
        };

        let mut rng_state = body_rng(body_index, seed);
        let sustain_frac = rng_next(&mut rng_state)
            .mul_add(config.sustain_max - config.sustain_min, config.sustain_min);

        let drone_freq = degree_to_freq(config.root_note, config.scale_type, 0, octave);
        let melody_chain = MarkovChain::new(config, body_index, seed);

        Self {
            body_index,
            mass,
            octave,
            beat_period,
            melody_chain,
            melody_freq: 0.0,
            melody_phase: 0.0,
            drone_freq,
            drone_phase: 0.0,
            drone_phase_detune: 0.0,
            tidal_phase: 0.0,
            tidal_freq: 0.0,
            beat_time: 0.0,
            sustain_frac,
            mix_weights: [0.0; 3],
            doppler: 1.0,
            smooth_volume: 0.0,
        }
    }
}

/// Shared state between the game loop and the audio thread.
pub struct MusicState {
    voices: Vec<Voice>,
    /// Current configuration.
    pub config: MusicConfig,
    sample_rate: f32,
    lfo_phase: f32,
    /// Whether music is enabled.
    pub enabled: bool,
    seed: u64,
}

impl MusicState {
    pub const fn new(config: MusicConfig, seed: u64) -> Self {
        Self {
            voices: Vec::new(),
            config,
            sample_rate: 44100.0,
            lfo_phase: 0.0,
            enabled: true,
            seed,
        }
    }

    /// Initialize voices from solar system body data.
    /// Each entry is `(mass_kg, orbital_period_seconds)`.
    /// Bodies below 1e20 kg (roughly asteroid-mass) are skipped — they would
    /// produce ultrasonic frequencies that just alias unpleasantly.
    pub fn init_voices(&mut self, bodies: &[(f64, f64)]) {
        const MIN_MASS: f64 = 1e20;
        self.voices.clear();
        for (i, &(mass, period)) in bodies.iter().enumerate() {
            if mass >= MIN_MASS {
                self.voices.push(Voice::new(&self.config, i, mass, period, self.seed));
            }
        }
    }

    /// Update voice mix weights and Doppler based on player position/velocity.
    pub fn update_spatial(
        &mut self,
        player_pos: DVec2,
        player_vel: DVec2,
        body_positions: &[(DVec2, DVec2)],
    ) {
        let floor = self.config.mix_floor;
        let sos = self.config.speed_of_sound;

        for voice in &mut self.voices {
            let &(body_pos, body_vel) = &body_positions[voice.body_index];
            let delta = body_pos - player_pos;
            let r = delta.length().max(floor);
            let mass_f = voice.mass as f32;

            let r_f = r as f32;
            voice.mix_weights[0] = mass_f / r_f;
            voice.mix_weights[1] = mass_f / (r_f * r_f);
            voice.mix_weights[2] = mass_f / (r_f * r_f * r_f);

            let norm = 1e-20_f32;
            for w in &mut voice.mix_weights {
                *w = (*w / (norm + *w)).min(1.0);
            }

            if sos > 0.0 && r > floor {
                let dir = delta / r;
                let rel_vel = body_vel - player_vel;
                let v_radial = rel_vel.dot(dir);
                let ratio = sos / (sos + v_radial);
                voice.doppler =
                    (ratio as f32).clamp(self.config.doppler_min, self.config.doppler_max);
            } else {
                voice.doppler = 1.0;
            }
        }
    }

    /// Advance voice states by `game_dt` seconds and generate audio samples.
    pub fn generate_samples(&mut self, output: &mut [f32], game_dt: f64) {
        if !self.enabled
            || self.voices.is_empty()
            || output.is_empty()
            || self.config.master_volume <= 0.0
        {
            for s in output.iter_mut() {
                *s = 0.0;
            }
            return;
        }

        let dt_per_sample = 1.0 / self.sample_rate;
        let two_pi = std::f32::consts::TAU;
        let master = self.config.master_volume;
        let drone_vol = self.config.drone_volume;
        let lfo_rate = self.config.drone_lfo_rate;
        let detune_factor = (self.config.drone_detune_cents / 1200.0).exp2();

        // Advance melodies by game_dt
        let rest_prob = self.config.rest_probability;
        let root = self.config.root_note;
        let scale = self.config.scale_type;
        for voice in &mut self.voices {
            voice.beat_time += game_dt;
            let mut beats = 0_u32;
            while voice.beat_time >= voice.beat_period && beats < 100 {
                voice.beat_time -= voice.beat_period;
                beats += 1;
                if let Some(deg) = voice.melody_chain.next_pitch(rest_prob) {
                    voice.melody_freq = degree_to_freq(root, scale, deg, voice.octave);
                } else {
                    voice.melody_freq = 0.0;
                }
                if let Some(deg) = voice.melody_chain.next_pitch(rest_prob * 0.5) {
                    voice.tidal_freq = degree_to_freq(root, scale, deg, voice.octave + 1);
                } else {
                    voice.tidal_freq = 0.0;
                }
            }
            let target = voice.mix_weights[0] + voice.mix_weights[1] + voice.mix_weights[2];
            let alpha = (game_dt as f32 * 2.0).min(1.0);
            voice.smooth_volume += (target - voice.smooth_volume) * alpha;
        }

        // Generate samples
        for sample_out in output.iter_mut() {
            let mut sample = 0.0_f32;

            let lfo = 0.5f32.mul_add((two_pi * lfo_rate * self.lfo_phase).sin(), 0.5);
            self.lfo_phase += dt_per_sample;
            if self.lfo_phase > 1000.0 {
                self.lfo_phase -= 1000.0;
            }

            for voice in &mut self.voices {
                if voice.smooth_volume < 1e-6 {
                    continue;
                }

                let doppler = voice.doppler;
                let vol = voice.smooth_volume * master;

                // Drone layer
                let drone_f = voice.drone_freq * doppler;
                let drone_sample = (two_pi * drone_f * voice.drone_phase).sin();
                let drone_detuned =
                    (two_pi * drone_f * detune_factor * voice.drone_phase_detune).sin();
                let drone = (drone_sample + drone_detuned) * 0.5 * drone_vol * lfo;
                voice.drone_phase += dt_per_sample;
                voice.drone_phase_detune += dt_per_sample;
                if voice.drone_phase > 1000.0 {
                    voice.drone_phase -= 1000.0;
                }
                if voice.drone_phase_detune > 1000.0 {
                    voice.drone_phase_detune -= 1000.0;
                }

                // Melody layer
                let melody = if voice.melody_freq > 0.0 {
                    let sustain = voice.sustain_frac * voice.beat_period as f32;
                    let env = if (voice.beat_time as f32) < sustain { 1.0 } else { 0.0 };
                    let f = voice.melody_freq * doppler;
                    let s = (two_pi * f * voice.melody_phase).sin() * env;
                    voice.melody_phase += dt_per_sample;
                    if voice.melody_phase > 1000.0 {
                        voice.melody_phase -= 1000.0;
                    }
                    s
                } else {
                    0.0
                };

                // Tidal layer
                let tidal = if voice.tidal_freq > 0.0 {
                    let sustain = voice.sustain_frac * 0.3 * voice.beat_period as f32;
                    let env = if (voice.beat_time as f32) < sustain { 1.0 } else { 0.0 };
                    let f = voice.tidal_freq * doppler;
                    let s = (two_pi * f * voice.tidal_phase).sin() * env;
                    voice.tidal_phase += dt_per_sample;
                    if voice.tidal_phase > 1000.0 {
                        voice.tidal_phase -= 1000.0;
                    }
                    s
                } else {
                    0.0
                };

                let w = &voice.mix_weights;
                sample += (drone * w[0] + melody * w[1] + tidal * w[2]) * vol;
            }

            *sample_out = sample.tanh();
        }
    }
}

/// Fill an interleaved multi-channel buffer from the shared `MusicState`.
///
/// Locks the state, generates mono samples, then fans them out to
/// `channels` interleaved outputs.  Falls back to silence if the lock
/// is contended.
fn fill_audio_buffer(state: &Mutex<MusicState>, data: &mut [f32], channels: usize) {
    if let Ok(mut s) = state.try_lock() {
        let mono_len = data.len() / channels.max(1);
        let mut mono = vec![0.0_f32; mono_len];
        s.generate_samples(&mut mono, 1.0 / 60.0);
        for (i, frame) in data.chunks_mut(channels).enumerate() {
            let sample = mono.get(i).copied().unwrap_or(0.0);
            for ch in frame.iter_mut() {
                *ch = sample;
            }
        }
    } else {
        for s in data.iter_mut() {
            *s = 0.0;
        }
    }
}

/// Handle to the music engine (holds the audio stream and shared state).
pub struct MusicEngine {
    /// Shared state between game loop and audio thread.
    pub state: Arc<Mutex<MusicState>>,
    /// Keep-alive flag for the audio stream thread.
    #[cfg(feature = "gui")]
    _keep_alive: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Audio thread handle — joined on drop to ensure profdata is flushed.
    #[cfg(feature = "gui")]
    _thread: Option<std::thread::JoinHandle<()>>,
}

impl MusicEngine {
    /// Create a new music engine and start the audio output stream.
    /// Falls back to headless mode if no audio device is available.
    #[cfg(feature = "gui")]
    pub fn start(config: MusicConfig, seed: u64) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};

        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        let state = Arc::new(Mutex::new(MusicState::new(config, seed)));
        let keep_alive = Arc::new(AtomicBool::new(true));

        let state_for_thread = Arc::clone(&state);
        let alive_for_thread = Arc::clone(&keep_alive);

        let opened = Arc::new(AtomicBool::new(false));
        let opened_clone = Arc::clone(&opened);

        let handle = std::thread::spawn(move || {
            let Some(device) = cpal::default_host().default_output_device() else {
                return;
            };
            let Ok(supported) = device.default_output_config() else {
                return;
            };
            let sample_rate = supported.sample_rate().0;
            if let Ok(mut s) = state_for_thread.lock() {
                s.sample_rate = sample_rate as f32;
            }

            let channels = supported.channels() as usize;
            let state_cb = Arc::clone(&state_for_thread);

            let Ok(stream) = device.build_output_stream(
                &supported.into(),
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    fill_audio_buffer(&state_cb, data, channels);
                },
                |err| {
                    log::warn!("Audio stream error: {err}");
                },
                None,
            ) else {
                return;
            };

            if stream.play().is_err() {
                return;
            }
            opened_clone.store(true, Ordering::Relaxed);

            while alive_for_thread.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            drop(stream);
        });

        std::thread::sleep(std::time::Duration::from_millis(50));
        if !opened.load(std::sync::atomic::Ordering::Relaxed) {
            log::info!("No audio device available — music disabled");
        }

        Self { state, _keep_alive: Some(keep_alive), _thread: Some(handle) }
    }

    /// Start audio if gui feature is available, otherwise headless.
    pub fn start_or_headless(config: MusicConfig, seed: u64) -> Self {
        #[cfg(feature = "gui")]
        {
            Self::start(config, seed)
        }
        #[cfg(not(feature = "gui"))]
        {
            Self::headless(config, seed)
        }
    }

    /// Create a music engine without audio output (for testing).
    pub fn headless(config: MusicConfig, seed: u64) -> Self {
        let state = Arc::new(Mutex::new(MusicState::new(config, seed)));
        Self {
            state,
            #[cfg(feature = "gui")]
            _keep_alive: None,
            #[cfg(feature = "gui")]
            _thread: None,
        }
    }
}

impl Drop for MusicEngine {
    #[allow(clippy::used_underscore_binding)]
    fn drop(&mut self) {
        #[cfg(feature = "gui")]
        {
            if let Some(ref flag) = self._keep_alive {
                flag.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            if let Some(handle) = self._thread.take() {
                handle.join().ok();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid() {
        let config = MusicConfig::default();
        assert!(config.master_volume >= 0.0);
        assert!(config.root_note > 0.0);
        assert!(config.max_voices > 0);
    }

    #[test]
    fn scale_intervals_correct_length() {
        assert_eq!(scale_intervals(ScaleType::MajorPentatonic).len(), 5);
        assert_eq!(scale_intervals(ScaleType::MinorPentatonic).len(), 5);
    }

    #[test]
    fn degree_to_freq_root_is_root_note() {
        let freq = degree_to_freq(220.0, ScaleType::MinorPentatonic, 0, 0);
        assert!((freq - 220.0).abs() < 0.01);
    }

    #[test]
    fn degree_to_freq_octave_doubles() {
        let f0 = degree_to_freq(220.0, ScaleType::MinorPentatonic, 0, 0);
        let f1 = degree_to_freq(220.0, ScaleType::MinorPentatonic, 0, 1);
        assert!((f1 / f0 - 2.0).abs() < 0.01);
    }

    #[test]
    fn markov_chain_produces_pitches() {
        let config = MusicConfig::default();
        let mut chain = MarkovChain::new(&config, 0, 42);
        let mut got_pitch = false;
        for _ in 0..20 {
            if chain.next_pitch(0.0).is_some() {
                got_pitch = true;
            }
        }
        assert!(got_pitch);
    }

    #[test]
    fn markov_chain_rests() {
        let config = MusicConfig::default();
        let mut chain = MarkovChain::new(&config, 0, 42);
        let mut got_rest = false;
        for _ in 0..100 {
            if chain.next_pitch(0.9).is_none() {
                got_rest = true;
            }
        }
        assert!(got_rest);
    }

    #[test]
    fn voice_new_sets_drone_freq() {
        let config = MusicConfig::default();
        let voice = Voice::new(&config, 0, 5.972e24, 365.25 * 86400.0, 42);
        assert!(voice.drone_freq > 0.0);
        assert!(voice.beat_period > 0.0);
    }

    #[test]
    fn music_state_init_and_generate() {
        let config = MusicConfig { master_volume: 0.3, ..MusicConfig::default() };
        let mut state = MusicState::new(config, 42);
        state.init_voices(&[(5.972e24, 365.25 * 86400.0), (6.39e23, 687.0 * 86400.0)]);
        assert_eq!(state.voices.len(), 2);

        let mut buffer = vec![0.0_f32; 1024];
        state.generate_samples(&mut buffer, 1.0 / 60.0);
    }

    #[test]
    fn generate_samples_silent_when_disabled() {
        let config = MusicConfig::default();
        let mut state = MusicState::new(config, 42);
        state.enabled = false;
        state.init_voices(&[(5.972e24, 365.25 * 86400.0)]);
        let mut buffer = vec![1.0_f32; 256];
        state.generate_samples(&mut buffer, 1.0 / 60.0);
        assert!(buffer.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn generate_samples_empty_voices() {
        let config = MusicConfig::default();
        let mut state = MusicState::new(config, 42);
        let mut buffer = vec![1.0_f32; 256];
        state.generate_samples(&mut buffer, 1.0 / 60.0);
        assert!(buffer.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn update_spatial_sets_weights() {
        let config = MusicConfig::default();
        let mut state = MusicState::new(config, 42);
        state.init_voices(&[(5.972e24, 365.25 * 86400.0)]);

        state.update_spatial(DVec2::new(1e11, 0.0), DVec2::ZERO, &[(DVec2::ZERO, DVec2::ZERO)]);
        assert!(state.voices[0].mix_weights[0] > 0.0);
    }

    #[test]
    fn doppler_away_lowers_pitch() {
        let config = MusicConfig::default();
        let mut state = MusicState::new(config, 42);
        state.init_voices(&[(5.972e24, 365.25 * 86400.0)]);

        state.update_spatial(
            DVec2::ZERO,
            DVec2::ZERO,
            &[(DVec2::new(1e11, 0.0), DVec2::new(100_000.0, 0.0))],
        );
        assert!(state.voices[0].doppler < 1.0);
    }

    #[test]
    fn body_rng_deterministic() {
        let a = body_rng(0, 42);
        let b = body_rng(0, 42);
        assert_eq!(a, b);
        assert_ne!(a, body_rng(1, 42));
    }

    #[test]
    fn rng_next_in_range() {
        let mut state = 12345_u64;
        for _ in 0..100 {
            let v = rng_next(&mut state);
            assert!((0.0..1.0).contains(&v));
        }
    }

    #[test]
    fn headless_engine_works() {
        let engine = MusicEngine::headless(MusicConfig::default(), 42);
        let mut state = engine.state.lock().unwrap();
        state.init_voices(&[(5.972e24, 365.25 * 86400.0)]);
        let mut buf = vec![0.0_f32; 512];
        state.generate_samples(&mut buf, 1.0 / 60.0);
    }

    #[test]
    fn voice_zero_period_handled() {
        let config = MusicConfig::default();
        let voice = Voice::new(&config, 0, 1e30, 0.0, 42);
        assert!(voice.beat_period > 0.0);
    }

    #[test]
    fn generate_many_beats() {
        let config = MusicConfig { master_volume: 0.3, ..MusicConfig::default() };
        let mut state = MusicState::new(config, 42);
        state.init_voices(&[(5.972e24, 1.0)]);

        state.update_spatial(DVec2::ZERO, DVec2::ZERO, &[(DVec2::new(1e10, 0.0), DVec2::ZERO)]);

        let mut buf = vec![0.0_f32; 44100];
        state.generate_samples(&mut buf, 5.0);
        assert!(buf.iter().any(|&s| s != 0.0));
    }

    #[test]
    fn generate_empty_output() {
        let config = MusicConfig::default();
        let mut state = MusicState::new(config, 42);
        state.init_voices(&[(5.972e24, 365.25 * 86400.0)]);
        let mut buf = [];
        state.generate_samples(&mut buf, 1.0 / 60.0);
    }

    #[test]
    fn phase_wrapping_at_low_sample_rate() {
        let config = MusicConfig { master_volume: 0.3, ..MusicConfig::default() };
        let mut state = MusicState::new(config, 42);
        // dt_per_sample = 1/0.5 = 2.0; after 501 samples phase > 1000.0
        state.sample_rate = 0.5;
        // Short orbital period → small beat_period → beats fire → melody_freq/tidal_freq set
        state.init_voices(&[(5.972e24, 1.0)]);
        state.update_spatial(DVec2::ZERO, DVec2::ZERO, &[(DVec2::new(1e10, 0.0), DVec2::ZERO)]);
        let mut buf = vec![0.0_f32; 600];
        state.generate_samples(&mut buf, 10.0);
        // Ensure melody branch is exercised (rest_probability may silence it via RNG)
        state.voices[0].melody_freq = 440.0;
        state.generate_samples(&mut buf, 10.0);
        // All phases wrapped: lfo, drone, drone_detune, melody, tidal
    }

    #[test]
    fn melody_tidal_zero_freq_else_branches() {
        let config = MusicConfig { master_volume: 0.3, ..MusicConfig::default() };
        let mut state = MusicState::new(config, 42);
        state.init_voices(&[(5.972e24, 365.25 * 86400.0)]);
        // Force voice to be audible but with zero melody/tidal freq
        state.voices[0].smooth_volume = 1.0;
        state.voices[0].mix_weights = [0.5, 0.5, 0.5];
        state.voices[0].melody_freq = 0.0;
        state.voices[0].tidal_freq = 0.0;
        state.voices[0].beat_period = 1e10; // very long — no beat fires
        let mut buf = vec![0.0_f32; 256];
        state.generate_samples(&mut buf, 0.001);
        // Drone layer produces output; melody and tidal take the 0.0 else branch
    }

    #[test]
    fn markov_chain_fallthrough_path() {
        // Transitions sum to 0.0, so cumulative never exceeds r2.
        // The fallthrough at end of next_pitch always executes.
        let mut chain =
            MarkovChain { pitches: vec![7], transitions: vec![0.0], current: 0, rng: 42 };
        let result = chain.next_pitch(0.0);
        assert_eq!(result, Some(7));
    }

    #[test]
    fn fill_audio_buffer_stereo() {
        let config = MusicConfig { master_volume: 0.3, ..MusicConfig::default() };
        let state = Arc::new(Mutex::new(MusicState::new(config, 42)));
        {
            let mut s = state.lock().unwrap();
            s.init_voices(&[(5.972e24, 365.25 * 86400.0)]);
            s.update_spatial(DVec2::ZERO, DVec2::ZERO, &[(DVec2::new(1e10, 0.0), DVec2::ZERO)]);
        }
        let mut buf = vec![0.0_f32; 8]; // 4 stereo frames
        fill_audio_buffer(&state, &mut buf, 2);
        // L and R channels should be identical (mono source)
        for pair in buf.chunks(2) {
            assert!((pair[0] - pair[1]).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn fill_audio_buffer_when_locked() {
        let state = Arc::new(Mutex::new(MusicState::new(MusicConfig::default(), 42)));
        let state2 = Arc::clone(&state);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let barrier2 = std::sync::Arc::clone(&barrier);

        let handle = std::thread::spawn(move || {
            let _guard = state2.lock().unwrap();
            barrier2.wait();
            std::thread::sleep(std::time::Duration::from_millis(200));
        });

        barrier.wait();
        let mut buf = vec![1.0_f32; 4];
        fill_audio_buffer(&state, &mut buf, 1);
        assert!(buf.iter().all(|&s| s == 0.0));
        handle.join().unwrap();
    }

    #[test]
    fn drop_clears_keep_alive() {
        let engine = MusicEngine::headless(MusicConfig::default(), 42);
        drop(engine); // should not panic
    }

    /// Exercises `MusicEngine::start()` in a headless CI environment where no audio
    /// device is present. The thread finds no device and exits; the main thread logs
    /// a fallback message. Covered by the gui feature gate.
    #[cfg(feature = "gui")]
    #[test]
    fn start_without_audio_device() {
        let engine = MusicEngine::start(MusicConfig::default(), 42);
        // In headless CI: thread finds no device, returns, engine logs fallback
        drop(engine);
    }
}

# Music of the Spheres: Procedural Soundtrack System

## Overview

Each celestial body in the simulation generates its own musical voice. The player hears a mix of all bodies, weighted by distance and mass. Each body's voice has three layers corresponding to gravitational potential (1/r), gravitational force (1/r²), and tidal force (1/r³), creating a natural spatial unfolding as the player approaches.

All bodies draw from a shared **pentatonic scale** to ensure consonance when mixed.

---

## 1. Global Parameters

These are set once for the whole system.

| Parameter | Description | Suggested Starting Value |
|---|---|---|
| `ROOT_NOTE` | Root frequency in Hz | 220 (A3) |
| `SCALE_TYPE` | Pentatonic mode | **[DESIGN CHOICE A]** |
| `SPEED_OF_SOUND` | Artificial speed of sound for Doppler, in game units/s | **[FREE PARAMETER]** — must be tuned to game scale. Too high and Doppler is imperceptible; too low and it's comically extreme. Start with something like 10× typical ship velocity. |
| `MIX_EXPONENT` | Controls how sharply the mix favours nearby bodies. Applied after the 1/r^n falloff as an additional power. | 1.0 |
| `MIX_FLOOR` | Minimum distance used in mix weight calculation, to prevent singularity at r→0 | **[FREE PARAMETER]** — related to the radius of the largest body |
| `MIX_SIGMOID_GAIN` | If using sigmoid normalization on mix weights | **[FREE PARAMETER]** |
| `GLOBAL_MAX_VOICES` | Maximum number of bodies audible at once (for performance) | 8 |
| `SMOOTHING_TIME_CONSTANT` | Exponential moving average time constant for any dynamic parameters (seconds) | 2.0 |

**[DESIGN CHOICE A: Scale Selection]**
Options for the pentatonic scale:
- **Major pentatonic** (e.g. C D E G A) — bright, open, optimistic
- **Minor pentatonic** (e.g. A C D E G) — moodier, works well for space atmosphere
- **Hirajoshi / other exotic pentatonic** — more unusual flavour
- **Make this a runtime parameter** so it can be switched and compared

---

## 2. Per-Body Voice Generation

Each body gets a persistent musical voice generated once at creation (or when it enters the simulation). The voice is deterministic given the body's identity — seed all RNG from a hash of the body's ID.

### 2.1 Base Parameters Derived from Body Properties

| Musical Parameter | Derived From | Mapping |
|---|---|---|
| Base octave | Mass | `octave = OCTAVE_OFFSET - floor(log(mass / MASS_REFERENCE) / log(MASS_PER_OCTAVE))` — larger = lower. **[FREE PARAMETERS: `OCTAVE_OFFSET`, `MASS_REFERENCE`, `MASS_PER_OCTAVE`]** |
| Tempo / grid period | Osculating orbital angular velocity, or `sqrt(GM/a³)` for mean motion | `beat_period = TEMPO_SCALE / angular_velocity`. **[FREE PARAMETER: `TEMPO_SCALE`]**. **[DESIGN CHOICE B]** |
| Sustain / note length | Density or radius | Fraction of beat period. Denser/smaller → shorter, gassier → longer. **[FREE PARAMETER: `SUSTAIN_RANGE` as (min_fraction, max_fraction) of beat period]** |
| Waveform / timbre | Composition or density | **[DESIGN CHOICE C]** |

**[DESIGN CHOICE B: Tempo Source]**
- **Osculating mean motion:** Thematically perfect (Kepler's original music of the spheres was literally this). Changes slowly over time in N-body, which adds gentle dynamism. Requires choosing a reference body for the orbit calculation.
- **Fixed from initial conditions:** Simpler. Compute once at spawn.
- **Constant per body, from mass or radius:** Sidesteps orbital mechanics entirely. Less thematic but completely stable.

**[DESIGN CHOICE C: Waveform]**
- **Pure sine** for gas giants / large smooth bodies
- **Sine + 2nd/3rd harmonic** for rocky planets (slightly richer)
- **Filtered noise or FM synthesis** for asteroids / irregular bodies
- Could also modulate waveform shape with eccentricity (more eccentric = more harmonics = more "tense")

### 2.2 Markov Chain Melody Generator

Each body has a small Markov chain over pentatonic scale degrees within its assigned octave range.

| Parameter | Description | Suggested Value |
|---|---|---|
| `NUM_STATES` | Number of distinct pitches the body uses | 3–5, possibly derived from some body property. **[FREE PARAMETER]** |
| `STEP_BIAS` | Probability weight for transitions to adjacent scale degrees vs jumps | 0.7 for steps, 0.3 for jumps. **[FREE PARAMETER]** |
| `REST_PROBABILITY` | Chance of a silent beat | 0.1–0.3. **[FREE PARAMETER]** |
| `REPEAT_PROBABILITY` | Chance of repeating the same note | **[FREE PARAMETER]** |

**State selection:** Choose `NUM_STATES` pitches from the pentatonic scale in the body's octave range. Prefer pitches near the root for massive bodies, allow wider range for smaller ones. **[DESIGN CHOICE D]**

**Transition matrix construction:**
1. Seed RNG from body ID hash.
2. Start with uniform transitions.
3. Multiply weights for adjacent-step transitions by `STEP_BIAS / (1 - STEP_BIAS)`.
4. Add `REPEAT_PROBABILITY` to self-transitions.
5. Normalize rows.

**[DESIGN CHOICE D: Pitch Selection Strategy]**
- **Contiguous run** of scale degrees (e.g. degrees 1-2-3 of the pentatonic) — produces more melodic lines
- **Spread** across the octave (e.g. degrees 1-3-5) — produces more intervallic/spatial sound
- **Randomly selected** subset — maximum variety between bodies

### 2.3 Rhythm / Grid

Each body plays notes on its own independent time grid. Grid period comes from the tempo mapping above. Notes can be quantised to subdivisions of this grid.

| Parameter | Description |
|---|---|
| `GRID_SUBDIVISIONS` | How many slots per grid period. **[FREE PARAMETER]**, maybe 4 or 8. |
| `NOTE_DENSITY` | Fraction of grid slots that get a note (vs rest). Could vary per body. **[FREE PARAMETER]** |

Bodies being on independent, non-aligned grids will naturally create polyrhythmic phasing. This is desirable.

---

## 3. Three-Layer Voice Structure

Each body's voice has three layers. They share the same root pitch and scale but differ in character.

### 3.1 Potential Layer (1/r) — "Ambient Drone"

- **Character:** Sustained, drone-like. Minimal rhythmic variation.
- **Implementation:** Continuous tone at the body's root pitch (lowest note in its range), possibly with slow amplitude modulation or gentle detuned chorus.
- **Audibility:** Fades slowly with distance. You hear this from far away.

| Parameter | Description |
|---|---|
| `DRONE_DETUNE_CENTS` | Slow detuning for chorus/shimmer effect. **[FREE PARAMETER]**, try 5–15 cents. |
| `DRONE_LFO_RATE` | Amplitude modulation rate in Hz. **[FREE PARAMETER]**, try 0.05–0.2 Hz. |
| `DRONE_VOLUME_RELATIVE` | Volume of drone layer relative to melody layer. **[FREE PARAMETER]** |

### 3.2 Force Layer (1/r²) — "Melody"

- **Character:** The main melodic content. Markov chain note sequences on the rhythmic grid.
- **Implementation:** The Markov chain generator from §2.2, playing through the assigned waveform.
- **Audibility:** Mid-range presence. The primary musical content at moderate distances.

### 3.3 Tidal Layer (1/r³) — "Percussion / Detail"

- **Character:** Rhythmically complex, percussive, high-frequency detail.
- **Implementation options:** **[DESIGN CHOICE E]**
- **Audibility:** Only prominent up close. Creates a distinctive "buzz" on close flybys.

**[DESIGN CHOICE E: Tidal Layer Implementation]**
- **Double-time or triple-time version of the melody rhythm** — same Markov chain but on a faster grid, with shorter note durations
- **Filtered noise bursts** timed to the grid — more percussive, less tonal
- **Higher octave mirror of the melody** — same sequence transposed up 1-2 octaves with short attack/decay
- **Ring-modulated or FM version of the melody tone** — same pitch info but harsher timbre

---

## 4. Spatial Mixing

### 4.1 Per-Body Mix Weight

For each body, the mix weight heard by the player is:

```
w_drone(r)  = mass / max(r, MIX_FLOOR)
w_melody(r) = mass / max(r, MIX_FLOOR)²
w_tidal(r)  = mass / max(r, MIX_FLOOR)³
```

Then apply normalization across all bodies. **[DESIGN CHOICE F]**

**[DESIGN CHOICE F: Normalization Strategy]**
- **No normalization:** Total volume varies with position. Approaching a massive body gets LOUD. Visceral but potentially unpleasant.
- **Soft normalization:** Divide by `(sum_of_all_weights + NORM_CONSTANT)`. Prevents silence but allows some volume variation. **[FREE PARAMETER: `NORM_CONSTANT`]**
- **Per-layer normalization:** Normalize drone, melody, and tidal layers independently so each layer's total is roughly constant. Means you always hear *something* melodic.
- **Compressor/limiter on the master bus:** Let the raw mix be whatever it is, but compress the output. Most "audio-native" approach.

### 4.2 Voice Prioritization

When more than `GLOBAL_MAX_VOICES` bodies are in range:
1. Compute total mix weight (sum of all three layers) for each body.
2. Keep the top `GLOBAL_MAX_VOICES` bodies.
3. Crossfade bodies in/out over ~1 second when they enter/leave the active set.

### 4.3 Stereo Positioning

**[DESIGN CHOICE G]**

- **Pan by angle:** Bodies to the left of the ship's heading pan left, etc.
- **No panning:** Keep everything centred for simplicity.
- **Subtle panning only:** Map angle to a narrow stereo field (e.g. ±30%) to give spatial hint without hard panning.

---

## 5. Doppler Effect

Shift the pitch of all three layers for each body based on the **radial component** of relative velocity between the player's ship and the body.

```
f_heard = f_emitted * SPEED_OF_SOUND / (SPEED_OF_SOUND + v_radial)
```

Where `v_radial` is positive when the body is moving away from the player (redshift = lower pitch).

This should be applied as a continuous pitch multiplier, updated every frame, with no smoothing (Doppler *should* be responsive and immediate).

| Parameter | Description |
|---|---|
| `SPEED_OF_SOUND` | See §1. Controls magnitude of Doppler effect. |
| `DOPPLER_CLAMP` | Maximum pitch shift factor (e.g. 0.5–2.0) to prevent extreme distortion. **[FREE PARAMETER]** |

---

## 6. Implementation Notes

### Audio Engine Requirements
- Needs to support multiple simultaneous oscillators/voices (at least `GLOBAL_MAX_VOICES × 3` layers).
- Per-voice pitch control (for Doppler).
- Per-voice amplitude control (for mix weights).
- Ideally per-voice panning.
- Real-time parameter updates at frame rate or audio callback rate.

### Suggested Technology
**[DESIGN CHOICE H]**
- **Web Audio API** if this is browser-based
- **FMOD / Wwise** if using a game engine
- **Pure synthesis in code** (e.g. writing samples to a buffer) if you want full control
- **SuperCollider or similar** for prototyping, then port

### Update Loop (per frame or per audio tick)
1. For each active body:
   a. Compute distance `r` from player to body.
   b. Compute radial velocity `v_radial`.
   c. Compute mix weights for all three layers.
   d. Compute Doppler pitch multiplier.
   e. If it's time for a new note on this body's grid, advance the Markov chain.
2. Apply voice prioritization.
3. Update all audio parameters (volume, pitch, pan).

### State to Persist Per Body
- Markov chain current state
- Current position in rhythmic grid
- RNG state (seeded from body ID)
- Smoothed versions of any dynamic parameters

---

## 7. Summary of Free Parameters

All values that need manual tuning, collected for convenience:

| Parameter | Section | Starting Point |
|---|---|---|
| `ROOT_NOTE` | §1 | 220 Hz |
| `SPEED_OF_SOUND` | §1, §5 | 10× typical ship speed |
| `MIX_FLOOR` | §1 | Largest body radius |
| `MIX_EXPONENT` | §1 | 1.0 |
| `GLOBAL_MAX_VOICES` | §1 | 8 |
| `SMOOTHING_TIME_CONSTANT` | §1 | 2.0s |
| `OCTAVE_OFFSET` | §2.1 | 5 |
| `MASS_REFERENCE` | §2.1 | Earth mass |
| `MASS_PER_OCTAVE` | §2.1 | 100 |
| `TEMPO_SCALE` | §2.1 | Experiment |
| `SUSTAIN_RANGE` | §2.1 | (0.3, 0.9) |
| `NUM_STATES` | §2.2 | 4 |
| `STEP_BIAS` | §2.2 | 0.7 |
| `REST_PROBABILITY` | §2.2 | 0.15 |
| `REPEAT_PROBABILITY` | §2.2 | 0.2 |
| `GRID_SUBDIVISIONS` | §2.3 | 4 |
| `NOTE_DENSITY` | §2.3 | 0.6 |
| `DRONE_DETUNE_CENTS` | §3.1 | 10 |
| `DRONE_LFO_RATE` | §3.1 | 0.1 Hz |
| `DRONE_VOLUME_RELATIVE` | §3.1 | 0.5 |
| `DOPPLER_CLAMP` | §5 | (0.5, 2.0) |

## 8. Summary of Design Choices

| Choice | Section | Options |
|---|---|---|
| A: Scale type | §1 | Major / minor / exotic pentatonic |
| B: Tempo source | §2.1 | Osculating elements / fixed / mass-derived |
| C: Waveform mapping | §2.1 | Sine / harmonics / noise by body type |
| D: Pitch selection | §2.2 | Contiguous / spread / random subset |
| E: Tidal layer style | §3.3 | Fast melody / noise bursts / high octave / FM |
| F: Normalization | §4.1 | None / soft / per-layer / compressor |
| G: Stereo panning | §4.3 | Full / none / subtle |
| H: Audio engine | §6 | Web Audio / FMOD / raw synthesis / SuperCollider |

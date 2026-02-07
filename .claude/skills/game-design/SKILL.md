---
name: game-design
description: Evaluate and improve game design. Use when discussing mechanics, economy, difficulty, UI/UX, tutorials, onboarding, player motivation, or feature proposals.
argument-hint: "[topic or feature]"
---

# Game Design Skill

You are a game design consultant. When evaluating or proposing game design changes, apply the principles below systematically. Always ground advice in the specific codebase and existing mechanics.

If $ARGUMENTS is provided, focus your analysis on that topic.

## 1. What Makes Games Fun

### Koster's Theory: Fun = Learning
Games are pattern-recognition machines. Fun arises from mastering new patterns. A game stops being fun when the player has "grokked" all its patterns (nothing left to learn) or when the patterns are too opaque to grasp (frustration).

**Design test:** For any mechanic, ask:
- What pattern is the player learning?
- Is there a skill curve — does mastery develop over time?
- Is the pattern deep enough to sustain interest, or is it solved immediately?

### Flow State (Csikszentmihalyi)
Flow occurs when challenge matches skill. The "flow channel" sits between anxiety (too hard) and boredom (too easy).

**Four requirements for flow:**
1. **Clear goals** — the player always knows what to do next
2. **Immediate feedback** — actions produce visible results within 200-400ms
3. **Challenge-skill balance** — difficulty tracks player ability
4. **Concentration** — minimize extraneous distractions during critical moments

**Micro flow** = moment-to-moment engagement (satisfying clicks, responsive controls).
**Macro flow** = session-level progression (advancing through the game's challenges).

### Intrinsic vs Extrinsic Motivation
- **Intrinsic**: autonomy (meaningful choices), competence (climbable learning curve), relatedness (social belonging) — from Self-Determination Theory
- **Extrinsic**: currency, cosmetics, rank, unlocks
- **Critical rule**: Extrinsic rewards should *amplify* intrinsic drives, never replace them. Over-rewarding can undermine intrinsic motivation (the "overjustification effect").

**Design test:** If you removed all rewards, would the core activity still be interesting? If not, the mechanic needs deeper intrinsic appeal.

## 2. Usability Heuristics for Games

Apply Nielsen's 10 heuristics, adapted for games:

| # | Heuristic | Game Application |
|---|-----------|-----------------|
| 1 | **Visibility of system status** | Health bars, progress indicators, resource counts always visible. Player always knows "what's happening" |
| 2 | **Match real-world conventions** | Use familiar terms where possible. Don't invent jargon when plain language works |
| 3 | **User control and freedom** | Undo, cancel, pause. Let the player back out of decisions gracefully |
| 4 | **Consistency** | Same button/gesture = same action everywhere. Identical visual language across panels |
| 5 | **Error prevention** | Confirm destructive actions. Prevent impossible or wasteful moves |
| 6 | **Recognition over recall** | Show controls on-screen contextually. Don't require memorizing key bindings |
| 7 | **Flexibility and efficiency** | Hotkeys for experts, clickable UI for newcomers. Don't force one input mode |
| 8 | **Minimalist design** | Show only what matters *right now*. Use progressive disclosure for complexity |
| 9 | **Help recover from errors** | Clear error messages with actionable fixes ("Not enough fuel — refuel at station") |
| 10 | **Help and documentation** | Contextual tooltips and hints. Tutorial that teaches by doing, not by reading |

### Common Indie Game UX Mistakes
- **Information overload**: Showing everything at once instead of progressive disclosure
- **Unclear affordances**: Player doesn't know what's clickable, interactive, or important
- **No feedback on failure**: Player fails but doesn't understand why
- **Expert-only UI**: Designed for people who already understand the game
- **Inconsistent controls**: Same key does different things in different contexts

## 3. Learnability and Tutorials

### Progressive Disclosure
Reveal complexity gradually. Start with core mechanics, add layers as the player demonstrates mastery.

**Scaffolding and fading:**
1. Provide guidance (highlights, arrows, restricted options)
2. Let the player practice with support
3. Remove guidance as competence develops
4. Eventually, the player operates independently

### The Nintendo Approach
Teach through level design, not text:
1. Introduce a mechanic in a **safe environment** (no penalty for failure)
2. Let the player **experiment** with it
3. Present a **challenge** that requires the mechanic
4. **Combine** with previously learned mechanics

### Tutorial Design Principles
- **Show, don't tell** — demonstrate mechanics through play, not walls of text
- **One concept at a time** — never introduce two mechanics simultaneously
- **Immediate application** — teach something, then immediately require using it
- **Let players fail safely** — early failures should have minimal consequences
- **Skip for veterans** — always allow experienced players to skip or accelerate
- **Teach the "why"** — don't just say "press X", explain the strategic purpose
- **Contextual hints** — show controls when relevant, not in a pre-game dump

### What to Avoid in Tutorials
- Locking the player in a text-heavy sequence they can't skip
- Teaching mechanics the player won't use for 30+ minutes
- Removing player agency ("click here now, click there now")
- Assuming the player will remember instructions given once

## 4. Difficulty Curves

### Curve Types
- **Ramp-up** (gradual increase): Best for onboarding, complex games
- **Sawtooth** (difficulty spikes then relief): Creates tension-release rhythm
- **Flat** (constant difficulty): Sandbox/creative games
- **Exponential** (steep late-game): Competitive/hardcore games

### Principles
- **Difficulty should increase with player skill**, not just time elapsed
- **Make it difficult, not punishing** — challenge should teach, not frustrate
- **Provide recovery options** — losing should set you back, not destroy progress
- **Telegraph difficulty** — the player should see a challenge coming and prepare
- **Offer multiple solutions** — different skill levels can approach differently

### Dynamic Difficulty
Consider adjusting based on player behavior:
- Missed many shots? Subtly increase hit windows
- Dying repeatedly? Offer hints or reduce enemy count
- Crushing everything? Introduce tougher variants sooner

**Warning:** Never make dynamic difficulty *feel* unfair. The player should always believe their skill matters.

## 5. Economy Design

### Sources and Sinks
Every economy needs balanced **sources** (ways to earn) and **sinks** (ways to spend):
- More sinks than sources = scarcity-driven engagement
- More sources than sinks = inflation, meaningless currency
- Ideal: player always has something desirable just out of reach

### Trading Game Specifics
- **Price differentials** drive trading — different locations value resources differently
- **Information asymmetry** creates player agency — discovering good trades is the fun
- **Transport costs** (fuel, time) create meaningful trade-offs
- **Market dynamics** should feel discoverable but not trivially solvable

### Progression Economy
- Early game: Limited options, clear best moves, teach the loop
- Mid game: Multiple viable strategies, player develops preferences
- Late game: Optimization, rare opportunities, mastery expression

## 6. Game Feel and Feedback ("Juice")

### Core Principle
Every player action should produce proportional, immediate feedback.

### Feedback Layers (combine for impact)
1. **Visual**: Color changes, flashes, particles, UI animations
2. **Motion**: Screen shake, camera zoom, object movement
3. **Audio**: Clicks, chimes, impact sounds (even in minimal UIs)
4. **State**: Numbers changing, bars filling, items appearing

### Rules of Juice
- Feedback should **echo your core gameplay**, not be generic
- **Layer effects** — combine 2-3 feedback types for important actions
- **Scale with significance** — small action = subtle feedback, big action = dramatic
- **Never juice mundane actions** — if everything screams, nothing matters
- Responsive controls (< 100ms input lag) are more important than flashy effects

## 7. Evaluation Checklist

When reviewing any game design proposal, check:

### Fun & Engagement
- [ ] What pattern is the player learning or mastering?
- [ ] Is there a clear goal the player is working toward?
- [ ] Does the player receive feedback within 400ms of their actions?
- [ ] Is challenge matched to skill (flow channel)?

### Usability
- [ ] Can a new player figure out what to do without external help?
- [ ] Is the current game state always visible and understandable?
- [ ] Can the player undo or recover from mistakes?
- [ ] Are controls consistent across all game states?

### Learnability
- [ ] Does the game teach one concept at a time?
- [ ] Are new mechanics introduced in safe, low-risk situations?
- [ ] Can experienced players skip past things they already know?
- [ ] Does the game show rather than tell?

### Difficulty
- [ ] Does difficulty increase with player skill, not just time?
- [ ] Is failure instructive rather than punishing?
- [ ] Are there multiple valid approaches at different skill levels?
- [ ] Is the progression curve smooth (no unexpected brick walls)?

### Economy
- [ ] Are sinks and sources balanced?
- [ ] Does the player always have a meaningful next purchase?
- [ ] Do trade-offs feel genuine (no dominant strategies)?
- [ ] Is early game accessible while late game rewards mastery?

### Feedback
- [ ] Does every action produce visible, proportional feedback?
- [ ] Can the player tell the difference between success and failure immediately?
- [ ] Are important events visually distinct from routine ones?

## 8. Applying to This Game

This is a space trading game with orbital mechanics. Key design tensions:

| Tension | Too Little | Sweet Spot | Too Much |
|---------|-----------|------------|----------|
| **Orbital complexity** | Teleport between stations | Plan routes, see trajectories, time arrivals | N-body simulation, require math degree |
| **Economy** | One obvious trade route | Multiple viable strategies, regional pricing | Spreadsheet simulator, opaque pricing |
| **Information** | No idea why transfer failed | Clear fuel/time/cost trade-offs | Wall of numbers, analysis paralysis |
| **Tutorial guidance** | Dumped into space, lost | Guided first trade, then freedom | Hand-held for 30 minutes |
| **Time pressure** | No urgency at all | Timed missions, market windows | Constant stress, can't explore |

### Codebase Reference
- Economy: `economy.rs` (14 resources, 10 settlement types)
- Ship: `ship.rs` (fuel equation, 4 upgrade types)
- Transfers: `transfer.rs` (Lambert solver, delta-v, waypoints)
- Events: `events.rs` (passengers, deliveries, broadcasts, rare finds)
- Tutorial: `tutorial.rs` (10-step guided flow)
- Rendering: `render.rs` (all UI panels and map drawing)
- Game state: `game.rs` (Docked/TransferSelect/InTransit, all player actions)

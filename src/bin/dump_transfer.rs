//! Dump orbit and transfer trajectory data as JSON for verification.
use gravity_game::test_support::{planner_quick_transfers, EphemerisCache, Game};

const AU: f64 = 1.496e11;
const G: f64 = 6.674e-11;
/// Five years of ephemeris coverage for transfer planning.
const FIVE_YEARS: f64 = 5.0 * 365.25 * 86400.0;

fn dump_scenario(
    name: &str,
    game: &Game,
    cache: &EphemerisCache,
    from_idx: usize,
    to_idx: usize,
    time: f64,
) {
    let system = &game.system;
    let ship = &game.ship;
    let options = planner_quick_transfers(cache, system, ship, from_idx, to_idx, time);

    let from_pos = system.body_position(from_idx, time);
    let to_pos = system.body_position(to_idx, time);

    println!("  {{");
    println!("    \"name\": \"{name}\",");
    println!(
        "    \"from\": {{\"name\": \"{}\", \"idx\": {from_idx}, \"pos\": [{}, {}], \"r_au\": {}}},",
        system.bodies[from_idx].name,
        from_pos.x,
        from_pos.y,
        from_pos.length() / AU
    );
    println!(
        "    \"to\": {{\"name\": \"{}\", \"idx\": {to_idx}, \"pos\": [{}, {}], \"r_au\": {}}},",
        system.bodies[to_idx].name,
        to_pos.x,
        to_pos.y,
        to_pos.length() / AU
    );
    println!("    \"star_mass\": {},", system.star_mass);
    println!("    \"time\": {time},");

    // Orbits
    println!("    \"orbits\": [");
    for (bi, &body_idx) in [from_idx, to_idx].iter().enumerate() {
        let body = &system.bodies[body_idx];
        let orbit = body.orbit.as_ref().unwrap();
        print!("      {{\"name\": \"{}\", \"points\": [", body.name);
        for i in 0..=100 {
            let t = orbit.period * (f64::from(i) / 100.0);
            let pos = system.body_position(body_idx, t);
            if i > 0 {
                print!(", ");
            }
            print!("[{}, {}]", pos.x, pos.y);
        }
        println!("]}}{}", if bi == 0 { "," } else { "" });
    }
    println!("    ],");

    // Transfer options with full physics data
    println!("    \"transfers\": [");
    for (i, opt) in options.iter().enumerate() {
        let arrival_pos = system.body_position(to_idx, time + opt.travel_time);
        let last_wp = opt.trajectory.waypoints().last().unwrap();
        let endpoint_error_au = last_wp.distance(arrival_pos) / AU;

        // Energy at departure: E = v²/2 - GM/r
        let dep_speed = opt.departure_vel.length();
        let dep_r = from_pos.length();
        let dep_energy = dep_speed * dep_speed / 2.0 - G * system.star_mass / dep_r;

        // Semi-major axis from energy: a = -GM/(2E)
        let semi_major_au = if dep_energy.abs() > 1e-10 {
            (-G * system.star_mass / (2.0 * dep_energy)) / AU
        } else {
            unreachable!("parabolic trajectory with zero energy")
        };

        println!("      {{");
        println!("        \"label\": \"{}\",", opt.label);
        println!("        \"delta_v\": {:.1},", opt.delta_v);
        println!("        \"travel_time_days\": {:.1},", opt.travel_time / 86400.0);
        println!("        \"affordable\": {},", opt.affordable);
        println!("        \"orbital_vel\": [{}, {}],", opt.orbital_vel.x, opt.orbital_vel.y);
        println!("        \"departure_vel\": [{}, {}],", opt.departure_vel.x, opt.departure_vel.y);
        println!("        \"dv_from_vel\": {:.1},", (opt.departure_vel - opt.orbital_vel).length());
        println!("        \"arrival_pos\": [{}, {}],", arrival_pos.x, arrival_pos.y);
        println!("        \"endpoint\": [{}, {}],", last_wp.x, last_wp.y);
        println!("        \"endpoint_error_au\": {endpoint_error_au:.6},");
        println!("        \"endpoint_r_au\": {:.4},", last_wp.length() / AU);
        println!("        \"semi_major_au\": {semi_major_au:.4},");

        // Trajectory bounds
        let mut min_r = f64::INFINITY;
        let mut max_r = 0.0_f64;
        for wp in opt.trajectory.waypoints() {
            let r = wp.length();
            min_r = min_r.min(r);
            max_r = max_r.max(r);
        }
        println!("        \"traj_min_r_au\": {:.4},", min_r / AU);
        println!("        \"traj_max_r_au\": {:.4},", max_r / AU);

        // Waypoints (sampled for plotting)
        print!("        \"waypoints\": [");
        for (j, wp) in opt.trajectory.waypoints().iter().step_by(5).enumerate() {
            if j > 0 {
                print!(", ");
            }
            print!("[{}, {}]", wp.x, wp.y);
        }
        println!("]");

        print!("      }}");
        if i < options.len() - 1 {
            print!(",");
        }
        println!();
    }
    println!("    ]");
    print!("  }}");
}

fn main() {
    let game = Game::new(42);
    let cache = EphemerisCache::precompute(&game.system, 0.0, FIVE_YEARS, 86_400.0);
    let inhabited = game.system.inhabited_indices();

    println!("{{");
    println!("  \"au\": {AU},");
    println!("  \"scenarios\": [");

    // Scenario 1: First two inhabited bodies
    dump_scenario("inhabited_pair", &game, &cache, inhabited[0], inhabited[1], 0.0);
    println!(",");

    // Scenario 2: Reverse direction
    dump_scenario("inhabited_reverse", &game, &cache, inhabited[1], inhabited[0], 0.0);
    println!(",");

    // Scenario 3: First and third inhabited
    dump_scenario("inhabited_far", &game, &cache, inhabited[0], inhabited[2], 0.0);
    println!(",");

    // Scenario 4: Different seed
    let game2 = Game::new(99);
    let cache2 = EphemerisCache::precompute(&game2.system, 0.0, FIVE_YEARS, 86_400.0);
    let inhabited2 = game2.system.inhabited_indices();
    dump_scenario("seed_99", &game2, &cache2, inhabited2[0], inhabited2[1], 0.0);
    println!();

    println!("  ]");
    println!("}}");
}

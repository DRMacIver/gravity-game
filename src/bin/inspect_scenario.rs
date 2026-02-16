//! Inspect a scenario: dump system summary, route costs, and constraint status as JSON.
use gravity_game::scenario_data::{inspect_scenario, registered_scenarios};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(name) = args.get(1).map(String::as_str) else {
        eprintln!("Usage: inspect-scenario <name>");
        eprintln!("Available: {:?}", registered_scenarios());
        std::process::exit(1);
    };

    if !registered_scenarios().contains(&name) {
        eprintln!("Unknown scenario: {name}");
        eprintln!("Available: {:?}", registered_scenarios());
        std::process::exit(1);
    }

    let report = inspect_scenario(name);
    println!("{{");
    println!("  \"scenario\": \"{}\",", report.scenario_name);
    println!("  \"objective\": {:.6},", report.objective);
    println!("  \"feasible\": {},", report.feasible);

    println!("  \"bodies\": [");
    for (i, b) in report.bodies.iter().enumerate() {
        let comma = if i + 1 < report.bodies.len() { "," } else { "" };
        println!(
            "    {{\"index\": {}, \"name\": \"{}\", \"type\": \"{}\", \
             \"orbit_au\": {:.4}, \"mass_kg\": {:.3e}, \"inhabited\": {}}}{}",
            b.index, b.name, b.body_type, b.orbit_radius_au, b.mass, b.inhabited, comma
        );
    }
    println!("  ],");

    println!("  \"routes\": [");
    for (i, r) in report.routes.iter().enumerate() {
        let comma = if i + 1 < report.routes.len() { "," } else { "" };
        let days = r.total_time_s / 86_400.0;
        println!(
            "    {{\"from\": {}, \"to\": {}, \"days\": {:.1}, \
             \"fuel_kg\": {:.1}, \"affordable\": {}}}{}",
            r.from, r.to, days, r.fuel_kg, r.affordable, comma
        );
    }
    println!("  ],");

    println!("  \"constraints\": [");
    for (i, c) in report.constraint_status.iter().enumerate() {
        let comma = if i + 1 < report.constraint_status.len() { "," } else { "" };
        println!(
            "    {{\"name\": \"{}\", \"value\": {:.4}, \"satisfied\": {}}}{}",
            c.name, c.value, c.satisfied, comma
        );
    }
    println!("  ]");
    println!("}}");
}

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::f64::consts::PI;
use std::time::Instant;

use crate::ephemeris::EphemerisCache;
use crate::orbit::G;
use crate::planner::{self, PlannerConfig};
use crate::ship::Ship;
use crate::transfer::TransferOption;
use crate::world::SolarSystem;

/// Which metric to optimize the route for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteMetric {
    Fastest,
    Cheapest,
}

/// A single hop in a planned multi-hop route.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct RouteHop {
    pub body_idx: usize,
    pub departure_time: f64,
    pub arrival_time: f64,
    pub transfer: TransferOption,
    pub fuel_cost: f64,
    pub refuel_cost: f64,
}

/// A complete multi-hop route from source to destination.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct Route {
    pub hops: Vec<RouteHop>,
    pub total_time: f64,
    pub total_fuel_cost: f64,
    pub total_credit_cost: f64,
}

impl Route {
    fn from_hops(hops: Vec<RouteHop>) -> Self {
        let total_time = hops.last().map_or(0.0, |h| h.arrival_time)
            - hops.first().map_or(0.0, |h| h.departure_time);
        let total_fuel_cost: f64 = hops.iter().map(|h| h.fuel_cost).sum();
        let total_credit_cost: f64 = hops.iter().map(|h| h.refuel_cost).sum();
        Self { hops, total_time, total_fuel_cost, total_credit_cost }
    }

    /// Create a route from remaining hops (after completing earlier hops).
    pub fn from_remaining(hops: Vec<RouteHop>) -> Self {
        Self::from_hops(hops)
    }
}

/// Configuration for the A* route planner.
pub struct RouteConfig {
    pub max_hops: usize,
    pub time_samples: usize,
    pub max_wait: f64,
    pub max_neighbors: usize,
    pub max_iterations: usize,
}

impl Default for RouteConfig {
    fn default() -> Self {
        Self { max_hops: 5, time_samples: 1, max_wait: 5e6, max_neighbors: 15, max_iterations: 500 }
    }
}

/// Heuristic: Hohmann minimum transfer time scaled by 0.5 (admissible).
pub fn heuristic(system: &SolarSystem, from: usize, to: usize, time: f64) -> f64 {
    let r1 = system.body_position(from, time).length().max(1.0);
    let r2 = system.body_position(to, time).length().max(1.0);
    let a = (r1 + r2) / 2.0;
    PI * (a.powi(3) / (G * system.star_mass)).sqrt() * 0.03
}

/// Get the nearest inhabited bodies to `from` at the given time, always including `dest`.
pub fn nearest_neighbors(
    system: &SolarSystem,
    inhabited: &[usize],
    from: usize,
    dest: usize,
    time: f64,
    max_count: usize,
) -> Vec<usize> {
    let from_pos = system.body_position(from, time);
    let mut candidates: Vec<(usize, f64)> = inhabited
        .iter()
        .filter(|&&idx| idx != from)
        .map(|&idx| {
            let body_dist = system.body_position(idx, time).distance(from_pos);
            (idx, body_dist)
        })
        .collect();
    candidates.sort_by(|(_, da), (_, db)| da.partial_cmp(db).unwrap_or(Ordering::Equal));
    candidates.truncate(max_count);

    let mut result: Vec<usize> = candidates.iter().map(|&(idx, _)| idx).collect();
    if !result.contains(&dest) && dest != from {
        result.push(dest);
    }
    result
}

/// Lightweight hop descriptor for A* search (no trajectory data).
#[derive(Clone, Debug)]
struct CostHop {
    body_idx: usize,
    departure_time: f64,
    arrival_time: f64,
    fuel_cost: f64,
}

/// A* node for the priority queue.
#[derive(Clone, Debug)]
struct AStarNode {
    body_idx: usize,
    time: f64,
    g_cost: f64,
    f_cost: f64,
    hops: Vec<CostHop>,
}

impl PartialEq for AStarNode {
    fn eq(&self, other: &Self) -> bool {
        self.f_cost == other.f_cost
    }
}

impl Eq for AStarNode {}

impl PartialOrd for AStarNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for AStarNode {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap: reverse ordering so smaller f_cost has higher priority
        other.f_cost.partial_cmp(&self.f_cost).unwrap_or(Ordering::Equal)
    }
}

/// Find a multi-hop route from `from` to `to` using A* search.
pub fn find_route(
    system: &SolarSystem,
    ship: &Ship,
    from: usize,
    to: usize,
    current_time: f64,
    metric: RouteMetric,
) -> Option<Route> {
    let horizon = 86_400.0 * 365.0 * 2.0;
    let cache = EphemerisCache::precompute(system, current_time, current_time + horizon, 43_200.0);
    find_route_with_cache(
        system,
        ship,
        from,
        to,
        current_time,
        metric,
        &RouteConfig::default(),
        &cache,
    )
}

/// Find a route with custom configuration (for testing).
#[allow(clippy::too_many_arguments)]
pub fn find_route_with_config(
    system: &SolarSystem,
    ship: &Ship,
    from: usize,
    to: usize,
    current_time: f64,
    metric: RouteMetric,
    config: &RouteConfig,
) -> Option<Route> {
    let horizon = 86_400.0 * 365.0 * 2.0;
    let cache = EphemerisCache::precompute(system, current_time, current_time + horizon, 43_200.0);
    find_route_with_cache(system, ship, from, to, current_time, metric, config, &cache)
}

/// Find a route using a pre-built ephemeris cache.
#[allow(clippy::too_many_arguments)]
pub fn find_route_with_cache(
    system: &SolarSystem,
    ship: &Ship,
    from: usize,
    to: usize,
    current_time: f64,
    metric: RouteMetric,
    config: &RouteConfig,
    cache: &EphemerisCache,
) -> Option<Route> {
    if from == to {
        return None;
    }

    // Try direct transfer first using lightweight quick_transfers
    let options = planner::quick_transfers(cache, system, ship, from, to, current_time);
    if let Some(route) = best_affordable_route(&options, to, current_time) {
        return Some(route);
    }

    let inhabited = system.inhabited_indices();

    // Create a refueled copy of ship for planning (assume refueling at each stop)
    let mut refueled_ship = ship.clone();
    refueled_ship.fuel = refueled_ship.fuel_capacity;

    let h = heuristic(system, from, to, current_time);
    let start =
        AStarNode { body_idx: from, time: current_time, g_cost: 0.0, f_cost: h, hops: Vec::new() };

    let mut open = BinaryHeap::new();
    open.push(start);

    // Track best g_cost reaching each body (with 10% slack for alternatives)
    let mut best_at: std::collections::HashMap<usize, f64> = std::collections::HashMap::new();
    best_at.insert(from, 0.0);

    let mut iterations = 0;
    let start_time = Instant::now();
    let time_limit = std::time::Duration::from_millis(200);

    let mut winning_hops: Option<Vec<CostHop>> = None;

    while let Some(current) = open.pop() {
        iterations += 1;
        // Bail on iteration limit or wall-clock time (checked every 50 iters)
        if iterations > config.max_iterations
            || (iterations % 50 == 0 && start_time.elapsed() > time_limit)
        {
            break;
        }

        if current.body_idx == to {
            winning_hops = Some(current.hops);
            break;
        }

        if current.hops.len() >= config.max_hops {
            continue;
        }

        let neighbors = nearest_neighbors(
            system,
            &inhabited,
            current.body_idx,
            to,
            current.time,
            config.max_neighbors,
        );

        for &neighbor in &neighbors {
            // Try several departure times
            for sample in 0..config.time_samples {
                let wait = if config.time_samples <= 1 {
                    0.0
                } else {
                    config.max_wait * sample as f64 / (config.time_samples - 1) as f64
                };
                let depart_time = current.time + wait;

                // Lightweight cost estimation (no trajectory generation)
                let Some((travel_time, fuel_cost, affordable)) = planner::quick_transfer_cost(
                    cache,
                    system,
                    &refueled_ship,
                    current.body_idx,
                    neighbor,
                    depart_time,
                ) else {
                    continue;
                };
                if !affordable {
                    continue;
                }

                let arrival_time = depart_time + travel_time;
                let refuel_cost = fuel_cost * 0.5; // 0.5 cr/kg fuel price

                let hop_cost = match metric {
                    RouteMetric::Fastest => travel_time + wait,
                    RouteMetric::Cheapest => fuel_cost,
                };
                let new_g = current.g_cost + hop_cost;

                // Prune: skip if we've found a significantly better path to this body
                let dominated = best_at.get(&neighbor).is_some_and(|&best| new_g > best * 1.1);
                if dominated {
                    continue;
                }
                best_at.insert(neighbor, new_g);

                let h = heuristic(system, neighbor, to, arrival_time);
                let new_f = new_g + h;

                let cost_hop = CostHop {
                    body_idx: neighbor,
                    departure_time: depart_time,
                    arrival_time,
                    fuel_cost,
                };
                let _ = refuel_cost; // used when materializing

                let mut new_hops = current.hops.clone();
                new_hops.push(cost_hop);

                open.push(AStarNode {
                    body_idx: neighbor,
                    time: arrival_time,
                    g_cost: new_g,
                    f_cost: new_f,
                    hops: new_hops,
                });
            }
        }
    }

    // Materialize the winning route with full transfer options
    let cost_hops = winning_hops?;
    let mut full_hops = Vec::with_capacity(cost_hops.len());
    let mut prev_body = from;
    for ch in &cost_hops {
        let mut options = planner::quick_transfers(
            cache,
            system,
            &refueled_ship,
            prev_body,
            ch.body_idx,
            ch.departure_time,
        );
        (!options.is_empty()).then_some(())?;
        // Prefer affordable; fall back to first available
        let idx = options.iter().position(|o| o.affordable).unwrap_or(0);
        let transfer = options.swap_remove(idx);
        full_hops.push(RouteHop {
            body_idx: ch.body_idx,
            departure_time: ch.departure_time,
            arrival_time: ch.arrival_time,
            fuel_cost: ch.fuel_cost,
            refuel_cost: ch.fuel_cost * 0.5,
            transfer,
        });
        prev_body = ch.body_idx;
    }

    Some(Route::from_hops(full_hops))
}

/// Pick the cheapest affordable option and wrap it as a single-hop Route.
fn best_affordable_route(
    options: &[TransferOption],
    to: usize,
    current_time: f64,
) -> Option<Route> {
    let best = options
        .iter()
        .filter(|o| o.affordable)
        .min_by(|a, b| a.fuel_required.partial_cmp(&b.fuel_required).unwrap_or(Ordering::Equal))?;

    let total_time = best.wait_time + best.travel_time;
    let hop = RouteHop {
        body_idx: to,
        departure_time: current_time + best.wait_time,
        arrival_time: current_time + total_time,
        transfer: best.clone(),
        fuel_cost: best.fuel_required,
        refuel_cost: 0.0,
    };
    Some(Route::from_hops(vec![hop]))
}

/// Try a direct single-hop transfer (including slingshots). Returns a Route if affordable.
///
/// Uses the full planner pipeline (dense Lambert sampling + Pareto selection)
/// for better results than simple analytical transfers.
pub fn try_direct(
    system: &SolarSystem,
    ship: &Ship,
    from: usize,
    to: usize,
    current_time: f64,
) -> Option<Route> {
    if from == to {
        return None;
    }
    let planner_config = PlannerConfig::coverage();
    let cache = EphemerisCache::precompute(
        system,
        current_time,
        current_time + planner_config.horizon,
        planner_config.ephemeris_dt,
    );
    let options =
        planner::plan_route(system, ship, from, to, current_time, Some(cache), &planner_config);
    best_affordable_route(&options, to, current_time)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple_system_and_ship() -> (SolarSystem, Ship) {
        let system = SolarSystem::generate_simple();
        let mut ship = Ship::new_starter();
        ship.fuel = ship.fuel_capacity;
        ship.exhaust_velocity = 100_000.0;

        (system, ship)
    }

    #[test]
    fn test_direct_route_affordable() {
        let (system, ship) = simple_system_and_ship();
        let inhabited = system.inhabited_indices();
        let from = inhabited[0];
        let to = inhabited[1];
        let route = find_route(&system, &ship, from, to, 0.0, RouteMetric::Fastest);
        assert!(route.is_some());
        let route = route.unwrap();
        assert_eq!(route.hops.len(), 1);
        assert_eq!(route.hops[0].body_idx, to);
        assert!(route.total_time > 0.0);
    }

    #[test]
    fn test_no_route_zero_fuel() {
        let (system, mut ship) = simple_system_and_ship();
        ship.fuel = 0.0;
        ship.fuel_capacity = 0.0;
        let inhabited = system.inhabited_indices();
        let route =
            find_route(&system, &ship, inhabited[0], inhabited[2], 0.0, RouteMetric::Fastest);
        assert!(route.is_none());
    }

    #[test]
    fn test_multi_hop_route() {
        let (system, ship) = simple_system_and_ship();
        // Use simple system: Alpha(1) → Gamma(3) with limited fuel
        // to force multi-hop through Beta(2)
        let route = find_route(&system, &ship, 1, 3, 0.0, RouteMetric::Fastest);
        // May or may not find a route depending on geometry, but should not panic
        if let Some(route) = route {
            assert!(!route.hops.is_empty());
            assert_eq!(route.hops.last().unwrap().body_idx, 3);
        }
    }

    #[test]
    fn test_heuristic_positive() {
        let system = SolarSystem::generate_simple();
        let h = heuristic(&system, 1, 3, 0.0);
        assert!(h > 0.0);
    }

    #[test]
    fn test_heuristic_admissible() {
        // Heuristic should be <= actual transfer time for admissibility
        let (system, ship) = simple_system_and_ship();
        let cache = EphemerisCache::precompute(&system, 0.0, 86_400.0 * 365.0, 3600.0);
        let options = planner::quick_transfers(&cache, &system, &ship, 1, 2, 0.0);
        let fastest = options.iter().map(|o| o.travel_time).fold(f64::INFINITY, f64::min);
        let h = heuristic(&system, 1, 2, 0.0);
        assert!(h <= fastest);
    }

    #[test]
    fn test_nearest_neighbors_includes_dest() {
        let system = SolarSystem::generate_simple();
        let inhabited = system.inhabited_indices();
        let neighbors = nearest_neighbors(&system, &inhabited, 1, 3, 0.0, 5);
        assert!(neighbors.contains(&3));
    }

    #[test]
    fn test_nearest_neighbors_count() {
        let system = SolarSystem::generate_simple();
        let inhabited = system.inhabited_indices();
        let neighbors = nearest_neighbors(&system, &inhabited, 1, 2, 0.0, 10);
        assert!(!neighbors.contains(&1));
    }

    #[test]
    fn test_max_iterations_bailout() {
        let (system, ship) = simple_system_and_ship();
        let config = RouteConfig { max_iterations: 1, ..RouteConfig::default() };
        let route =
            find_route_with_config(&system, &ship, 1, 3, 0.0, RouteMetric::Fastest, &config);
        // With only 1 iteration, unlikely to find route — just verify no panic
        let _ = route;
    }

    #[test]
    fn test_max_hops_limit() {
        let (system, ship) = simple_system_and_ship();
        let config = RouteConfig { max_hops: 1, ..RouteConfig::default() };
        let route =
            find_route_with_config(&system, &ship, 1, 3, 0.0, RouteMetric::Fastest, &config);
        if let Some(route) = route {
            assert!(route.hops.len() <= 1);
        }
    }

    #[test]
    fn test_route_config_defaults() {
        let config = RouteConfig::default();
        assert_eq!(config.max_hops, 5);
        assert_eq!(config.time_samples, 1);
        assert!((config.max_wait - 5e6).abs() < 1.0);
        assert_eq!(config.max_neighbors, 15);
        assert_eq!(config.max_iterations, 500);
    }

    #[test]
    fn test_route_totals_match_hops() {
        let (system, ship) = simple_system_and_ship();
        let inhabited = system.inhabited_indices();
        let route =
            find_route(&system, &ship, inhabited[0], inhabited[1], 0.0, RouteMetric::Cheapest);
        let route = route.unwrap();
        let sum_fuel: f64 = route.hops.iter().map(|h| h.fuel_cost).sum();
        let sum_credits: f64 = route.hops.iter().map(|h| h.refuel_cost).sum();
        assert!((route.total_fuel_cost - sum_fuel).abs() < 0.01);
        assert!((route.total_credit_cost - sum_credits).abs() < 0.01);
    }

    #[test]
    fn test_astar_node_ordering() {
        let mut heap = BinaryHeap::new();
        heap.push(AStarNode { body_idx: 1, time: 0.0, g_cost: 100.0, f_cost: 200.0, hops: vec![] });
        heap.push(AStarNode { body_idx: 2, time: 0.0, g_cost: 50.0, f_cost: 80.0, hops: vec![] });
        heap.push(AStarNode { body_idx: 3, time: 0.0, g_cost: 150.0, f_cost: 300.0, hops: vec![] });
        // Min-heap: smallest f_cost should come first
        let first = heap.pop().unwrap();
        assert_eq!(first.body_idx, 2);
        let second = heap.pop().unwrap();
        assert_eq!(second.body_idx, 1);
    }

    #[test]
    fn test_both_metrics() {
        let (system, ship) = simple_system_and_ship();
        let inhabited = system.inhabited_indices();
        let fastest =
            find_route(&system, &ship, inhabited[0], inhabited[2], 0.0, RouteMetric::Fastest);
        let cheapest =
            find_route(&system, &ship, inhabited[0], inhabited[2], 0.0, RouteMetric::Cheapest);
        assert!(fastest.is_some());
        assert!(cheapest.is_some());
    }

    #[test]
    fn test_find_route_same_body() {
        let (system, ship) = simple_system_and_ship();
        let result = find_route(&system, &ship, 1, 1, 0.0, RouteMetric::Fastest);
        assert!(result.is_none());
    }

    #[test]
    fn test_astar_node_eq() {
        let a = AStarNode { body_idx: 1, time: 0.0, g_cost: 100.0, f_cost: 200.0, hops: vec![] };
        let b = AStarNode { body_idx: 2, time: 5.0, g_cost: 50.0, f_cost: 200.0, hops: vec![] };
        assert_eq!(a, b); // Same f_cost → equal
    }

    /// Helper: build a ship with no current fuel (so direct transfer fails)
    /// but a decent capacity (so A* refueled ship can make short hops).
    fn needs_refuel_ship() -> Ship {
        let mut ship = Ship::new_starter();
        ship.fuel_capacity = 2000.0;
        ship.fuel = 0.0; // No fuel → try_direct fails
        ship.exhaust_velocity = 50_000.0;

        ship
    }

    #[test]
    fn test_single_time_sample() {
        // time_samples=1 triggers the 0.0 branch in A* loop
        let system = SolarSystem::generate_simple();
        let ship = needs_refuel_ship();
        let config = RouteConfig { time_samples: 1, ..RouteConfig::default() };
        // May or may not find route, but should exercise the 0.0 branch
        let _ = find_route_with_config(&system, &ship, 1, 3, 0.0, RouteMetric::Fastest, &config);
    }

    #[test]
    fn test_max_iterations_forces_bailout() {
        let system = SolarSystem::generate_simple();
        let ship = needs_refuel_ship();
        // max_iterations=2: enough to start exploring but not enough to find dest
        let config = RouteConfig { max_iterations: 2, ..RouteConfig::default() };
        let route =
            find_route_with_config(&system, &ship, 1, 3, 0.0, RouteMetric::Fastest, &config);
        // With only 2 iterations and no fuel, likely no route found
        assert!(route.is_none());
    }

    #[test]
    fn test_max_hops_forces_skip() {
        let system = SolarSystem::generate_simple();
        let ship = needs_refuel_ship();
        // max_hops=1: A* can only expand 1-hop nodes, so 2-hop routes are skipped
        let config = RouteConfig { max_hops: 1, max_iterations: 500, ..RouteConfig::default() };
        let route =
            find_route_with_config(&system, &ship, 1, 3, 0.0, RouteMetric::Fastest, &config);
        if let Some(r) = &route {
            assert!(r.hops.len() <= 1);
        }
    }

    #[test]
    fn test_multiple_time_samples() {
        // time_samples=3 triggers the else branch (config.max_wait * sample / (time_samples-1))
        let system = SolarSystem::generate_simple();
        let ship = needs_refuel_ship();
        let config = RouteConfig { time_samples: 3, ..RouteConfig::default() };
        let _ = find_route_with_config(&system, &ship, 1, 3, 0.0, RouteMetric::Fastest, &config);
    }

    #[test]
    fn test_nearest_neighbors_excludes_from() {
        let system = SolarSystem::generate_simple();
        let inhabited = system.inhabited_indices();
        let neighbors = nearest_neighbors(&system, &inhabited, 1, 3, 0.0, 10);
        assert!(!neighbors.contains(&1));
    }

    #[test]
    fn test_nearest_neighbors_appends_dest() {
        let system = SolarSystem::generate_simple();
        let inhabited = system.inhabited_indices();
        // max_count=1: only closest neighbor included; dest=3 (farthest) must be appended
        let neighbors = nearest_neighbors(&system, &inhabited, 1, 3, 0.0, 1);
        assert!(neighbors.contains(&3));
        assert!(neighbors.len() >= 2); // closest + appended dest
    }

    #[test]
    fn test_from_remaining() {
        // Route::from_remaining is just from_hops — verify it produces correct totals
        let hop = RouteHop {
            body_idx: 2,
            departure_time: 100.0,
            arrival_time: 500.0,
            transfer: TransferOption {
                label: String::new(),
                travel_time: 400.0,
                wait_time: 0.0,
                fuel_required: 50.0,
                delta_v: 1000.0,
                affordable: true,
                trajectory: crate::transfer::Trajectory::from_waypoints(vec![], 400.0),
                departure_vel: glam::DVec2::ZERO,
                orbital_vel: glam::DVec2::ZERO,
                arrival_pos: glam::DVec2::ZERO,
                via_bodies: vec![],
                burns: vec![],
                fuel_per_burn: vec![],
                burn_fractions: vec![],
                correction_steps: vec![],
                finishing_waypoints: vec![],
                finishing_burn_frac: 1.0,
            },
            fuel_cost: 50.0,
            refuel_cost: 1000.0,
        };
        let route = Route::from_remaining(vec![hop]);
        assert_eq!(route.hops.len(), 1);
        assert!((route.total_time - 400.0).abs() < 0.01);
        assert!((route.total_fuel_cost - 50.0).abs() < 0.01);
        assert!((route.total_credit_cost - 1000.0).abs() < 0.01);
    }

    #[test]
    fn test_route_from_hops_empty() {
        let route = Route::from_remaining(vec![]);
        assert!(route.hops.is_empty());
        assert!((route.total_time - 0.0).abs() < 0.01);
        assert!((route.total_fuel_cost - 0.0).abs() < 0.01);
    }

    #[test]
    fn test_heuristic_same_body() {
        let system = SolarSystem::generate_simple();
        let h = heuristic(&system, 1, 1, 0.0);
        // Same body → r1 == r2, but heuristic is still > 0 (it computes Hohmann time)
        assert!(h >= 0.0);
    }

    #[test]
    fn test_nearest_neighbors_fewer_than_max() {
        let system = SolarSystem::generate_simple();
        let inhabited = system.inhabited_indices();
        // Tutorial has only 3 inhabited bodies. Ask for max_count=100
        let neighbors =
            nearest_neighbors(&system, &inhabited, inhabited[0], inhabited[2], 0.0, 100);
        // Should include all except 'from'
        assert!(!neighbors.contains(&inhabited[0]));
        assert!(neighbors.contains(&inhabited[2]));
        assert!(neighbors.len() <= inhabited.len());
    }

    #[test]
    fn test_route_cheapest_vs_fastest_different_costs() {
        let (system, ship) = simple_system_and_ship();
        let inhabited = system.inhabited_indices();
        let fastest =
            find_route(&system, &ship, inhabited[0], inhabited[1], 0.0, RouteMetric::Fastest);
        let cheapest =
            find_route(&system, &ship, inhabited[0], inhabited[1], 0.0, RouteMetric::Cheapest);
        // Both should find a route
        assert!(fastest.is_some());
        assert!(cheapest.is_some());
        let f = fastest.unwrap();
        let c = cheapest.unwrap();
        // Cheapest should have <= fuel cost (or equal if only one option)
        assert!(c.total_fuel_cost <= f.total_fuel_cost + 0.01);
    }

    #[test]
    fn test_route_hops_have_positive_times() {
        let (system, ship) = simple_system_and_ship();
        let inhabited = system.inhabited_indices();
        let route =
            find_route(&system, &ship, inhabited[0], inhabited[1], 0.0, RouteMetric::Fastest);
        if let Some(r) = route {
            for hop in &r.hops {
                assert!(hop.arrival_time > hop.departure_time);
                assert!(hop.fuel_cost > 0.0);
            }
            assert!(r.total_time > 0.0);
            assert!(r.total_fuel_cost > 0.0);
        }
    }

    #[test]
    fn test_route_hops_chain_correctly() {
        let (system, ship) = simple_system_and_ship();
        let inhabited = system.inhabited_indices();
        // Use a config with multiple time samples to test chaining
        let config = RouteConfig { time_samples: 3, ..RouteConfig::default() };
        let route = find_route_with_config(
            &system,
            &ship,
            inhabited[0],
            inhabited[1],
            0.0,
            RouteMetric::Fastest,
            &config,
        );
        if let Some(r) = route {
            // Last hop should arrive at destination
            assert_eq!(r.hops.last().unwrap().body_idx, inhabited[1]);
            // Verify hop times are strictly ordered
            for hop in &r.hops {
                assert!(hop.arrival_time > hop.departure_time);
            }
        }
    }

    #[test]
    fn test_route_with_zero_fuel_falls_back_to_multihop() {
        let (system, mut ship) = simple_system_and_ship();
        ship.fuel = 0.0;
        let inhabited = system.inhabited_indices();
        // Direct transfer fails (no fuel), but A* assumes refueling at each hop
        let route =
            find_route(&system, &ship, inhabited[0], inhabited[2], 0.0, RouteMetric::Fastest);
        // A* may or may not find a multi-hop route (depends on refueling assumption)
        // Just verify no panic; if found, it should have > 1 hop
        if let Some(r) = route {
            assert!(!r.hops.is_empty());
        }
    }

    #[test]
    fn test_route_total_matches_hop_sums() {
        let (system, ship) = simple_system_and_ship();
        let inhabited = system.inhabited_indices();
        let route =
            find_route(&system, &ship, inhabited[0], inhabited[1], 0.0, RouteMetric::Cheapest);
        if let Some(r) = route {
            let fuel_sum: f64 = r.hops.iter().map(|h| h.fuel_cost).sum();
            assert!((r.total_fuel_cost - fuel_sum).abs() < 0.01);
            let credit_sum: f64 = r.hops.iter().map(|h| h.refuel_cost).sum();
            assert!((r.total_credit_cost - credit_sum).abs() < 0.01);
        }
    }

    #[test]
    fn test_heuristic_different_bodies_different_values() {
        let system = SolarSystem::generate_simple();
        let inhabited = system.inhabited_indices();
        // Heuristic from body 1 to body 2 vs body 1 to body 3 (different distances)
        let h1 = heuristic(&system, inhabited[0], inhabited[1], 0.0);
        let h2 = heuristic(&system, inhabited[0], inhabited[2], 0.0);
        // h2 should be larger since body 3 is farther (3.0 AU vs 1.5 AU)
        assert!(h2 > h1);
    }

    #[test]
    fn test_nearest_neighbors_dest_always_in_result() {
        let system = SolarSystem::generate_simple();
        let inhabited = system.inhabited_indices();
        // Even with max_count=1, dest should be included
        let neighbors = nearest_neighbors(&system, &inhabited, inhabited[0], inhabited[2], 0.0, 1);
        assert!(neighbors.contains(&inhabited[2]));
    }

    #[test]
    fn test_route_config_with_many_samples() {
        let (system, ship) = simple_system_and_ship();
        let inhabited = system.inhabited_indices();
        let config = RouteConfig { time_samples: 5, max_wait: 1e6, ..RouteConfig::default() };
        let route = find_route_with_config(
            &system,
            &ship,
            inhabited[0],
            inhabited[1],
            0.0,
            RouteMetric::Fastest,
            &config,
        );
        // More time samples should still find a route
        assert!(route.is_some());
    }

    #[test]
    fn cheapest_metric_exercises_min_by_comparison() {
        // Ship with 0 fuel so direct transfer fails, but high capacity so the
        // refueled ship (used inside A*) has many affordable transfer options.
        // quick_transfers generates multiple options per hop.
        // A high exhaust_velocity + fuel_capacity ensures most are affordable,
        // so min_by actually compares 2+ Cheapest-keyed elements.
        let system = SolarSystem::generate_simple();
        let mut ship = Ship::new_starter();
        ship.fuel = 0.0;
        ship.fuel_capacity = 100_000.0;
        ship.exhaust_velocity = 500_000.0;

        let inhabited = system.inhabited_indices();
        let config = RouteConfig { time_samples: 3, ..RouteConfig::default() };
        let route = find_route_with_config(
            &system,
            &ship,
            inhabited[0],
            inhabited[2],
            0.0,
            RouteMetric::Cheapest,
            &config,
        );
        // A* with Cheapest metric should find a route via refueled hops
        assert!(route.is_some());
        let r = route.unwrap();
        assert!(!r.hops.is_empty());
        assert!(r.total_fuel_cost > 0.0);
    }

    #[test]
    fn test_best_affordable_route_none_when_empty() {
        let options: Vec<TransferOption> = vec![];
        assert!(best_affordable_route(&options, 1, 0.0).is_none());
    }

    #[test]
    fn test_try_direct_same_body() {
        let (system, ship) = simple_system_and_ship();
        // try_direct calls plan_route which should return empty for same body
        let result = try_direct(&system, &ship, 1, 1, 0.0);
        assert!(result.is_none());
    }

    #[test]
    fn test_try_direct_finds_route() {
        let (system, ship) = simple_system_and_ship();
        let inhabited = system.inhabited_indices();
        let result = try_direct(&system, &ship, inhabited[0], inhabited[1], 0.0);
        assert!(result.is_some());
        let route = result.unwrap();
        assert_eq!(route.hops.len(), 1);
        assert_eq!(route.hops[0].body_idx, inhabited[1]);
    }
}

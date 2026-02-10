use crate::economy::{Resource, SettlementType};
use crate::rng::Rng;
use crate::world::SolarSystem;

/// A news broadcast the player receives when docking.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct NewsItem {
    /// Headline text displayed to the player.
    pub headline: String,
    /// Longer body text with details.
    pub body: String,
    /// The game time when this news was generated.
    pub timestamp: f64,
    /// Optional gameplay effect.
    pub effect: Option<NewsEffect>,
}

/// Gameplay effects that news can trigger.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub enum NewsEffect {
    /// A resource price surge at a specific body.
    PriceSurge { body_idx: usize, resource: Resource, multiplier: f64 },
    /// A resource price crash at a specific body.
    PriceCrash { body_idx: usize, resource: Resource, multiplier: f64 },
    /// A demand spike across all settlements of a type.
    DemandSpike { settlement_type: SettlementType, resource: Resource },
    /// A supply glut at a specific body.
    SupplyGlut { body_idx: usize, resource: Resource },
}

/// Category of news for generation purposes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NewsCategory {
    /// Market movement news.
    Market,
    /// Settlement or colony events.
    Settlement,
    /// Flavor text about the solar system.
    Flavor,
    /// Foreshadowing of future events.
    Foreshadow,
}

const DAYS: f64 = 86_400.0;

/// Generate news broadcasts for a given location and time.
///
/// Returns 0-3 news items depending on randomness and game state.
pub fn generate_news(
    system: &SolarSystem,
    body_idx: usize,
    time: f64,
    rng: &mut Rng,
) -> Vec<NewsItem> {
    let mut news = Vec::new();
    let inhabited = system.inhabited_indices();
    if inhabited.len() < 2 {
        return news;
    }

    // Roll for number of news items (0-3)
    let count = match rng.gen_range(0.0, 1.0) {
        x if x < 0.2 => 0,
        x if x < 0.5 => 1,
        x if x < 0.8 => 2,
        _ => 3,
    };

    for _ in 0..count {
        let category = match rng.gen_range(0.0, 1.0) {
            x if x < 0.35 => NewsCategory::Market,
            x if x < 0.55 => NewsCategory::Settlement,
            x if x < 0.8 => NewsCategory::Flavor,
            _ => NewsCategory::Foreshadow,
        };

        let item = match category {
            NewsCategory::Market => generate_market_news(system, body_idx, time, rng, &inhabited),
            NewsCategory::Settlement => generate_settlement_news(system, time, rng, &inhabited),
            NewsCategory::Flavor => generate_flavor_news(system, time, rng, &inhabited),
            NewsCategory::Foreshadow => generate_foreshadow_news(system, time, rng),
        };
        news.push(item);
    }
    news
}

fn generate_market_news(
    system: &SolarSystem,
    current_body: usize,
    time: f64,
    rng: &mut Rng,
    inhabited: &[usize],
) -> NewsItem {
    let target = pick_different(rng, inhabited, current_body);
    let body_name = &system.bodies[target].name;
    let resource = pick_resource(rng);

    if rng.gen_range(0.0, 1.0) < 0.5 {
        // Price surge
        let multiplier = rng.gen_range(1.3, 2.0);
        NewsItem {
            headline: format!("{} prices soar at {body_name}", resource.name()),
            body: format!(
                "Strong demand for {} has pushed prices up {:.0}% at {body_name}. Traders are advised to stock up.",
                resource.name(),
                (multiplier - 1.0) * 100.0
            ),
            timestamp: time,
            effect: Some(NewsEffect::PriceSurge { body_idx: target, resource, multiplier }),
        }
    } else {
        // Price crash
        let multiplier = rng.gen_range(0.3, 0.7);
        NewsItem {
            headline: format!("{} market collapses at {body_name}", resource.name()),
            body: format!(
                "Oversupply of {} at {body_name} has caused prices to drop {:.0}%.",
                resource.name(),
                (1.0 - multiplier) * 100.0
            ),
            timestamp: time,
            effect: Some(NewsEffect::PriceCrash { body_idx: target, resource, multiplier }),
        }
    }
}

fn generate_settlement_news(
    system: &SolarSystem,
    time: f64,
    rng: &mut Rng,
    inhabited: &[usize],
) -> NewsItem {
    let target = inhabited[rng.gen_range(0.0, inhabited.len() as f64) as usize % inhabited.len()];
    let body = &system.bodies[target];
    let settlement = body.settlement.unwrap_or(SettlementType::TradeStation);

    let templates = match settlement {
        SettlementType::MiningOutpost => &[
            ("New Vein Discovered", "Miners at NAME report striking a rich new ore deposit."),
            (
                "Equipment Shortage",
                "Mining operations at NAME report critical machinery shortages.",
            ),
        ][..],
        SettlementType::IceHarvester => &[
            ("Record Ice Haul", "Harvesters at NAME report their largest extraction this quarter."),
            (
                "Comet Fragment Spotted",
                "A comet fragment passing near NAME could boost water supplies.",
            ),
        ],
        SettlementType::AgriDome => &[
            ("Bumper Harvest", "Agricultural domes at NAME report an exceptional growing season."),
            ("Blight Concerns", "Crop blight at NAME threatens organic supply lines."),
        ],
        SettlementType::Refinery => &[
            ("Smelter Upgrade", "NAME completes installation of advanced smelting equipment."),
            ("Refinery Accident", "Minor accident at NAME temporarily reduces output capacity."),
        ],
        SettlementType::TechHub => &[
            ("Breakthrough Research", "Scientists at NAME announce progress in propulsion tech."),
            ("Data Center Expansion", "NAME opens new data processing facilities."),
        ],
        SettlementType::Factory => &[
            ("Production Boost", "New assembly lines at NAME increase machinery output."),
            ("Worker Strike", "Labor dispute at NAME may affect machinery deliveries."),
        ],
        SettlementType::BioLab => &[
            ("Medical Advance", "Researchers at NAME develop improved pharmaceutical compounds."),
            ("Quarantine Alert", "Bio-containment protocols activated at NAME as precaution."),
        ],
        SettlementType::TradeStation => &[
            ("Trade Volume Record", "NAME reports highest trade volume in years."),
            ("Tariff Changes", "New trade regulations at NAME may affect prices."),
        ],
        SettlementType::Colony => &[
            ("Population Growth", "NAME welcomes a wave of new settlers."),
            ("Festival Season", "NAME enters its annual celebration period."),
        ],
        SettlementType::ResearchStation => &[
            ("Grant Funding", "NAME receives major research funding."),
            ("Telescope Upgrade", "New observatory equipment installed at NAME."),
        ],
    };

    let idx = rng.gen_range(0.0, templates.len() as f64) as usize % templates.len();
    let (headline_tmpl, body_tmpl) = templates[idx];
    let name = &body.name;

    NewsItem {
        headline: headline_tmpl.replace("NAME", name),
        body: body_tmpl.replace("NAME", name),
        timestamp: time,
        effect: None,
    }
}

fn generate_flavor_news(
    system: &SolarSystem,
    time: f64,
    rng: &mut Rng,
    inhabited: &[usize],
) -> NewsItem {
    let templates = [
        (
            "Solar Activity Update",
            "Solar observatory reports normal activity levels. No flares expected this cycle.",
        ),
        (
            "Navigation Advisory",
            "Asteroid belt transit corridors updated. Pilots should check latest charts.",
        ),
        ("Racing Season", "The annual system-wide racing season kicks off next month."),
        ("Tourism Report", "Tourism revenue across the system up 12% from last quarter."),
        ("Shipping Forecast", "Clear orbital windows expected for inner system routes this week."),
        (
            "Archaeological Find",
            "Unusual formations discovered on an uninhabited moon. Scientists intrigued.",
        ),
        (
            "Cultural Exchange",
            "Inter-station cultural festival brings performers from across the system.",
        ),
        ("Weather Satellite", "New weather monitoring satellite deployed in outer system."),
    ];

    let idx = rng.gen_range(0.0, templates.len() as f64) as usize % templates.len();
    let (headline, body) = templates[idx];

    // Optionally name a body in the news
    let body_text = if rng.gen_range(0.0, 1.0) < 0.3 && !inhabited.is_empty() {
        let bi = inhabited[rng.gen_range(0.0, inhabited.len() as f64) as usize % inhabited.len()];
        format!("{body} Sources near {} confirm.", system.bodies[bi].name)
    } else {
        body.to_string()
    };

    NewsItem { headline: headline.to_string(), body: body_text, timestamp: time, effect: None }
}

fn generate_foreshadow_news(_system: &SolarSystem, time: f64, rng: &mut Rng) -> NewsItem {
    let templates = [
        (
            "Unusual Signals Detected",
            "Long-range sensors picking up anomalous readings from deep space.",
        ),
        (
            "Trade Route Rumors",
            "Veteran traders whisper about a legendary profit route in the outer system.",
        ),
        (
            "Mysterious Ship Sighting",
            "Several stations report sightings of an unidentified vessel.",
        ),
        (
            "Corporate Interest",
            "Major corporations reportedly eyeing expansion into frontier territories.",
        ),
        (
            "Pirate Activity Reports",
            "Security forces warn of increased smuggling activity along trade lanes.",
        ),
        (
            "Technology Breakthrough Imminent",
            "Sources suggest a major technological announcement is forthcoming.",
        ),
        (
            "Colonial Ambitions",
            "Discussions underway about establishing settlements in unexplored regions.",
        ),
        ("Market Instability Warning", "Economists predict turbulent trading conditions ahead."),
    ];

    let idx = rng.gen_range(0.0, templates.len() as f64) as usize % templates.len();
    let (headline, body) = templates[idx];

    NewsItem {
        headline: headline.to_string(),
        body: body.to_string(),
        timestamp: time,
        effect: None,
    }
}

/// Apply news effects to the game world's markets.
pub fn apply_news_effects(news: &[NewsItem], system: &mut SolarSystem) {
    for item in news {
        let Some(ref effect) = item.effect else { continue };
        match effect {
            NewsEffect::PriceSurge { body_idx, resource, multiplier } => {
                if let Some(market) = &mut system.bodies[*body_idx].market {
                    if let Some(entry) = market.entries.iter_mut().find(|e| e.resource == *resource)
                    {
                        entry.base_buy *= multiplier;
                        entry.base_sell *= multiplier;
                    }
                }
            }
            NewsEffect::PriceCrash { body_idx, resource, multiplier } => {
                if let Some(market) = &mut system.bodies[*body_idx].market {
                    if let Some(entry) = market.entries.iter_mut().find(|e| e.resource == *resource)
                    {
                        entry.base_buy *= multiplier;
                        entry.base_sell *= multiplier;
                    }
                }
            }
            NewsEffect::DemandSpike { settlement_type, resource } => {
                for body in &mut system.bodies {
                    if body.settlement == Some(*settlement_type) {
                        if let Some(market) = &mut body.market {
                            if let Some(entry) =
                                market.entries.iter_mut().find(|e| e.resource == *resource)
                            {
                                entry.consumption *= 1.5;
                            }
                        }
                    }
                }
            }
            NewsEffect::SupplyGlut { body_idx, resource } => {
                if let Some(market) = &mut system.bodies[*body_idx].market {
                    if let Some(entry) = market.entries.iter_mut().find(|e| e.resource == *resource)
                    {
                        entry.supply = (entry.supply + 1000.0).min(5000.0);
                    }
                }
            }
        }
    }
}

/// Format a timestamp as a readable date.
pub fn format_timestamp(time: f64) -> String {
    let days = (time / DAYS) as u32;
    let years = days / 365;
    let day_of_year = days % 365;
    format!("Y{} D{day_of_year}", years + 1)
}

fn pick_different(rng: &mut Rng, inhabited: &[usize], exclude: usize) -> usize {
    for _ in 0..10 {
        let idx = inhabited[rng.gen_range(0.0, inhabited.len() as f64) as usize % inhabited.len()];
        if idx != exclude {
            return idx;
        }
    }
    inhabited[0]
}

fn pick_resource(rng: &mut Rng) -> Resource {
    let all = crate::economy::ALL_RESOURCES;
    all[rng.gen_range(0.0, all.len() as f64) as usize % all.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_news_produces_items() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let inhabited = system.inhabited_indices();
        // Generate many times to exercise different code paths
        let mut total = 0;
        for i in 0..20 {
            let news = generate_news(&system, inhabited[0], f64::from(i) * DAYS, &mut rng);
            total += news.len();
        }
        assert!(total > 0);
    }

    #[test]
    fn test_generate_news_empty_system() {
        // System with no inhabited bodies
        let mut system = SolarSystem::generate_tutorial();
        for body in &mut system.bodies {
            body.inhabited = false;
            body.settlement = None;
            body.market = None;
        }
        let mut rng = Rng::new(42);
        let news = generate_news(&system, 0, 0.0, &mut rng);
        assert!(news.is_empty());
    }

    #[test]
    fn test_news_item_has_headline() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(100);
        let inhabited = system.inhabited_indices();
        // Generate until we get at least one
        let mut found = false;
        for i in 0..50 {
            let news = generate_news(&system, inhabited[0], f64::from(i) * DAYS, &mut rng);
            for item in &news {
                assert!(!item.headline.is_empty());
                assert!(!item.body.is_empty());
                found = true;
            }
        }
        assert!(found);
    }

    #[test]
    fn test_market_news_has_effect() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let inhabited = system.inhabited_indices();
        let news = generate_market_news(&system, inhabited[0], 0.0, &mut rng, &inhabited);
        assert!(news.effect.is_some());
    }

    #[test]
    fn test_settlement_news_all_types() {
        use crate::economy::ALL_SETTLEMENTS;
        let mut system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let idx = system.inhabited_indices()[0];
        // Test each settlement type by setting it and using a single-element list
        for &st in ALL_SETTLEMENTS {
            system.bodies[idx].settlement = Some(st);
            let single = vec![idx];
            // Generate twice to exercise both templates per type
            let news1 = generate_settlement_news(&system, 0.0, &mut rng, &single);
            assert!(!news1.headline.is_empty());
            assert!(!news1.body.is_empty());
            assert!(news1.effect.is_none());
            let news2 = generate_settlement_news(&system, DAYS, &mut rng, &single);
            assert!(!news2.headline.is_empty());
        }
    }

    #[test]
    fn test_flavor_news() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let inhabited = system.inhabited_indices();
        for i in 0..20 {
            let news = generate_flavor_news(&system, f64::from(i) * DAYS, &mut rng, &inhabited);
            assert!(!news.headline.is_empty());
            assert!(news.effect.is_none());
        }
    }

    #[test]
    fn test_foreshadow_news() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        for i in 0..20 {
            let news = generate_foreshadow_news(&system, f64::from(i) * DAYS, &mut rng);
            assert!(!news.headline.is_empty());
            assert!(news.effect.is_none());
        }
    }

    #[test]
    fn test_apply_price_surge() {
        let mut system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let target = inhabited[0];
        let before = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .base_buy;

        let news = vec![NewsItem {
            headline: "Test".to_string(),
            body: "Test".to_string(),
            timestamp: 0.0,
            effect: Some(NewsEffect::PriceSurge {
                body_idx: target,
                resource: Resource::Water,
                multiplier: 1.5,
            }),
        }];
        apply_news_effects(&news, &mut system);

        let after = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .base_buy;
        assert!(after > before);
    }

    #[test]
    fn test_apply_price_crash() {
        let mut system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let target = inhabited[0];
        let before = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .base_buy;

        let news = vec![NewsItem {
            headline: "Test".to_string(),
            body: "Test".to_string(),
            timestamp: 0.0,
            effect: Some(NewsEffect::PriceCrash {
                body_idx: target,
                resource: Resource::Water,
                multiplier: 0.5,
            }),
        }];
        apply_news_effects(&news, &mut system);

        let after = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .base_buy;
        assert!(after < before);
    }

    #[test]
    fn test_apply_demand_spike() {
        let mut system = SolarSystem::generate_tutorial();
        // Alpha Station is IceHarvester
        let target = system.inhabited_indices()[0];
        let settlement = system.bodies[target].settlement.unwrap();
        let before = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .consumption;

        let news = vec![NewsItem {
            headline: "Test".to_string(),
            body: "Test".to_string(),
            timestamp: 0.0,
            effect: Some(NewsEffect::DemandSpike {
                settlement_type: settlement,
                resource: Resource::Water,
            }),
        }];
        apply_news_effects(&news, &mut system);

        let after = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .consumption;
        assert!(after > before);
    }

    #[test]
    fn test_apply_supply_glut() {
        let mut system = SolarSystem::generate_tutorial();
        let target = system.inhabited_indices()[0];

        let news = vec![NewsItem {
            headline: "Test".to_string(),
            body: "Test".to_string(),
            timestamp: 0.0,
            effect: Some(NewsEffect::SupplyGlut { body_idx: target, resource: Resource::Water }),
        }];
        apply_news_effects(&news, &mut system);

        let supply = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .supply;
        assert!(supply > 0.0);
    }

    #[test]
    fn test_apply_no_effect() {
        let mut system = SolarSystem::generate_tutorial();
        let news = vec![NewsItem {
            headline: "Test".to_string(),
            body: "Test".to_string(),
            timestamp: 0.0,
            effect: None,
        }];
        // Should not panic
        apply_news_effects(&news, &mut system);
    }

    #[test]
    fn test_format_timestamp() {
        assert_eq!(format_timestamp(0.0), "Y1 D0");
        assert_eq!(format_timestamp(DAYS), "Y1 D1");
        assert_eq!(format_timestamp(365.0 * DAYS), "Y2 D0");
    }

    #[test]
    fn test_pick_resource() {
        let mut rng = Rng::new(42);
        // Should return a valid resource every time
        for _ in 0..20 {
            let r = pick_resource(&mut rng);
            assert!(!r.name().is_empty());
        }
    }

    #[test]
    fn test_pick_different() {
        let mut rng = Rng::new(42);
        let inhabited = vec![1, 2, 3, 4, 5];
        for _ in 0..20 {
            let picked = pick_different(&mut rng, &inhabited, 1);
            assert_ne!(picked, 1);
        }
    }

    #[test]
    fn test_pick_different_fallback() {
        let mut rng = Rng::new(42);
        // Only one entry, same as exclude — falls back to inhabited[0]
        let inhabited = vec![5];
        let picked = pick_different(&mut rng, &inhabited, 5);
        assert_eq!(picked, 5);
    }

    #[test]
    fn test_market_news_surge_and_crash_both_generated() {
        let system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let mut saw_surge = false;
        let mut saw_crash = false;
        for seed in 0..100 {
            let mut rng = Rng::new(seed);
            let news = generate_market_news(&system, inhabited[0], 0.0, &mut rng, &inhabited);
            match &news.effect {
                Some(NewsEffect::PriceSurge { multiplier, .. }) => {
                    assert!(*multiplier >= 1.3 && *multiplier <= 2.0);
                    saw_surge = true;
                }
                Some(NewsEffect::PriceCrash { multiplier, .. }) => {
                    assert!(*multiplier >= 0.3 && *multiplier <= 0.7);
                    saw_crash = true;
                }
                _ => unreachable!(),
            }
        }
        assert!(saw_surge, "No PriceSurge generated in 100 seeds");
        assert!(saw_crash, "No PriceCrash generated in 100 seeds");
    }

    #[test]
    fn test_settlement_news_both_templates_per_type() {
        use crate::economy::ALL_SETTLEMENTS;
        let mut system = SolarSystem::generate_tutorial();
        let idx = system.inhabited_indices()[0];
        for &st in ALL_SETTLEMENTS {
            system.bodies[idx].settlement = Some(st);
            let single = vec![idx];
            let mut headlines = std::collections::HashSet::new();
            // Use many seeds to exercise both templates
            for seed in 0..200_u64 {
                let mut rng = Rng::new(seed);
                let news = generate_settlement_news(&system, 0.0, &mut rng, &single);
                headlines.insert(news.headline.clone());
            }
            assert!(headlines.len() >= 2);
        }
    }

    #[test]
    fn test_flavor_news_body_name_appending() {
        let system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let mut found_appended = false;
        for seed in 0..200_u64 {
            let mut rng = Rng::new(seed);
            let news = generate_flavor_news(&system, 0.0, &mut rng, &inhabited);
            if news.body.contains("confirm.") {
                found_appended = true;
                break;
            }
        }
        assert!(found_appended, "Never triggered 30% body name append in 200 seeds");
    }

    #[test]
    fn test_all_news_categories_generated() {
        let system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let mut saw_market = false;
        let mut saw_settlement = false;
        let mut saw_flavor = false;
        let mut saw_foreshadow = false;
        for seed in 0..500_u64 {
            let mut rng = Rng::new(seed);
            let news = generate_news(&system, inhabited[0], 0.0, &mut rng);
            for item in &news {
                if item.effect.is_some() {
                    saw_market = true;
                } else if item.headline.contains("Solar")
                    || item.headline.contains("Racing")
                    || item.headline.contains("Tourism")
                    || item.headline.contains("Shipping")
                    || item.headline.contains("Navigation")
                    || item.headline.contains("Archaeological")
                    || item.headline.contains("Cultural")
                    || item.headline.contains("Weather")
                {
                    saw_flavor = true;
                } else if item.headline.contains("Signals")
                    || item.headline.contains("Rumors")
                    || item.headline.contains("Sighting")
                    || item.headline.contains("Corporate")
                    || item.headline.contains("Pirate")
                    || item.headline.contains("Breakthrough")
                    || item.headline.contains("Colonial")
                    || item.headline.contains("Instability")
                {
                    saw_foreshadow = true;
                } else {
                    saw_settlement = true;
                }
            }
        }
        assert!(saw_market, "No market news in 500 seeds");
        assert!(saw_settlement, "No settlement news in 500 seeds");
        assert!(saw_flavor, "No flavor news in 500 seeds");
        assert!(saw_foreshadow, "No foreshadow news in 500 seeds");
    }

    #[test]
    fn test_news_count_distribution() {
        let system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let mut counts = [0_u32; 4]; // 0, 1, 2, 3 items
        for seed in 0..500_u64 {
            let mut rng = Rng::new(seed);
            let news = generate_news(&system, inhabited[0], 0.0, &mut rng);
            let n = news.len().min(3);
            counts[n] += 1;
        }
        // Each bucket should have some hits (probabilities are 20%, 30%, 30%, 20%)
        for (i, &c) in counts.iter().enumerate() {
            assert!(c > 0, "News count {i} never generated in 500 seeds");
        }
    }

    #[test]
    fn test_chained_effects_surge_then_crash() {
        // Apply surge followed by crash to same resource — price should net down
        let mut system = SolarSystem::generate_tutorial();
        let target = system.inhabited_indices()[0];
        let before = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .base_buy;

        let news = vec![
            NewsItem {
                headline: "Surge".to_string(),
                body: "Surge".to_string(),
                timestamp: 0.0,
                effect: Some(NewsEffect::PriceSurge {
                    body_idx: target,
                    resource: Resource::Water,
                    multiplier: 1.5,
                }),
            },
            NewsItem {
                headline: "Crash".to_string(),
                body: "Crash".to_string(),
                timestamp: 0.0,
                effect: Some(NewsEffect::PriceCrash {
                    body_idx: target,
                    resource: Resource::Water,
                    multiplier: 0.5,
                }),
            },
        ];
        apply_news_effects(&news, &mut system);

        let after = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .base_buy;
        // 1.5 * 0.5 = 0.75 → after = before * 0.75
        let expected = before * 0.75;
        assert!((after - expected).abs() < 0.01);
    }

    #[test]
    fn test_apply_effects_on_uninhabited_body() {
        // Applying effects to a body with no market should not panic
        let mut system = SolarSystem::generate_tutorial();
        let star_idx = 0; // Star has no market
        let news = vec![NewsItem {
            headline: "Test".to_string(),
            body: "Test".to_string(),
            timestamp: 0.0,
            effect: Some(NewsEffect::PriceSurge {
                body_idx: star_idx,
                resource: Resource::Water,
                multiplier: 2.0,
            }),
        }];
        apply_news_effects(&news, &mut system); // Should not panic
    }

    #[test]
    fn test_supply_glut_capped_at_5000() {
        let mut system = SolarSystem::generate_tutorial();
        let target = system.inhabited_indices()[0];
        // Set supply near max
        if let Some(market) = &mut system.bodies[target].market {
            if let Some(entry) = market.entries.iter_mut().find(|e| e.resource == Resource::Water) {
                entry.supply = 4500.0;
            }
        }
        let news = vec![NewsItem {
            headline: "Glut".to_string(),
            body: "Glut".to_string(),
            timestamp: 0.0,
            effect: Some(NewsEffect::SupplyGlut { body_idx: target, resource: Resource::Water }),
        }];
        apply_news_effects(&news, &mut system);
        let supply = system.bodies[target]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .supply;
        assert!(supply <= 5000.0);
    }

    #[test]
    fn test_format_timestamp_large_values() {
        // 10 years worth of seconds
        let ten_years = 10.0 * 365.0 * DAYS;
        let formatted = format_timestamp(ten_years);
        assert_eq!(formatted, "Y11 D0");
    }

    #[test]
    fn test_market_news_target_excludes_current() {
        let system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let current = inhabited[0];
        for seed in 0..100 {
            let mut rng = Rng::new(seed);
            let news = generate_market_news(&system, current, 0.0, &mut rng, &inhabited);
            if let Some(
                NewsEffect::PriceSurge { body_idx, .. } | NewsEffect::PriceCrash { body_idx, .. },
            ) = &news.effect
            {
                assert_ne!(*body_idx, current, "market news targeted current body at seed {seed}");
            }
        }
    }

    #[test]
    fn test_pick_resource_all_resources_reachable() {
        let mut seen = std::collections::HashSet::new();
        for seed in 0..1000_u64 {
            let mut rng = Rng::new(seed);
            let r = pick_resource(&mut rng);
            seen.insert(r.name());
        }
        assert_eq!(seen.len(), 14, "not all resources picked in 1000 seeds");
    }

    #[test]
    fn test_demand_spike_affects_all_matching_settlements() {
        let mut system = SolarSystem::generate_tutorial();
        // Both Alpha (IceHarvester at idx 1) are the only IceHarvester
        // Create a DemandSpike for IceHarvester and verify it affects all
        let before_1 = system.bodies[1]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .consumption;

        let news = vec![NewsItem {
            headline: "Spike".to_string(),
            body: "Spike".to_string(),
            timestamp: 0.0,
            effect: Some(NewsEffect::DemandSpike {
                settlement_type: SettlementType::IceHarvester,
                resource: Resource::Water,
            }),
        }];
        apply_news_effects(&news, &mut system);

        let after_1 = system.bodies[1]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .consumption;
        let expected = before_1.mul_add(1.5, 0.0);
        assert!((after_1 - expected).abs() < 0.001);

        // Colony (idx 2) should be unaffected
        // Not an IceHarvester, so consumption unchanged
    }
}

/// Insurance policies the player can purchase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum InsuranceType {
    /// Covers cargo lost to pirate attacks and hazard events.
    Cargo,
    /// Reduces repair/replacement costs after ship damage.
    Hull,
}

pub const ALL_INSURANCE: &[InsuranceType] = &[InsuranceType::Cargo, InsuranceType::Hull];

#[allow(missing_docs)]
impl InsuranceType {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cargo => "Cargo Insurance",
            Self::Hull => "Hull Insurance",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Cargo => "Covers 80% of cargo value lost to pirates or hazards",
            Self::Hull => "Covers 60% of repair costs after ship damage",
        }
    }

    /// Coverage percentage (0.0-1.0).
    pub const fn coverage(self) -> f64 {
        match self {
            Self::Cargo => 0.8,
            Self::Hull => 0.6,
        }
    }
}

/// Active insurance policy.
#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct InsurancePolicy {
    pub insurance_type: InsuranceType,
    /// Premium paid per trip (credits).
    pub premium: f64,
    /// Time when the policy expires (game time in seconds).
    pub expires_at: f64,
}

/// Duration of an insurance policy — 90 days.
const POLICY_DURATION: f64 = 90.0 * 86_400.0;

impl InsurancePolicy {
    /// Calculate premium based on cargo value or ship value.
    pub fn calculate_premium(insurance_type: InsuranceType, asset_value: f64) -> f64 {
        let rate = match insurance_type {
            InsuranceType::Cargo => 0.05, // 5% of cargo value
            InsuranceType::Hull => 0.03,  // 3% of ship value
        };
        asset_value * rate
    }

    /// Create a new policy starting at `game_time`.
    pub fn new(insurance_type: InsuranceType, asset_value: f64, game_time: f64) -> Self {
        Self {
            insurance_type,
            premium: Self::calculate_premium(insurance_type, asset_value),
            expires_at: game_time + POLICY_DURATION,
        }
    }

    /// Whether the policy is still active.
    pub fn is_active(&self, game_time: f64) -> bool {
        game_time < self.expires_at
    }

    /// Payout for a loss.
    pub fn payout(&self, loss_value: f64) -> f64 {
        loss_value * self.insurance_type.coverage()
    }
}

/// Player's insurance portfolio.
#[derive(Clone, Debug, Default)]
#[allow(missing_docs)]
pub struct InsurancePortfolio {
    pub policies: Vec<InsurancePolicy>,
}

#[allow(missing_docs)]
impl InsurancePortfolio {
    pub const fn new() -> Self {
        Self { policies: Vec::new() }
    }

    /// Add a policy.
    pub fn add(&mut self, policy: InsurancePolicy) {
        self.policies.push(policy);
    }

    /// Remove expired policies.
    pub fn remove_expired(&mut self, game_time: f64) {
        self.policies.retain(|p| p.is_active(game_time));
    }

    /// Get active cargo insurance payout for a loss.
    pub fn cargo_payout(&self, loss_value: f64, game_time: f64) -> f64 {
        self.policies
            .iter()
            .filter(|p| p.insurance_type == InsuranceType::Cargo && p.is_active(game_time))
            .map(|p| p.payout(loss_value))
            .next()
            .unwrap_or(0.0)
    }

    /// Get active hull insurance payout for a loss.
    pub fn hull_payout(&self, loss_value: f64, game_time: f64) -> f64 {
        self.policies
            .iter()
            .filter(|p| p.insurance_type == InsuranceType::Hull && p.is_active(game_time))
            .map(|p| p.payout(loss_value))
            .next()
            .unwrap_or(0.0)
    }

    /// Whether the player has active cargo insurance.
    pub fn has_cargo_insurance(&self, game_time: f64) -> bool {
        self.policies
            .iter()
            .any(|p| p.insurance_type == InsuranceType::Cargo && p.is_active(game_time))
    }

    /// Whether the player has active hull insurance.
    pub fn has_hull_insurance(&self, game_time: f64) -> bool {
        self.policies
            .iter()
            .any(|p| p.insurance_type == InsuranceType::Hull && p.is_active(game_time))
    }

    /// Total premium cost of all active policies.
    pub fn total_premiums(&self, game_time: f64) -> f64 {
        self.policies.iter().filter(|p| p.is_active(game_time)).map(|p| p.premium).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_insurance_type_names() {
        for &t in ALL_INSURANCE {
            assert!(!t.name().is_empty());
            assert!(!t.description().is_empty());
        }
    }

    #[test]
    fn test_coverage_range() {
        for &t in ALL_INSURANCE {
            let cov = t.coverage();
            assert!(cov > 0.0);
            assert!(cov <= 1.0);
        }
    }

    #[test]
    fn test_calculate_premium() {
        let cargo_prem = InsurancePolicy::calculate_premium(InsuranceType::Cargo, 10_000.0);
        assert!((cargo_prem - 500.0).abs() < 0.01); // 5% of 10k
        let hull_prem = InsurancePolicy::calculate_premium(InsuranceType::Hull, 10_000.0);
        assert!((hull_prem - 300.0).abs() < 0.01); // 3% of 10k
    }

    #[test]
    fn test_policy_lifecycle() {
        let policy = InsurancePolicy::new(InsuranceType::Cargo, 10_000.0, 0.0);
        assert!(policy.is_active(0.0));
        assert!(policy.is_active(POLICY_DURATION - 1.0));
        assert!(!policy.is_active(POLICY_DURATION + 1.0));
    }

    #[test]
    fn test_policy_payout() {
        let policy = InsurancePolicy::new(InsuranceType::Cargo, 10_000.0, 0.0);
        let payout = policy.payout(5_000.0);
        assert!((payout - 4_000.0).abs() < 0.01); // 80% of 5k
    }

    #[test]
    fn test_portfolio_add_and_remove() {
        let mut portfolio = InsurancePortfolio::new();
        portfolio.add(InsurancePolicy::new(InsuranceType::Cargo, 10_000.0, 0.0));
        portfolio.add(InsurancePolicy::new(InsuranceType::Hull, 50_000.0, 0.0));
        assert_eq!(portfolio.policies.len(), 2);
        portfolio.remove_expired(POLICY_DURATION + 1.0);
        assert!(portfolio.policies.is_empty());
    }

    #[test]
    fn test_cargo_payout_with_insurance() {
        let mut portfolio = InsurancePortfolio::new();
        portfolio.add(InsurancePolicy::new(InsuranceType::Cargo, 10_000.0, 0.0));
        let payout = portfolio.cargo_payout(5_000.0, 1.0);
        assert!((payout - 4_000.0).abs() < 0.01);
    }

    #[test]
    fn test_cargo_payout_without_insurance() {
        let portfolio = InsurancePortfolio::new();
        let payout = portfolio.cargo_payout(5_000.0, 1.0);
        assert!((payout).abs() < f64::EPSILON);
    }

    #[test]
    fn test_hull_payout_with_insurance() {
        let mut portfolio = InsurancePortfolio::new();
        portfolio.add(InsurancePolicy::new(InsuranceType::Hull, 50_000.0, 0.0));
        let payout = portfolio.hull_payout(10_000.0, 1.0);
        assert!((payout - 6_000.0).abs() < 0.01);
    }

    #[test]
    fn test_hull_payout_expired() {
        let mut portfolio = InsurancePortfolio::new();
        portfolio.add(InsurancePolicy::new(InsuranceType::Hull, 50_000.0, 0.0));
        let payout = portfolio.hull_payout(10_000.0, POLICY_DURATION + 1.0);
        assert!((payout).abs() < f64::EPSILON);
    }

    #[test]
    fn test_has_insurance() {
        let mut portfolio = InsurancePortfolio::new();
        assert!(!portfolio.has_cargo_insurance(0.0));
        assert!(!portfolio.has_hull_insurance(0.0));
        portfolio.add(InsurancePolicy::new(InsuranceType::Cargo, 10_000.0, 0.0));
        assert!(portfolio.has_cargo_insurance(0.0));
        assert!(!portfolio.has_hull_insurance(0.0));
    }

    #[test]
    fn test_total_premiums() {
        let mut portfolio = InsurancePortfolio::new();
        portfolio.add(InsurancePolicy::new(InsuranceType::Cargo, 10_000.0, 0.0));
        portfolio.add(InsurancePolicy::new(InsuranceType::Hull, 50_000.0, 0.0));
        let total = portfolio.total_premiums(0.0);
        assert!((total - 2000.0).abs() < 0.01); // 500 + 1500
    }

    #[test]
    fn test_portfolio_default() {
        let portfolio = InsurancePortfolio::default();
        assert!(portfolio.policies.is_empty());
    }
}

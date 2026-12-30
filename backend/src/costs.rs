use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct CreateRateRequest {
    pub currency: String,
    pub rate_minor_units: i64,
    pub effective_from: String,
    pub source: String,
}

#[derive(Debug, Serialize)]
pub struct RateResponse {
    pub id: Uuid,
    pub boq_item_id: Uuid,
    pub code: String,
    pub unit: String,
    pub currency: String,
    pub rate_minor_units: i64,
    pub effective_from: String,
    pub source: String,
}

#[derive(Debug, Deserialize)]
pub struct CostImpactRequest {
    pub previous_takeoff_id: Uuid,
    pub current_takeoff_id: Uuid,
    pub currency: String,
    pub as_of_date: String,
}

#[derive(Debug, Serialize)]
pub struct CostImpactResponse {
    pub previous_takeoff_id: Uuid,
    pub current_takeoff_id: Uuid,
    pub currency: String,
    pub as_of_date: String,
    pub rows: Vec<CostImpactRow>,
    pub caveat: &'static str,
}

#[derive(Debug, Serialize)]
pub struct CostImpactRow {
    pub boq_item_id: Uuid,
    pub code: String,
    pub description: String,
    pub unit: String,
    pub quantity_delta: Option<f64>,
    pub quantity_uncertainty: Option<f64>,
    pub rate_minor_units: Option<i64>,
    pub rate_effective_from: Option<String>,
    pub rate_source: Option<String>,
    pub cost_delta_minor_units: Option<f64>,
    pub cost_uncertainty_minor_units: Option<f64>,
    pub status: &'static str,
}

pub fn valid_currency(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_uppercase())
}

pub fn valid_date_shape(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, byte)| i == 4 || i == 7 || byte.is_ascii_digit())
}

pub fn calculate_cost(
    quantity_delta: f64,
    quantity_uncertainty: f64,
    rate_minor_units: i64,
) -> Result<(f64, f64), &'static str> {
    if !quantity_delta.is_finite()
        || !quantity_uncertainty.is_finite()
        || quantity_uncertainty < 0.0
        || rate_minor_units < 0
    {
        return Err("invalid cost-impact inputs");
    }
    let rate = rate_minor_units as f64;
    let cost = quantity_delta * rate;
    let uncertainty = quantity_uncertainty * rate;
    if !cost.is_finite() || !uncertainty.is_finite() {
        return Err("cost impact exceeds the supported numeric range");
    }
    Ok((cost, uncertainty))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_currency_and_date_shape() {
        assert!(valid_currency("USD"));
        assert!(!valid_currency("usd"));
        assert!(!valid_currency("US"));
        assert!(valid_date_shape("2026-12-30"));
        assert!(!valid_date_shape("2026-2-30"));
    }

    #[test]
    fn calculates_cost_and_propagates_quantity_uncertainty() {
        let (cost, uncertainty) = calculate_cost(-2.5, 0.4, 1250).unwrap();
        assert_eq!(cost, -3125.0);
        assert_eq!(uncertainty, 500.0);
    }

    #[test]
    fn rejects_invalid_or_overflowing_costs() {
        assert!(calculate_cost(f64::NAN, 0.0, 10).is_err());
        assert!(calculate_cost(1.0, -1.0, 10).is_err());
        assert!(calculate_cost(f64::MAX, 0.0, i64::MAX).is_err());
    }
}

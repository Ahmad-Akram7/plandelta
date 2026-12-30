use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct CreateBoqItemRequest {
    pub code: String,
    pub description: String,
    pub unit: String,
}

#[derive(Debug, Serialize)]
pub struct BoqItemResponse {
    pub id: Uuid,
    pub project_id: Uuid,
    pub code: String,
    pub description: String,
    pub unit: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateTakeoffRequest {
    pub units_per_pdf_point: f64,
    pub unit: String,
    pub scale_uncertainty_percent: f64,
    pub assignments: Vec<PathAssignment>,
}

#[derive(Debug, Deserialize)]
pub struct PathAssignment {
    pub page_number: u32,
    pub path_index: usize,
    pub boq_item_id: Uuid,
    pub measurement_kind: String,
}

#[derive(Debug, Serialize)]
pub struct TakeoffResponse {
    pub id: Uuid,
    pub revision_id: Uuid,
    pub units_per_pdf_point: f64,
    pub calibration_unit: String,
    pub scale_uncertainty_percent: f64,
    pub geometry_coverage: String,
    pub lines: Vec<TakeoffLineResponse>,
    pub caveat: &'static str,
}

#[derive(Debug, Serialize)]
pub struct TakeoffLineResponse {
    pub id: Uuid,
    pub boq_item_id: Uuid,
    pub code: String,
    pub description: String,
    pub page_number: u32,
    pub path_index: usize,
    pub measurement_kind: String,
    pub quantity: f64,
    pub uncertainty: f64,
    pub unit: String,
}

#[derive(Debug, Deserialize)]
pub struct QuantityDeltaRequest {
    pub previous_takeoff_id: Uuid,
    pub current_takeoff_id: Uuid,
}

#[derive(Debug, Serialize)]
pub struct QuantityDeltaResponse {
    pub previous_takeoff_id: Uuid,
    pub current_takeoff_id: Uuid,
    pub rows: Vec<QuantityDeltaRow>,
    pub caveat: &'static str,
}

#[derive(Debug, Serialize)]
pub struct QuantityDeltaRow {
    pub boq_item_id: Uuid,
    pub code: String,
    pub description: String,
    pub unit: String,
    pub previous_quantity: Option<f64>,
    pub previous_uncertainty: Option<f64>,
    pub current_quantity: Option<f64>,
    pub current_uncertainty: Option<f64>,
    pub quantity_delta: Option<f64>,
    pub delta_uncertainty: Option<f64>,
    pub status: &'static str,
}

pub fn valid_boq_unit(unit: &str) -> bool {
    matches!(
        unit,
        "mm" | "cm" | "m" | "in" | "ft" | "mm2" | "cm2" | "m2" | "in2" | "ft2"
    )
}

pub fn convert_quantity(value: f64, from: &str, to: &str) -> Result<f64, String> {
    let (from_factor, from_area) = unit_factor(from).ok_or("unsupported source unit")?;
    let (to_factor, to_area) = unit_factor(to).ok_or("unsupported target unit")?;
    if from_area != to_area {
        return Err("BOQ unit dimension does not match the selected measurement".to_owned());
    }
    let converted = value * from_factor / to_factor;
    if !converted.is_finite() {
        return Err("converted quantity exceeds the supported numeric range".to_owned());
    }
    Ok(converted)
}

fn unit_factor(unit: &str) -> Option<(f64, bool)> {
    let (factor, area) = match unit {
        "mm" => (0.001, false),
        "cm" => (0.01, false),
        "m" => (1.0, false),
        "in" => (0.0254, false),
        "ft" => (0.3048, false),
        "mm2" => (0.000001, true),
        "cm2" => (0.0001, true),
        "m2" => (1.0, true),
        "in2" => (0.00064516, true),
        "ft2" => (0.09290304, true),
        _ => return None,
    };
    Some((factor, area))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aggregate {
    pub quantity: f64,
    pub uncertainty: f64,
}

pub type QuantityDeltaEntry = (
    Option<Aggregate>,
    Option<Aggregate>,
    Option<f64>,
    Option<f64>,
    &'static str,
);
pub type QuantityDeltaRows = BTreeMap<Uuid, QuantityDeltaEntry>;

pub fn delta_rows(
    previous: BTreeMap<Uuid, Aggregate>,
    current: BTreeMap<Uuid, Aggregate>,
) -> Result<QuantityDeltaRows, String> {
    let mut ids = previous
        .keys()
        .chain(current.keys())
        .copied()
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();

    ids.into_iter()
        .map(|id| {
            let old = previous.get(&id).copied();
            let new = current.get(&id).copied();
            let (delta, uncertainty, status) = match (old, new) {
                (Some(old), Some(new)) => {
                    let delta = new.quantity - old.quantity;
                    let uncertainty = old.uncertainty + new.uncertainty;
                    if !delta.is_finite() || !uncertainty.is_finite() {
                        return Err("quantity delta exceeds the supported numeric range".to_owned());
                    }
                    (Some(delta), Some(uncertainty), "comparable")
                }
                (None, Some(_)) => (None, None, "missing_previous_mapping"),
                (Some(_), None) => (None, None, "missing_current_mapping"),
                (None, None) => unreachable!(),
            };
            Ok((id, (old, new, delta, uncertainty, status)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_length_and_area_units_without_mixing_dimensions() {
        assert!((convert_quantity(1.0, "m", "cm").unwrap() - 100.0).abs() < 1e-10);
        assert!((convert_quantity(1.0, "m2", "cm2").unwrap() - 10_000.0).abs() < 1e-8);
        assert!(convert_quantity(1.0, "m", "m2").is_err());
        assert!(convert_quantity(1.0, "m2", "ft").is_err());
    }

    #[test]
    fn refuses_overflowing_conversions() {
        assert!(convert_quantity(f64::MAX, "m", "mm").is_err());
    }

    #[test]
    fn missing_revision_mapping_is_not_treated_as_zero() {
        let id = Uuid::new_v4();
        let previous = BTreeMap::new();
        let current = BTreeMap::from([(
            id,
            Aggregate {
                quantity: 12.0,
                uncertainty: 0.2,
            },
        )]);
        let row = delta_rows(previous, current).unwrap().remove(&id).unwrap();
        assert_eq!(row.0, None);
        assert_eq!(row.2, None);
        assert_eq!(row.4, "missing_previous_mapping");
    }

    #[test]
    fn computes_delta_and_conservative_uncertainty() {
        let id = Uuid::new_v4();
        let previous = BTreeMap::from([(
            id,
            Aggregate {
                quantity: 10.0,
                uncertainty: 0.5,
            },
        )]);
        let current = BTreeMap::from([(
            id,
            Aggregate {
                quantity: 8.0,
                uncertainty: 0.25,
            },
        )]);
        let row = delta_rows(previous, current).unwrap().remove(&id).unwrap();
        assert_eq!(row.2, Some(-2.0));
        assert_eq!(row.3, Some(0.75));
        assert_eq!(row.4, "comparable");
    }
}

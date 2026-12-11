//! What is read out of a solved case so that runs can be compared: the same sections, the same
//! sample lines, the same definitions for every case of a study.

use std::path::Path;

use serde_json::{Value, json};
use vortia_core::Vec3;
use vortia_mesh::check;
use vortia_post::{Case, Density, SectionOptions};

use crate::{Result, StudyError};

fn e(x: impl std::fmt::Display) -> StudyError {
    StudyError(x.to_string())
}

/// Points of a profile across a section.
pub const PROFILE_POINTS: usize = 41;
/// Points of the line along the lowest edge of the domain.
pub const AXIS_POINTS: usize = 120;

/// One section across the flow.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub x: f64,
    pub y_lo: f64,
    pub y_hi: f64,
    pub area: f64,
    pub volume_flow: f64,
    pub mean_velocity: f64,
    pub mean_pressure: f64,
}

/// A profile row: height `y`, speed, `Ux`, `Uy`, kinematic pressure.
pub type ProfileRow = [f64; 5];

/// Everything measured on one case.
#[derive(Debug, Clone, PartialEq)]
pub struct Measures {
    pub time: String,
    pub sections: Vec<Section>,
    pub profiles: Vec<Vec<ProfileRow>>,
    /// `x`, speed, kinematic pressure along the lowest edge of the domain.
    pub axis: Vec<[f64; 3]>,
    pub mass_balance_percent: f64,
    pub inflow: f64,
    pub quality: Value,
    /// Per written time: time, mean speed and mean pressure on the monitored section.
    pub monitor: Vec<(f64, f64, f64)>,
    pub monitor_x: f64,
    /// Smallest, mean and largest `y+` over the wall faces (viscous runs only).
    pub y_plus: Option<(f64, f64, f64)>,
}

fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

fn section_at(case: &Case, time: &str, x: f64) -> Result<vortia_post::SectionAnalysis> {
    case.section(
        time,
        &SectionOptions {
            axis: 0,
            direction: 1.0,
            position: x,
            density: Density::Constant(1.0),
            kinematic_pressure: true,
            ..SectionOptions::default()
        },
    )
    .map_err(e)
}

/// Reads `dir` at its latest time. `fractions` place the sections along the domain's length;
/// `monitor` is the fraction whose mean values are followed through the written times.
pub fn measure(dir: &Path, fractions: &[f64], monitor: f64, walls: &[String]) -> Result<Measures> {
    let case = Case::open(dir).map_err(e)?;
    let time = case.latest_time().map_err(e)?;
    let bounds = case.bounds();
    let (lo, hi) = (bounds.min, bounds.max);
    let z = 0.5 * (lo.z + hi.z);

    let report = check::check(case.mesh(), case.geometry());
    let quality = json!({
        "cells": report.n_cells,
        "points": report.n_points,
        "non_orthogonality_max_deg": report.non_orthogonality.as_ref().map(|s| finite(s.max)),
        "non_orthogonality_mean_deg": report.non_orthogonality.as_ref().map(|s| finite(s.mean)),
        "skewness_max": report.skewness.as_ref().map(|s| finite(s.max)),
        "skewness_mean": report.skewness.as_ref().map(|s| finite(s.mean)),
        "cell_volume_min_m3": report.volume.as_ref().map(|s| finite(s.min)),
        "cell_volume_max_m3": report.volume.as_ref().map(|s| finite(s.max)),
        "failed_checks": report.failed_checks(),
    });

    let balance = case.mass_balance(&time).map_err(e)?;

    let mut sections = Vec::new();
    let mut profiles = Vec::new();
    for &f in fractions {
        let x = lo.x + f * (hi.x - lo.x);
        let cut = case
            .slice(Vec3::new(x, 0.0, z), Vec3::new(1.0, 0.0, 0.0))
            .map_err(e)?;
        let ys = cut.iter().flat_map(|p| p.points.iter().map(|q| q.y));
        let y_lo = ys.clone().fold(f64::INFINITY, f64::min);
        let y_hi = ys.fold(f64::NEG_INFINITY, f64::max);
        if !(y_lo.is_finite() && y_hi > y_lo) {
            return Err(StudyError(format!(
                "the section at x = {x} m does not cut the domain"
            )));
        }
        let a = section_at(&case, &time, x)?;
        sections.push(Section {
            x,
            y_lo,
            y_hi,
            area: a.area,
            volume_flow: a.volume_flow,
            mean_velocity: a.mean_normal_velocity,
            mean_pressure: a.mean_pressure,
        });
        // The ends of the line are nudged into the first and last cell.
        let nudge = 0.004 * (y_hi - y_lo);
        let (start, end) = (Vec3::new(x, y_lo + nudge, z), Vec3::new(x, y_hi - nudge, z));
        let (_, u) = case
            .sample_line(&time, "U", start, end, PROFILE_POINTS)
            .map_err(e)?;
        let (_, p) = case
            .sample_line(&time, "p", start, end, PROFILE_POINTS)
            .map_err(e)?;
        let rows = u
            .iter()
            .zip(&p)
            .filter_map(|(u, p)| {
                let (ux, uy) = (*u.value.first()?, *u.value.get(1)?);
                Some([u.point.y, ux.hypot(uy), ux, uy, *p.value.first()?])
            })
            .collect();
        profiles.push(rows);
    }

    let nudge = 0.004 * (hi.y - lo.y);
    let (start, end) = (
        Vec3::new(lo.x + 1e-9, lo.y + nudge, z),
        Vec3::new(hi.x - 1e-9, lo.y + nudge, z),
    );
    let (_, u) = case
        .sample_line(&time, "U", start, end, AXIS_POINTS)
        .map_err(e)?;
    let (_, p) = case
        .sample_line(&time, "p", start, end, AXIS_POINTS)
        .map_err(e)?;
    let axis = u
        .iter()
        .zip(&p)
        .filter_map(|(u, p)| {
            let (ux, uy) = (*u.value.first()?, *u.value.get(1)?);
            Some([u.point.x, ux.hypot(uy), *p.value.first()?])
        })
        .collect();

    let monitor_x = lo.x + monitor * (hi.x - lo.x);
    let mut series = Vec::new();
    for t in case.times().map_err(e)? {
        if t.value <= 0.0 {
            continue;
        }
        if case
            .field_names(&t.name)
            .map_err(e)?
            .iter()
            .any(|n| n == "p")
        {
            let a = section_at(&case, &t.name, monitor_x)?;
            series.push((t.value, a.mean_normal_velocity, a.mean_pressure));
        }
    }

    let mut yp: Vec<f64> = Vec::new();
    for w in walls {
        yp.extend(
            case.wall(&time, w)
                .map_err(e)?
                .y_plus
                .into_iter()
                .filter(|v| v.is_finite()),
        );
    }
    let y_plus = (!yp.is_empty()).then(|| {
        let mn = yp.iter().copied().fold(f64::INFINITY, f64::min);
        let mx = yp.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (mn, yp.iter().sum::<f64>() / yp.len() as f64, mx)
    });

    Ok(Measures {
        time,
        sections,
        profiles,
        axis,
        mass_balance_percent: balance.percent(),
        inflow: balance.inflow(),
        quality,
        monitor: series,
        monitor_x,
        y_plus,
    })
}

/// How steady a monitored series is at its end: the change of its last value from the one before
/// and the spread of its last five values, both relative to the last value. `None` when there are
/// fewer than three values (a direct solution has nothing to settle).
pub fn stability(series: &[f64]) -> Option<(f64, f64)> {
    if series.len() < 3 {
        return None;
    }
    let last = *series.last()?;
    let prev = *series.get(series.len().checked_sub(2)?)?;
    let tail = series.get(series.len().saturating_sub(5)..)?;
    let (mn, mx) = tail
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(*v), b.max(*v))
        });
    let scale = last.abs().max(1e-300);
    Some(((last - prev).abs() / scale, (mx - mn) / scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settled_series_is_stable_and_a_drifting_one_is_not() {
        let settled = stability(&[10.0, 10.5, 10.01, 10.0, 10.0, 10.0]).unwrap();
        assert!(settled.0 < 1e-12 && settled.1 < 0.1);
        let drifting = stability(&[1.0, 2.0, 3.0, 4.0, 5.0]).unwrap();
        assert!(drifting.0 > 0.1);
        assert!(stability(&[1.0, 2.0]).is_none());
        assert!(stability(&[]).is_none());
        let zero = stability(&[0.0, 0.0, 0.0]).unwrap();
        assert!(zero.0.is_finite() && zero.1.is_finite());
    }
}

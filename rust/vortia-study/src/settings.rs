//! The numbers a study is run with, kept in `study-settings.json` beside the drawing.

use serde_json::{Value, json};

use crate::{Result, StudyError};

/// Everything the cases are built from besides the drawing. Lengths in the drawing's millimetres.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Inlet speed, m/s.
    pub speed: f64,
    /// Kinematic viscosity, m²/s (air at 20 °C: 1.5e-5).
    pub viscosity: f64,
    /// Turbulence intensity of the stream, as a fraction (RANS).
    pub intensity: f64,
    /// Cell size along the walls on the base mesh, mm.
    pub cell_size: f64,
    /// Cell size at the inlet, outlet and symmetry edges on the base mesh, mm.
    pub far_cell_size: f64,
    /// Depth of the one cell the 2D flow is run in, mm. It only sets volumes and flow units.
    pub thickness: f64,
    /// Multiplies the drawing's lengths (a drawing with no unit is read as millimetres).
    pub scale: f64,
    /// By how much the fine mesh's cells are smaller than the base mesh's.
    pub refinement: f64,
    /// Sections across the flow, as fractions of the domain's length.
    pub sections: Vec<f64>,
    /// The section whose quantities are watched while the viscous run converges.
    pub monitor: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            speed: 20.0,
            viscosity: 1.5e-5,
            intensity: 0.01,
            cell_size: 25.0,
            far_cell_size: 50.0,
            thickness: 10.0,
            scale: 1.0,
            refinement: 2.0,
            sections: vec![0.1, 0.3, 0.5, 0.7, 0.9],
            monitor: 0.7,
        }
    }
}

fn bad(text: String) -> StudyError {
    StudyError(text)
}

impl Settings {
    /// One number by its name (`cell-size` and `cell_size` are the same).
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        if !value.is_finite() {
            return Err(bad(format!("{name} must be a number, not {value}")));
        }
        match name.replace('-', "_").as_str() {
            "speed" => self.speed = value,
            "viscosity" => self.viscosity = value,
            "intensity" => self.intensity = value,
            "cell_size" => self.cell_size = value,
            "far_cell_size" => self.far_cell_size = value,
            "thickness" => self.thickness = value,
            "scale" => self.scale = value,
            "refinement" => self.refinement = value,
            "monitor" => self.monitor = value,
            _ => {
                return Err(bad(format!(
                    "'{name}' is not a setting; they are speed, viscosity, intensity, cell-size, far-cell-size, thickness, scale, refinement and monitor"
                )));
            }
        }
        self.check()
    }

    /// Refuses what no study can be run with.
    pub fn check(&self) -> Result<()> {
        let positive = |name: &str, v: f64, max: f64| {
            if v.is_finite() && v > 0.0 && v <= max {
                Ok(())
            } else {
                Err(bad(format!(
                    "{name} must be a number above 0 and at most {max}, not {v}"
                )))
            }
        };
        positive("speed", self.speed, 100.0)?;
        positive("viscosity", self.viscosity, 1.0)?;
        positive("cell-size", self.cell_size, 1.0e6)?;
        positive("far-cell-size", self.far_cell_size, 1.0e6)?;
        positive("thickness", self.thickness, 1.0e6)?;
        positive("scale", self.scale, 1.0e6)?;
        if !(self.intensity > 0.0 && self.intensity < 1.0) {
            return Err(bad("intensity must be between 0 and 1 (0.01 is 1 %)".into()));
        }
        if !(self.refinement > 1.0 && self.refinement <= 4.0) {
            return Err(bad(format!(
                "refinement is how many times smaller the fine mesh's cells are: above 1 and at most 4, not {}",
                self.refinement
            )));
        }
        if self.sections.is_empty()
            || self.sections.len() > 12
            || self
                .sections
                .iter()
                .any(|f| !(f.is_finite() && *f > 0.0 && *f < 1.0))
        {
            return Err(bad(
                "sections must be 1 to 12 fractions of the length, each between 0 and 1".into(),
            ));
        }
        if !(self.monitor > 0.0 && self.monitor < 1.0) {
            return Err(bad(
                "monitor must be a fraction of the length between 0 and 1".into(),
            ));
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "speed": self.speed,
            "viscosity": self.viscosity,
            "intensity": self.intensity,
            "cell_size": self.cell_size,
            "far_cell_size": self.far_cell_size,
            "thickness": self.thickness,
            "scale": self.scale,
            "refinement": self.refinement,
            "sections": self.sections,
            "monitor": self.monitor,
        })
    }

    pub fn from_json(text: &str) -> Result<Self> {
        let v: Value = serde_json::from_str(text)
            .map_err(|e| bad(format!("study-settings.json is not valid JSON: {e}")))?;
        let mut s = Self::default();
        let Some(map) = v.as_object() else {
            return Err(bad("study-settings.json must hold an object".into()));
        };
        for (key, value) in map {
            match (key.as_str(), value) {
                ("sections", Value::Array(a)) => {
                    s.sections = a.iter().filter_map(Value::as_f64).collect();
                }
                (_, Value::Number(n)) => s.set(key, n.as_f64().unwrap_or(f64::NAN))?,
                _ => {
                    return Err(bad(format!(
                        "study-settings.json: '{key}' is not a setting"
                    )));
                }
            }
        }
        s.check()?;
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_refuse_nonsense() {
        let s = Settings::default();
        assert_eq!(Settings::from_json(&s.to_json().to_string()).unwrap(), s);
        let mut t = Settings::default();
        assert!(t.set("speed", -1.0).is_err());
        assert!(t.set("speed", f64::NAN).is_err());
        assert!(t.set("speed", 150.0).is_err(), "not incompressible");
        assert!(t.set("refinement", 1.0).is_err());
        assert!(
            t.set("colour", 1.0)
                .unwrap_err()
                .0
                .contains("not a setting")
        );
        assert!(Settings::from_json("[1]").is_err());
        assert!(Settings::from_json("{\"sections\": [2.0]}").is_err());
    }
}

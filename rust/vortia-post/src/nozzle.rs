//! What is asked of a nozzle once it is solved: the profiles across its exit and along its axis,
//! the flow and the thrust through the exit, and how they stand next to the one-dimensional
//! theory and to somebody else's profiles.
//!
//! The case is an axisymmetric wedge about the x axis of a perfect gas (`U`, `p`, `T`, `rho`).
//! The exit is where the wall ends, the throat where it is narrowest; both come from the mesh.
//! Every value is the one of the cell the exit or the axis goes through: nothing is smoothed.

use std::f64::consts::PI;

use vortia_core::Vec3;
use vortia_foamfile::FoamFile;
use vortia_mesh::PatchKind;

use crate::case::{Case, FieldValues};
use crate::error::{PostError, Result};
use crate::section::area_and_centre;

/// J/(kmol K), as the solvers use it.
const GAS_CONSTANT: f64 = 8_314.462_618;
const STANDARD_GRAVITY: f64 = 9.806_65;

/// What to look at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NozzleOptions {
    /// Where the exit is (m); where the wall ends when it is not given.
    pub exit: Option<f64>,
    /// The pressure around the nozzle (Pa) the thrust is worked out against. When it is not
    /// given it is read from the gas around the exit, if the case has any.
    pub ambient: Option<f64>,
}

/// The gas at one place of a profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GasPoint {
    /// The distance to the axis across the exit, or x along the axis (m).
    pub at: f64,
    pub pressure: f64,
    pub temperature: f64,
    pub speed: f64,
    pub mach: f64,
}

impl GasPoint {
    pub fn value(&self, quantity: Quantity) -> f64 {
        match quantity {
            Quantity::Pressure => self.pressure,
            Quantity::Temperature => self.temperature,
            Quantity::Speed => self.speed,
            Quantity::Mach => self.mach,
        }
    }
}

/// What a profile is drawn of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantity {
    Pressure,
    Temperature,
    Speed,
    Mach,
}

impl Quantity {
    pub const ALL: [Self; 4] = [Self::Pressure, Self::Temperature, Self::Speed, Self::Mach];

    /// The word in the names of the files.
    pub fn key(self) -> &'static str {
        match self {
            Self::Pressure => "pressure",
            Self::Temperature => "temperature",
            Self::Speed => "speed",
            Self::Mach => "mach",
        }
    }

    /// The name and the unit, as an axis of a chart carries them.
    pub fn title(self) -> &'static str {
        match self {
            Self::Pressure => "Pressure [Pa]",
            Self::Temperature => "Temperature [K]",
            Self::Speed => "Speed [m/s]",
            Self::Mach => "Mach number",
        }
    }
}

/// The one-dimensional theory for the same walls: a gas without friction that chokes at the
/// throat and goes on expanding to the exit, from the state at the start of the axis.
#[derive(Debug, Clone, PartialEq)]
pub struct IdealNozzle {
    pub total_pressure: f64,
    pub total_temperature: f64,
    pub mass_flow: f64,
    pub exit_pressure: f64,
    pub exit_mach: f64,
    /// Along the axis, from the start of the wall to the exit.
    pub axis: Vec<GasPoint>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NozzleAnalysis {
    pub gamma: f64,
    /// J/(kg K).
    pub gas_constant: f64,
    pub throat_x: f64,
    pub throat_radius: f64,
    pub exit_x: f64,
    pub exit_radius: f64,
    /// Across the exit, from the axis to the wall.
    pub exit: Vec<GasPoint>,
    /// Along the axis, the whole domain.
    pub axis: Vec<GasPoint>,
    /// kg/s of the full nozzle.
    pub mass_flow: f64,
    /// N: what the gas carries through the exit, with no pressure around it.
    pub vacuum_thrust: f64,
    pub ambient: Option<f64>,
    /// N, against `ambient`.
    pub thrust: Option<f64>,
    /// Averages over the area of the exit.
    pub mean_pressure: f64,
    pub mean_temperature: f64,
    pub mean_speed: f64,
    pub mean_mach: f64,
    /// `None` when the gas on the axis leaves below the speed of sound: the theory of a choked
    /// nozzle does not apply.
    pub ideal: Option<IdealNozzle>,
}

impl NozzleAnalysis {
    /// Seconds: the thrust over the weight of the gas spent.
    pub fn specific_impulse(&self, thrust: f64) -> f64 {
        thrust / (self.mass_flow * STANDARD_GRAVITY)
    }
}

/// The fields of one time, checked.
struct Fields {
    u: Vec<Vec3>,
    p: Vec<f64>,
    t: Vec<f64>,
    gamma: f64,
    r: f64,
}

impl Fields {
    fn at(&self, cell: usize, at: f64) -> Result<GasPoint> {
        let (Some(u), Some(&pressure), Some(&temperature)) =
            (self.u.get(cell), self.p.get(cell), self.t.get(cell))
        else {
            return Err(PostError::Invalid(format!(
                "the fields do not cover cell {cell}"
            )));
        };
        let speed = u.norm();
        if !(speed.is_finite()
            && pressure.is_finite()
            && pressure > 0.0
            && temperature.is_finite()
            && temperature > 0.0)
        {
            return Err(PostError::Invalid(format!(
                "cell {cell} has no gas state: pressure {pressure} Pa, temperature {temperature} K"
            )));
        }
        Ok(GasPoint {
            at,
            pressure,
            temperature,
            speed,
            mach: speed / (self.gamma * self.r * temperature).sqrt(),
        })
    }
}

impl Case {
    /// The nozzle of the case at `time`.
    pub fn nozzle(&self, time: &str, options: &NozzleOptions) -> Result<NozzleAnalysis> {
        for (name, value) in [("exit", options.exit), ("ambient", options.ambient)] {
            if value.is_some_and(|v| !v.is_finite() || (name == "ambient" && v < 0.0)) {
                return Err(PostError::Invalid(format!(
                    "the {name} of the nozzle must be a number that makes sense"
                )));
            }
        }
        let angle = self.wedge_angle()?;
        let wall = self.wall_line()?;
        let (Some(&start), Some(&end)) = (wall.first(), wall.last()) else {
            return Err(PostError::Invalid(
                "the case has no wall, so it has no nozzle".into(),
            ));
        };
        let exit_x = options.exit.unwrap_or(end.0);
        if !(exit_x > start.0 && exit_x <= end.0) {
            return Err(PostError::Invalid(format!(
                "the exit must be along the wall, between {} and {} m",
                start.0, end.0
            )));
        }
        let exit_radius = radius_at(&wall, exit_x);
        let (throat_x, throat_radius) = wall
            .iter()
            .copied()
            .filter(|w| w.0 <= exit_x)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or(start);
        if throat_radius <= 1.0e-9 * exit_radius.max(1.0e-30) {
            return Err(PostError::Invalid(
                "the wall reaches the axis: this is a body, not a nozzle".into(),
            ));
        }

        let fields = self.gas_fields(time)?;
        let rho = match self.field(time, "rho") {
            Ok(FieldValues::Scalar(v)) => Some(v),
            _ => None,
        };

        // The cut across the exit. A plane along the faces between two cells cuts both.
        let origin = Vec3::new(exit_x, 0.0, 0.0);
        let mut cuts: Vec<(f64, f64, usize)> = self
            .slice(origin, Vec3::new(1.0, 0.0, 0.0))?
            .iter()
            .filter_map(|polygon| {
                let (area, centre) = area_and_centre(&polygon.points)?;
                Some((centre.y.hypot(centre.z), area, polygon.cell))
            })
            .collect();
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let twin = |a: &(f64, f64, usize), b: &(f64, f64, usize)| {
            (a.0 - b.0).abs() <= 1.0e-9 * a.1.sqrt() && (a.1 - b.1).abs() <= 1.0e-9 * a.1
        };
        let mut exit: Vec<GasPoint> = Vec::new();
        let (mut area, mut mass, mut momentum) = (0.0, 0.0, 0.0);
        let mut mean = [0.0; 4];
        let mut around = None;
        let mut k = 0;
        while let Some(cut) = cuts.get(k) {
            let pair = cuts.get(k + 1).filter(|next| twin(cut, next));
            k += 1 + usize::from(pair.is_some());
            let share = if pair.is_some() { 0.5 } else { 1.0 };
            let mut here: Option<GasPoint> = None;
            for &(radius, a, cell) in std::iter::once(cut).chain(pair) {
                let g = fields.at(cell, radius)?;
                if radius < exit_radius {
                    let density = rho
                        .as_ref()
                        .and_then(|v| v.get(cell).copied())
                        .unwrap_or(g.pressure / (fields.r * g.temperature));
                    let ux = fields.u.get(cell).map_or(0.0, |u| u.x);
                    let a = a * share;
                    area += a;
                    mass += a * density * ux;
                    momentum += a * (density * ux * ux + g.pressure);
                    for (sum, q) in mean.iter_mut().zip(Quantity::ALL) {
                        *sum += a * g.value(q);
                    }
                }
                here = Some(here.map_or(g, |h| GasPoint {
                    at: h.at,
                    pressure: 0.5 * (h.pressure + g.pressure),
                    temperature: 0.5 * (h.temperature + g.temperature),
                    speed: 0.5 * (h.speed + g.speed),
                    mach: 0.5 * (h.mach + g.mach),
                }));
            }
            if let Some(g) = here {
                if g.at < exit_radius {
                    exit.push(g);
                } else {
                    around = Some(g);
                }
            }
        }
        if area <= 0.0 || exit.is_empty() {
            return Err(PostError::Invalid(
                "the exit of the nozzle does not cut the domain; give where it is".into(),
            ));
        }
        // The sides of a wedge are flat, so its section is r² sin(angle) / 2, a hair under an arc's.
        let scale = 2.0 * PI / angle.sin();
        let (mass_flow, vacuum_thrust) = (mass * scale, momentum * scale);
        // The gas furthest from the axis on the plane of the exit is the one around the nozzle.
        let ambient = options.ambient.or(around
            .filter(|g| g.at > 1.5 * exit_radius)
            .map(|g| g.pressure));
        let [p, t, u, m] = mean.map(|v| v / area);

        let axis = self.axis_profile(&fields)?;
        let leaves = axis
            .iter()
            .rfind(|g| g.at <= exit_x)
            .map_or(0.0, |g| g.mach);
        let ideal = match axis.first() {
            Some(first) if leaves > 1.0 => Some(ideal_nozzle(
                &wall,
                (throat_x, throat_radius),
                (exit_x, exit_radius),
                first,
                &fields,
            )),
            _ => None,
        };
        Ok(NozzleAnalysis {
            gamma: fields.gamma,
            gas_constant: fields.r,
            throat_x,
            throat_radius,
            exit_x,
            exit_radius,
            exit,
            axis,
            mass_flow,
            vacuum_thrust,
            ambient,
            thrust: ambient.map(|a| vacuum_thrust - a * area * scale),
            mean_pressure: p,
            mean_temperature: t,
            mean_speed: u,
            mean_mach: m,
            ideal,
        })
    }

    /// `quantity` in every cell, for a map of it.
    pub fn gas_values(&self, time: &str, quantity: Quantity) -> Result<Vec<f64>> {
        let fields = self.gas_fields(time)?;
        (0..self.mesh.n_cells())
            .map(|cell| Ok(fields.at(cell, 0.0)?.value(quantity)))
            .collect()
    }

    /// The angle between the two sides of the wedge about the x axis (radians).
    fn wedge_angle(&self) -> Result<f64> {
        let no = || {
            PostError::Invalid(
                "the nozzle is read from an axisymmetric case: a wedge about the x axis".into(),
            )
        };
        let mut sides = Vec::new();
        for patch in self.mesh.patches() {
            if patch.kind != PatchKind::Wedge {
                continue;
            }
            let normal = patch
                .faces()
                .filter_map(|f| self.geometry.face_areas.get(f))
                .fold(Vec3::default(), |sum, a| sum + *a);
            let length = normal.norm();
            if length <= 0.0 || normal.x.abs() > 1.0e-6 * length {
                return Err(no());
            }
            sides.push(normal * (1.0 / length));
        }
        let [a, b] = sides.as_slice() else {
            return Err(no());
        };
        // The normals point out of the two sides, so they face away from each other.
        let angle = (-(a.dot(*b))).clamp(-1.0, 1.0).acos();
        if !(angle > 1.0e-6 && angle < 0.2) {
            return Err(no());
        }
        Ok(angle)
    }

    /// The wall seen from the axis: the smallest radius at each x where it has a point.
    fn wall_line(&self) -> Result<Vec<(f64, f64)>> {
        let points = self.mesh.points();
        let mut line: Vec<(f64, f64)> = Vec::new();
        for patch in self.mesh.patches() {
            if patch.kind != PatchKind::Wall {
                continue;
            }
            for f in patch.faces() {
                for &i in self.mesh.face(f) {
                    if let Some(p) = points.get(i) {
                        line.push((p.x, p.y.hypot(p.z)));
                    }
                }
            }
        }
        line.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let length = match (line.first(), line.last()) {
            (Some(a), Some(b)) => b.0 - a.0,
            _ => 0.0,
        };
        line.dedup_by(|next, kept| next.0 - kept.0 <= 1.0e-9 * length);
        Ok(line)
    }

    fn gas_fields(&self, time: &str) -> Result<Fields> {
        let scalar = |name: &str| match self.field(time, name)? {
            FieldValues::Scalar(v) => Ok(v),
            FieldValues::Vector(_) => {
                Err(PostError::Invalid(format!("{name} is not a scalar field")))
            }
        };
        let FieldValues::Vector(u) = self.field(time, "U")? else {
            return Err(PostError::Invalid("U is not a vector field".into()));
        };
        let (gamma, r) = self.perfect_gas()?;
        Ok(Fields {
            u,
            p: scalar("p")?,
            t: scalar("T")?,
            gamma,
            r,
        })
    }

    /// `γ` and `R` of the gas of `constant/thermophysicalProperties`.
    fn perfect_gas(&self) -> Result<(f64, f64)> {
        let constant = self.path().join("constant");
        let file = ["thermophysicalProperties", "physicalProperties"]
            .iter()
            .map(|name| constant.join(name))
            .find(|path| path.is_file())
            .ok_or_else(|| {
                PostError::Invalid(
                    "the case has no constant/thermophysicalProperties: its gas is not known"
                        .into(),
                )
            })?;
        let (_, dict) = FoamFile::open(&file)?.dictionary()?;
        let of = |group: &str, key: &str| dict.dict("mixture")?.dict(group)?.scalar(key);
        let (Some(cp), Some(weight)) = (of("thermodynamics", "Cp"), of("specie", "molWeight"))
        else {
            return Err(PostError::Invalid(
                "the nozzle needs a gas with a constant Cp and a molWeight".into(),
            ));
        };
        let r = GAS_CONSTANT / weight;
        let gamma = cp / (cp - r);
        if !(r > 0.0 && r.is_finite() && gamma > 1.0 && gamma.is_finite()) {
            return Err(PostError::Invalid(format!(
                "Cp {cp} and molWeight {weight} are not those of a gas"
            )));
        }
        Ok((gamma, r))
    }

    /// The cells with an edge on the axis, each at the middle of its edge.
    fn axis_profile(&self, fields: &Fields) -> Result<Vec<GasPoint>> {
        let points = self.mesh.points();
        let reach = points.iter().fold(0.0f64, |m, p| m.max(p.y.hypot(p.z)));
        let on_axis = |i: &usize| {
            points
                .get(*i)
                .filter(|p| p.y.hypot(p.z) <= 1.0e-7 * reach)
                .map(|p| p.x)
        };
        let mut axis = Vec::new();
        for (cell, faces) in self.cell_faces.iter().enumerate() {
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            for x in faces
                .iter()
                .flat_map(|&f| self.mesh.face(f))
                .filter_map(on_axis)
            {
                low = low.min(x);
                high = high.max(x);
            }
            if high > low {
                axis.push(fields.at(cell, 0.5 * (low + high))?);
            }
        }
        axis.sort_by(|a, b| a.at.total_cmp(&b.at));
        Ok(axis)
    }
}

/// The radius of the wall at `x`, straight between its points.
fn radius_at(wall: &[(f64, f64)], x: f64) -> f64 {
    let after = wall.partition_point(|w| w.0 < x);
    match (
        after.checked_sub(1).and_then(|i| wall.get(i)),
        wall.get(after),
    ) {
        (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0),
        (Some(w), None) | (None, Some(w)) => w.1,
        (None, None) => 0.0,
    }
}

/// The Mach number of a flow without losses in a section `ratio` times the throat's.
fn mach_of_area(ratio: f64, gamma: f64, supersonic: bool) -> f64 {
    if ratio <= 1.0 {
        return 1.0;
    }
    let of = |m: f64| {
        let g = (gamma + 1.0) / (2.0 * (gamma - 1.0));
        ((2.0 / (gamma + 1.0)) * (1.0 + 0.5 * (gamma - 1.0) * m * m)).powf(g) / m
    };
    let (mut low, mut high) = if supersonic {
        (1.0, 100.0)
    } else {
        (1.0e-9, 1.0)
    };
    for _ in 0..200 {
        let middle = 0.5 * (low + high);
        // The section grows with the Mach number above 1 and falls with it below.
        if (of(middle) < ratio) == supersonic {
            low = middle;
        } else {
            high = middle;
        }
    }
    0.5 * (low + high)
}

fn ideal_nozzle(
    wall: &[(f64, f64)],
    throat: (f64, f64),
    exit: (f64, f64),
    first: &GasPoint,
    fields: &Fields,
) -> IdealNozzle {
    let (gamma, r) = (fields.gamma, fields.r);
    let heat = |m: f64| 1.0 + 0.5 * (gamma - 1.0) * m * m;
    let total_temperature = first.temperature * heat(first.mach);
    let total_pressure = first.pressure * heat(first.mach).powf(gamma / (gamma - 1.0));
    let state = |x: f64, radius: f64| {
        let mach = mach_of_area((radius / throat.1).powi(2), gamma, x > throat.0);
        let temperature = total_temperature / heat(mach);
        GasPoint {
            at: x,
            pressure: total_pressure / heat(mach).powf(gamma / (gamma - 1.0)),
            temperature,
            speed: mach * (gamma * r * temperature).sqrt(),
            mach,
        }
    };
    let leaves = state(exit.0, exit.1);
    let mut axis: Vec<GasPoint> = wall
        .iter()
        .filter(|w| w.0 < exit.0)
        .map(|w| state(w.0, w.1))
        .collect();
    axis.push(leaves);
    let critical = (2.0 / (gamma + 1.0)).powf((gamma + 1.0) / (2.0 * (gamma - 1.0)));
    IdealNozzle {
        total_pressure,
        total_temperature,
        mass_flow: total_pressure
            * PI
            * throat.1.powi(2)
            * (gamma / (r * total_temperature)).sqrt()
            * critical,
        exit_pressure: leaves.pressure,
        exit_mach: leaves.mach,
        axis,
    }
}

/// Where a profile somebody else made runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// Across the exit, by the distance to the axis.
    Exit,
    /// Along the axis, by x.
    Axis,
}

/// A chart saved by Ansys CFD-Post as text.
#[derive(Debug, Clone, PartialEq)]
pub struct Reference {
    pub quantity: Quantity,
    pub line: Line,
    /// `(where, value)`, by where.
    pub points: Vec<(f64, f64)>,
}

/// The largest chart file that is read.
pub const MAX_REFERENCE_BYTES: u64 = 16 * 1024 * 1024;

impl Reference {
    /// Reads the CSV that CFD-Post exports from a chart: a `[Data]` section whose first line
    /// names two columns with their units, one of them `X [ m ]` or `Y [ m ]`. What a file holds
    /// is what its columns say, whatever the file is called.
    pub fn cfd_post(text: &str) -> Result<Self> {
        let bad = |why: &str| PostError::Invalid(format!("this is not a CFD-Post chart: {why}"));
        let mut lines = text
            .lines()
            .map(str::trim)
            .skip_while(|l| !l.eq_ignore_ascii_case("[Data]"))
            .skip(1)
            .filter(|l| !l.is_empty());
        let header = lines
            .next()
            .ok_or_else(|| bad("it has no [Data] section"))?;
        let names: Vec<(String, String)> = header
            .split(',')
            .map(|column| {
                let (name, unit) = column.split_once('[').unwrap_or((column, ""));
                let unit = unit.trim_end_matches([' ', ']']).trim();
                (name.trim().to_lowercase(), unit.to_owned())
            })
            .collect();
        let [a, b] = names.as_slice() else {
            return Err(bad("its data must have two columns"));
        };
        let line_of = |(name, unit): &(String, String)| match (name.as_str(), unit.as_str()) {
            ("x", "m") => Some(Line::Axis),
            ("y", "m") => Some(Line::Exit),
            _ => None,
        };
        let quantity_of = |(name, unit): &(String, String)| match (name.as_str(), unit.as_str()) {
            ("pressure" | "absolute pressure" | "static pressure", "Pa") => {
                Some(Quantity::Pressure)
            }
            ("temperature" | "static temperature", "K") => Some(Quantity::Temperature),
            ("velocity" | "velocity magnitude", "m s^-1" | "m/s") => Some(Quantity::Speed),
            ("mach number" | "mach", "") => Some(Quantity::Mach),
            _ => None,
        };
        let (line, quantity, swapped) =
            match (line_of(a), quantity_of(b), quantity_of(a), line_of(b)) {
                (Some(l), Some(q), _, _) => (l, q, false),
                (_, _, Some(q), Some(l)) => (l, q, true),
                _ => {
                    return Err(bad(&format!(
                        "its columns are '{header}', and one must be X or Y in m and the other a \
                     pressure in Pa, a temperature in K, a velocity in m s^-1 or a Mach number"
                    )));
                }
            };
        let mut points = Vec::new();
        for row in lines.take_while(|l| !l.starts_with('[')) {
            let mut numbers = row.split(',').map(|w| w.trim().parse::<f64>());
            let (Some(Ok(first)), Some(Ok(second)), None) =
                (numbers.next(), numbers.next(), numbers.next())
            else {
                return Err(bad(&format!("'{row}' is not two numbers")));
            };
            if !(first.is_finite() && second.is_finite()) {
                return Err(bad(&format!("'{row}' is not two numbers")));
            }
            points.push(if swapped {
                (second, first)
            } else {
                (first, second)
            });
        }
        if points.is_empty() {
            return Err(bad("it has no data"));
        }
        // A line that starts on the axis may do so a hair past it.
        if line == Line::Exit {
            for p in &mut points {
                p.0 = p.0.abs();
            }
        }
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Self {
            quantity,
            line,
            points,
        })
    }

    /// How far the case is from these points, where the two overlap.
    pub fn against(&self, nozzle: &NozzleAnalysis) -> Option<Difference> {
        let profile = match self.line {
            Line::Exit => &nozzle.exit,
            Line::Axis => &nozzle.axis,
        };
        let end = profile.last()?.at;
        let mut errors: Vec<(f64, f64)> = Vec::new();
        let mut size = 0.0;
        for &(at, reference) in self.points.iter().filter(|p| p.0 <= end) {
            let after = profile.partition_point(|g| g.at < at);
            let value = match (
                after.checked_sub(1).and_then(|i| profile.get(i)),
                profile.get(after),
            ) {
                (Some(a), Some(b)) => {
                    let w = (at - a.at) / (b.at - a.at).max(f64::MIN_POSITIVE);
                    a.value(self.quantity) + w * (b.value(self.quantity) - a.value(self.quantity))
                }
                (Some(g), None) | (None, Some(g)) => g.value(self.quantity),
                (None, None) => return None,
            };
            errors.push((at, (value - reference).abs()));
            size += reference.abs();
        }
        let count = errors.len();
        let size = size / count.max(1) as f64;
        let worst = errors.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))?;
        (size > 0.0).then(|| Difference {
            points: count,
            left_out: self.points.len() - count,
            mean: errors.iter().map(|e| e.1).sum::<f64>() / count as f64 / size,
            worst: worst.1 / size,
            worst_at: worst.0,
        })
    }
}

/// The case against a reference, as fractions of the reference's mean size.
#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    pub points: usize,
    /// Points of the reference beyond the case's last cell, which are not compared.
    pub left_out: usize,
    pub mean: f64,
    pub worst: f64,
    pub worst_at: f64,
}

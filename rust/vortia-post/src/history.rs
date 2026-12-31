//! What a run recorded as it went (`postProcessing/<name>/<start time>/<file>`, as OpenFOAM and
//! Vortia write it) and what each column of it does at the end: its mean, its range and, when it
//! swings, how often, as a frequency and as a Strouhal number.
//!
//! A flow that sheds vortices has no last value to report. Its numbers are averages over whole
//! periods, and they only mean something once the periods repeat, so the report says how much the
//! mean and the amplitude still change between the first and the second half of what it averaged.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::error::{PostError, Result};
use crate::report::csv_text;
use crate::seal::seal;

/// What a saved history report calls itself.
pub const HISTORY_SCHEMA: &str = "vortia.history-report";

/// The largest record read, in bytes, and the most columns it may have.
const MAX_BYTES: u64 = 1 << 30;
const MAX_COLUMNS: usize = 100_000;

/// A swing smaller than this part of the level is not one.
const FLAT: f64 = 1e-6;
/// Nor is one smaller than this part of the record's largest number: it is rounding.
const ROUNDING: f64 = 1e-12;
/// How far past the middle, as part of the range, a signal must go before it can cross back.
const HYSTERESIS: f64 = 0.1;
/// The whole periods needed to give a frequency.
const MIN_PERIODS: usize = 2;
/// The largest change between halves of a history that repeats.
const SETTLED: f64 = 0.01;

/// One record: a time and its values per row, over every restart of the run.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    /// `<name>/<file>` under `postProcessing`.
    pub name: String,
    pub columns: Vec<String>,
    pub times: Vec<f64>,
    /// One list per column.
    pub values: Vec<Vec<f64>>,
    /// The speed and length of the coefficients, from the header.
    pub speed: Option<f64>,
    pub length: Option<f64>,
}

/// What a column does over the part of the history looked at.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnSummary {
    pub column: String,
    /// Averaged over time, over whole periods when there are any.
    pub mean: f64,
    pub min: f64,
    pub max: f64,
    pub last: f64,
    /// Set when the column swings regularly enough to count periods.
    pub swing: Option<Swing>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Swing {
    /// Whole periods counted.
    pub periods: usize,
    /// Periods per second.
    pub frequency: f64,
    /// `f L / U`, when the record has both.
    pub strouhal: Option<f64>,
    /// Half the range of a period, averaged.
    pub amplitude: f64,
    /// How much the mean (as part of the larger of itself and the amplitude) and the amplitude
    /// change from the first half of the periods to the second.
    pub mean_change: f64,
    pub amplitude_change: f64,
}

impl Swing {
    /// Whether the periods repeat to a hundredth.
    pub fn settled(&self) -> bool {
        self.mean_change.abs() <= SETTLED && self.amplitude_change.abs() <= SETTLED
    }
}

/// The summary of a record.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryReport {
    pub label: String,
    pub case: String,
    pub name: String,
    /// The part of the record looked at.
    pub from: f64,
    pub to: f64,
    pub columns: Vec<ColumnSummary>,
}

fn unreadable(path: &Path, e: impl std::fmt::Display) -> PostError {
    PostError::Invalid(format!("cannot read {}: {e}", path.display()))
}

/// The directories of `dir`, by name.
fn directories(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .map_err(|e| unreadable(dir, e))?
        .filter_map(std::result::Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    out.sort();
    Ok(out)
}

/// The records of a case, as `<name>/<file>`.
pub fn histories(case: impl AsRef<Path>) -> Result<Vec<String>> {
    let root = case.as_ref().join("postProcessing");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for (name, dir) in directories(&root)? {
        for (start, dir) in directories(&dir)? {
            if start.parse::<f64>().is_err() {
                continue;
            }
            for entry in std::fs::read_dir(&dir)
                .map_err(|e| unreadable(&dir, e))?
                .filter_map(std::result::Result::ok)
                .filter(|e| e.path().is_file())
            {
                out.push(format!("{name}/{}", entry.file_name().to_string_lossy()));
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// One file's rows.
struct Part {
    columns: Vec<String>,
    rows: Vec<Vec<f64>>,
    speed: Option<f64>,
    length: Option<f64>,
}

fn read_part(path: &Path) -> Result<Part> {
    let size = path.metadata().map_err(|e| unreadable(path, e))?.len();
    if size > MAX_BYTES {
        return Err(unreadable(path, "it is too large"));
    }
    let text = std::fs::read_to_string(path).map_err(|e| unreadable(path, e))?;
    let mut part = Part {
        columns: Vec::new(),
        rows: Vec::new(),
        speed: None,
        length: None,
    };
    for (number, line) in text.lines().enumerate() {
        if let Some(comment) = line.trim_start().strip_prefix('#') {
            let mut words = comment.split_whitespace().filter(|w| *w != ":");
            let first = words.next().unwrap_or_default();
            match first.trim_end_matches(':') {
                "magUInf" => part.speed = words.next().and_then(|w| w.parse().ok()),
                "lRef" => part.length = words.next().and_then(|w| w.parse().ok()),
                "Time" => part.columns = words.map(str::to_owned).collect(),
                _ => {}
            }
            continue;
        }
        let row: std::result::Result<Vec<f64>, _> = line
            .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ','))
            .filter(|w| !w.is_empty())
            .map(str::parse::<f64>)
            .collect();
        let row = row.map_err(|e| unreadable(path, format!("line {}: {e}", number + 1)))?;
        if row.is_empty() {
            continue;
        }
        let width = part.rows.first().map_or(row.len(), Vec::len);
        if row.len() != width || !(2..=MAX_COLUMNS).contains(&width) {
            // A run stopped in the middle of its last line leaves a short one.
            if number + 1 == text.lines().count() && !text.ends_with('\n') {
                break;
            }
            return Err(unreadable(
                path,
                format!("line {} has {} values, not {width}", number + 1, row.len()),
            ));
        }
        part.rows.push(row);
    }
    let n = part.rows.first().map_or(0, |r| r.len().saturating_sub(1));
    if part.columns.len() != n {
        // Probes: a value or a vector for each point.
        part.columns = (0..n).map(|i| format!("{i}")).collect();
        let probes = text.lines().filter(|l| l.starts_with("# Probe ")).count();
        if probes > 0 && n == 3 * probes {
            part.columns = (0..probes)
                .flat_map(|i| ["x", "y", "z"].map(|c| format!("{i}.{c}")))
                .collect();
        }
    }
    Ok(part)
}

impl History {
    /// Reads `<name>` or `<name>/<file>` of a case. The rows of a later start replace those the
    /// run before it had from that time on.
    pub fn read(case: impl AsRef<Path>, name: &str) -> Result<Self> {
        let case = case.as_ref();
        let known = histories(case)?;
        let matching: Vec<&String> = known
            .iter()
            .filter(|k| {
                *k == name
                    || k.strip_prefix(name)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
            .collect();
        let full = match matching.as_slice() {
            [one] => (*one).clone(),
            [] => {
                return Err(PostError::Invalid(if known.is_empty() {
                    "the case has no postProcessing records".to_owned()
                } else {
                    format!("no record '{name}'; there are {}", known.join(", "))
                }));
            }
            // The force before its moment.
            many => many
                .iter()
                .find(|k| k.ends_with("/force.dat"))
                .map(|k| (**k).clone())
                .ok_or_else(|| {
                    let list: Vec<&str> = many.iter().map(|k| k.as_str()).collect();
                    PostError::Invalid(format!("which one: {}", list.join(", ")))
                })?,
        };
        let (function, file) = full.split_once('/').unwrap_or((&full, ""));
        let mut starts: Vec<(f64, PathBuf)> =
            directories(&case.join("postProcessing").join(function))?
                .into_iter()
                .filter_map(|(start, dir)| Some((start.parse().ok()?, dir.join(file))))
                .filter(|(_, p)| p.is_file())
                .collect();
        starts.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut out = Self {
            name: full.clone(),
            columns: Vec::new(),
            times: Vec::new(),
            values: Vec::new(),
            speed: None,
            length: None,
        };
        for (start, path) in starts {
            let part = read_part(&path)?;
            if part.rows.is_empty() {
                continue;
            }
            if out.columns.is_empty() {
                out.values = vec![Vec::new(); part.columns.len()];
            } else if out.columns.len() != part.columns.len() {
                return Err(unreadable(
                    &path,
                    "its columns are not those of the start before",
                ));
            }
            let kept = out.times.partition_point(|t| *t <= start);
            out.times.truncate(kept);
            for v in &mut out.values {
                v.truncate(kept);
            }
            for row in &part.rows {
                let [time, values @ ..] = row.as_slice() else {
                    continue;
                };
                if out.times.last().is_some_and(|t| time <= t) {
                    continue;
                }
                out.times.push(*time);
                for (list, v) in out.values.iter_mut().zip(values) {
                    list.push(*v);
                }
            }
            (out.speed, out.length) = (part.speed, part.length);
            out.columns = part.columns;
        }
        if out.times.is_empty() {
            return Err(PostError::Invalid(format!("the record {full} is empty")));
        }
        Ok(out)
    }

    /// What each column does from the time `from` on; by default over the second half of the
    /// record, which leaves the start-up out.
    pub fn summary(&self, from: Option<f64>) -> Result<HistoryReport> {
        let (first, last) = match (self.times.first(), self.times.last()) {
            (Some(a), Some(b)) => (*a, *b),
            _ => return Err(PostError::Invalid("the record is empty".into())),
        };
        let from = from.unwrap_or(f64::midpoint(first, last));
        let k = self.times.partition_point(|t| *t < from);
        let times = self.times.get(k..).unwrap_or_default();
        let Some(&start) = times.first() else {
            return Err(PostError::Invalid(format!(
                "the record ends at {last}, before {from}"
            )));
        };
        let largest = self
            .values
            .iter()
            .filter_map(|v| v.get(k..))
            .flatten()
            .fold(0.0_f64, |m, v| m.max(v.abs()));
        let columns = self
            .columns
            .iter()
            .zip(&self.values)
            .map(|(name, v)| {
                summary(
                    name,
                    times,
                    v.get(k..).unwrap_or_default(),
                    self.speed.zip(self.length),
                    ROUNDING * largest,
                )
            })
            .collect();
        Ok(HistoryReport {
            label: self.name.clone(),
            case: String::new(),
            name: self.name.clone(),
            from: start,
            to: last,
            columns,
        })
    }

    /// The record as CSV, one row per time.
    pub fn csv(&self) -> String {
        let mut out = String::from("time");
        for c in &self.columns {
            out.push(',');
            out.push_str(&csv_text(c));
        }
        out.push('\n');
        for (i, t) in self.times.iter().enumerate() {
            out.push_str(&t.to_string());
            for v in &self.values {
                out.push(',');
                if let Some(v) = v.get(i) {
                    out.push_str(&v.to_string());
                }
            }
            out.push('\n');
        }
        out
    }
}

/// Smallest and largest.
fn range(v: &[f64]) -> (f64, f64) {
    v.iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| {
            (lo.min(x), hi.max(x))
        })
}

/// The time average between `a` and `b`, with the values joined by lines.
fn mean_between(times: &[f64], v: &[f64], a: f64, b: f64) -> f64 {
    let mut total = 0.0;
    for (t, y) in times.windows(2).zip(v.windows(2)) {
        let ([t0, t1], [y0, y1]) = (t, y) else {
            continue;
        };
        let (lo, hi) = (t0.max(a), t1.min(b));
        if hi > lo {
            let at = |t: f64| y0 + (y1 - y0) * (t - t0) / (t1 - t0);
            total += 0.5 * (at(lo) + at(hi)) * (hi - lo);
        }
    }
    total / (b - a)
}

/// The times `v` goes up through the middle of its range, having been well below it.
fn upward_crossings(times: &[f64], v: &[f64]) -> Vec<f64> {
    let (lo, hi) = range(v);
    let (middle, margin) = (f64::midpoint(lo, hi), HYSTERESIS * (hi - lo));
    let mut out = Vec::new();
    let mut crossing = None;
    let mut below = false;
    for (t, y) in times.windows(2).zip(v.windows(2)) {
        let ([t0, t1], [y0, y1]) = (t, y) else {
            continue;
        };
        below |= *y0 < middle - margin;
        if below && *y0 < middle && *y1 >= middle {
            crossing = Some(t0 + (t1 - t0) * (middle - y0) / (y1 - y0));
        }
        // It counts once the signal is well above.
        if *y1 > middle + margin
            && let Some(t) = crossing.take()
        {
            out.push(t);
            below = false;
        }
    }
    out
}

fn summary(
    column: &str,
    times: &[f64],
    v: &[f64],
    reference: Option<(f64, f64)>,
    rounding: f64,
) -> ColumnSummary {
    let (min, max) = range(v);
    let last = v.last().copied().unwrap_or(f64::NAN);
    let (a, b) = (
        times.first().copied().unwrap_or(0.0),
        times.last().copied().unwrap_or(0.0),
    );
    let mut out = ColumnSummary {
        column: column.to_owned(),
        mean: if b > a {
            mean_between(times, v, a, b)
        } else {
            last
        },
        min,
        max,
        last,
        swing: None,
    };
    // Neither what does not move nor what has no numbers can swing.
    let swings = rounding.max(FLAT * max.abs().max(min.abs()));
    if max - min <= swings || !(max - min).is_finite() {
        return out;
    }
    let crossings = upward_crossings(times, v);
    let periods = crossings.len().saturating_sub(1);
    let (Some(&a), Some(&b)) = (crossings.first(), crossings.last()) else {
        return out;
    };
    if periods < MIN_PERIODS {
        return out;
    }
    // Each period's own mean and half range.
    let each: Vec<(f64, f64)> = crossings
        .windows(2)
        .filter_map(|w| {
            let [a, b] = w else { return None };
            let (i, j) = (
                times.partition_point(|t| t < a),
                times.partition_point(|t| t <= b),
            );
            let (lo, hi) = range(v.get(i..j)?);
            Some((mean_between(times, v, *a, *b), 0.5 * (hi - lo)))
        })
        .collect();
    let average = |part: &[(f64, f64)]| {
        let n = part.len().max(1) as f64;
        let sum = part.iter().fold((0.0, 0.0), |s, x| (s.0 + x.0, s.1 + x.1));
        (sum.0 / n, sum.1 / n)
    };
    let half = each.len() / 2;
    let (early, late) = (
        average(each.get(..half).unwrap_or_default()),
        average(each.get(each.len() - half..).unwrap_or_default()),
    );
    let amplitude = average(&each).1;
    let frequency = periods as f64 / (b - a);
    out.mean = mean_between(times, v, a, b);
    out.swing = Some(Swing {
        periods,
        frequency,
        strouhal: reference
            .filter(|(u, _)| *u > 0.0)
            .map(|(u, l)| frequency * l / u),
        amplitude,
        mean_change: (late.0 - early.0) / out.mean.abs().max(amplitude),
        amplitude_change: (late.1 - early.1) / amplitude,
    });
    out
}

impl HistoryReport {
    /// Every number, keyed as `<column>.<number>` for `vortia compare`.
    pub fn metrics(&self) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        for c in &self.columns {
            let mut add = |key: &str, v: f64| out.push((format!("{}.{key}", c.column), v));
            add("mean", c.mean);
            add("min", c.min);
            add("max", c.max);
            add("last", c.last);
            if let Some(s) = &c.swing {
                add("amplitude", s.amplitude);
                add("frequency", s.frequency);
                if let Some(st) = s.strouhal {
                    add("strouhal", st);
                }
                add("periods", s.periods as f64);
                add("meanChange", s.mean_change);
                add("amplitudeChange", s.amplitude_change);
            }
        }
        out
    }

    /// The report as JSON in the envelope of [`seal`], with its digest.
    pub fn json(&self) -> String {
        let metrics: serde_json::Map<String, serde_json::Value> = self
            .metrics()
            .into_iter()
            .map(|(k, v)| (k, json!(v)))
            .collect();
        seal(
            HISTORY_SCHEMA,
            json!({
                "label": self.label,
                "case": self.case,
                "time": self.to.to_string(),
                "options": { "record": self.name },
                "from": self.from,
                "to": self.to,
                "metrics": metrics,
                "assessment": "averages of what the run recorded; the changes say whether its periods repeat, not whether the mesh or the time step are fine enough",
            }),
        )
    }

    /// The report as CSV, one row per number.
    pub fn csv(&self) -> String {
        let mut out = String::from("label,case,from,to,metric,value\n");
        for (key, value) in self.metrics() {
            out.push_str(&format!(
                "{},{},{},{},{},{value}\n",
                csv_text(&self.label),
                csv_text(&self.case),
                self.from,
                self.to,
                csv_text(&key),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn write(dir: &Path, start: &str, header: &str, rows: impl Iterator<Item = (f64, Vec<f64>)>) {
        let dir = dir.join("postProcessing/coeffs").join(start);
        std::fs::create_dir_all(&dir).unwrap();
        let mut text = header.to_owned();
        for (t, v) in rows {
            let v: Vec<String> = v.iter().map(f64::to_string).collect();
            text.push_str(&format!("{t}\t{}\n", v.join("\t")));
        }
        std::fs::write(dir.join("coefficient.dat"), text).unwrap();
    }

    const HEADER: &str =
        "# Force coefficients\n# magUInf   : 2\n# lRef      : 0.5\n# Time\tCd\tCl\n";

    #[test]
    fn a_wake_gives_its_mean_amplitude_and_strouhal() {
        let tmp = tempfile::tempdir().unwrap();
        // A start-up, and then a lift of 0.7 Hz with a drag twice as fast.
        let row = |i: u32| {
            let t = f64::from(i) * 0.01;
            let grown = 1.0 - (-t).exp();
            let wave = TAU * 0.7 * t;
            (
                t,
                vec![
                    3.0 + 0.05 * grown * (2.0 * wave).sin(),
                    0.8 * grown * wave.sin() + 0.1,
                ],
            )
        };
        write(tmp.path(), "0", HEADER, (1..4000).map(row));
        let r = History::read(tmp.path(), "coeffs")
            .unwrap()
            .summary(None)
            .unwrap();
        assert!((r.from - 20.0).abs() < 0.02, "{}", r.from);
        let [cd, cl] = &r.columns[..] else { panic!() };
        assert!((cd.mean - 3.0).abs() < 1e-5, "{}", cd.mean);
        assert!((cl.mean - 0.1).abs() < 1e-5, "{}", cl.mean);
        let (sd, sl) = (cd.swing.as_ref().unwrap(), cl.swing.as_ref().unwrap());
        assert!((sl.frequency - 0.7).abs() < 1e-5, "{}", sl.frequency);
        assert!((sd.frequency - 1.4).abs() < 1e-4, "{}", sd.frequency);
        // f L / U
        assert!((sl.strouhal.unwrap() - 0.175).abs() < 1e-6);
        assert!((sl.amplitude - 0.8).abs() < 1e-3);
        assert!(sl.settled() && sl.periods == 12);
        // Looked at from the start, it does not repeat yet.
        let r = History::read(tmp.path(), "coeffs/coefficient.dat").unwrap();
        let early = r.summary(Some(0.0)).unwrap();
        assert!(!early.columns[1].swing.as_ref().unwrap().settled());
        assert!(r.summary(Some(50.0)).is_err());
        // Its report can be compared with another's.
        let sealed = crate::Sealed::open(&early.json()).unwrap();
        assert!(sealed.metric("Cl.strouhal").is_some());
    }

    #[test]
    fn what_does_not_swing_has_no_frequency() {
        let tmp = tempfile::tempdir().unwrap();
        // One settles; the other two have a ripple of rounding, on a level or alone.
        let row = |i: u32| {
            let t = f64::from(i) * 0.1;
            (
                t,
                vec![
                    2.0 - (-t).exp(),
                    5.0 + 1e-9 * (7.0 * t).sin(),
                    1e-18 * (7.0 * t).sin(),
                ],
            )
        };
        write(tmp.path(), "0", HEADER, (0..200).map(row));
        let r = History::read(tmp.path(), "coeffs")
            .unwrap()
            .summary(None)
            .unwrap();
        assert!(r.columns.iter().all(|c| c.swing.is_none()), "{r:?}");
        assert!((r.columns[0].last - 2.0).abs() < 1e-3);
    }

    #[test]
    fn a_later_start_replaces_what_came_after_it() {
        let tmp = tempfile::tempdir().unwrap();
        let rows =
            |from: u32, to: u32, v: f64| (from..=to).map(move |i| (f64::from(i), vec![v, v]));
        write(tmp.path(), "0", HEADER, rows(1, 12, 1.0));
        // As text 10 comes before 9.
        write(tmp.path(), "10", HEADER, rows(11, 14, 3.0));
        write(tmp.path(), "9", HEADER, rows(10, 13, 2.0));
        let h = History::read(tmp.path(), "coeffs").unwrap();
        assert_eq!(h.times, (1..=14).map(f64::from).collect::<Vec<_>>());
        assert_eq!(h.values[0][8..], [1.0, 2.0, 3.0, 3.0, 3.0, 3.0]);
        assert!(h.csv().starts_with("time,\"Cd\",\"Cl\"\n1,1,1\n"));
    }

    #[test]
    fn probes_of_a_vector_are_read_by_component() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("postProcessing/points/0");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("U"),
            "# Probe 0 (0 0 0)\n# Probe 1 (1 0 0)\n# Time\n1\t(1 2 3)\t(4 5 6)\n2\t(1 2 3)\t(4",
        )
        .unwrap();
        let h = History::read(tmp.path(), "points").unwrap();
        assert_eq!(h.columns, ["0.x", "0.y", "0.z", "1.x", "1.y", "1.z"]);
        // The line the run was stopped in is left out.
        assert_eq!(h.times, [1.0]);
        assert_eq!(h.values[4], [5.0]);
        std::fs::write(dir.join("p"), "1 2\n2 oops\n").unwrap();
        assert!(History::read(tmp.path(), "points").is_err(), "two of them");
        let e = History::read(tmp.path(), "points/p").unwrap_err();
        assert!(e.to_string().contains("line 2"), "{e}");
        let e = History::read(tmp.path(), "nose").unwrap_err();
        assert!(e.to_string().contains("points/U"), "{e}");
    }
}

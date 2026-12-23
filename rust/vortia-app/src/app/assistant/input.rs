// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading what the model wrote in a tool call. Everything here is untrusted: a wrong value is an
//! error that says what is allowed, which the model reads and corrects.

use serde_json::Value;
use vortia_sketch::{Entity, Sketch};

/// A millimetre in metres.
pub(super) const MM: f64 = 1e-3;

pub(super) fn text<'a>(input: &'a Value, key: &str) -> Result<&'a str, String> {
    maybe_text(input, key)?.ok_or_else(|| format!("\"{key}\" is missing"))
}

pub(super) fn maybe_text<'a>(input: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("\"{key}\" must be text")),
    }
}

pub(super) fn maybe_number(input: &Value, key: &str) -> Result<Option<f64>, String> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite())
            .map(Some)
            .ok_or_else(|| format!("\"{key}\" must be a number")),
    }
}

pub(super) fn number(input: &Value, key: &str) -> Result<f64, String> {
    maybe_number(input, key)?.ok_or_else(|| format!("\"{key}\" is missing"))
}

/// A length given in millimetres, in metres.
pub(super) fn maybe_mm(input: &Value, key: &str) -> Result<Option<f64>, String> {
    match maybe_number(input, key)? {
        Some(v) if v <= 0.0 => Err(format!("\"{key}\" must be above zero")),
        other => Ok(other.map(|v| v * MM)),
    }
}

pub(super) fn flag(input: &Value, key: &str, default: bool) -> Result<bool, String> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| format!("\"{key}\" must be true or false")),
    }
}

/// Exactly `N` numbers.
pub(super) fn numbers<const N: usize>(value: &Value, what: &str) -> Result<[f64; N], String> {
    let wrong = || format!("{what} must be a list of {N} numbers");
    let list: Vec<f64> = value
        .as_array()
        .ok_or_else(wrong)?
        .iter()
        .map(|v| v.as_f64().filter(|n| n.is_finite()))
        .collect::<Option<_>>()
        .ok_or_else(wrong)?;
    <[f64; N]>::try_from(list).map_err(|_| wrong())
}

pub(super) fn maybe_numbers<const N: usize>(
    input: &Value,
    key: &str,
) -> Result<Option<[f64; N]>, String> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => numbers(v, &format!("\"{key}\"")).map(Some),
    }
}

/// The list under `key`, empty when it is left out.
pub(super) fn list<'a>(input: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(format!("\"{key}\" must be a list")),
    }
}

/// The entries of the object under `key`, none when it is left out.
pub(super) fn entries<'a>(
    input: &'a Value,
    key: &str,
) -> Result<Vec<(&'a String, &'a Value)>, String> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(map)) => Ok(map.iter().collect()),
        Some(_) => Err(format!("\"{key}\" must be an object")),
    }
}

/// Puts one more entry in the answer of a tool.
pub(super) fn add(out: &mut Value, key: &str, value: Value) {
    if let Some(map) = out.as_object_mut() {
        map.insert(key.to_owned(), value);
    }
}

/// The start of a text, cut at a character.
pub(super) fn head(text: &str, most: usize) -> &str {
    text.char_indices()
        .nth(most)
        .map_or(text, |(at, _)| text.get(..at).unwrap_or(text))
}

/// The outline and the holes of a call as a sketch in millimetres, or `None` when it has no
/// `outline`. Each vertex names the edge that leaves it.
pub(super) fn sketch(input: &Value) -> Result<Option<Sketch>, String> {
    let outline = list(input, "outline")?;
    if outline.is_empty() {
        return Ok(None);
    }
    let mut sketch = Sketch::default();
    ring(&mut sketch, outline, "wall", "outline")?;
    for (i, hole) in list(input, "holes")?.iter().enumerate() {
        let what = format!("hole {}", i + 1);
        let name = maybe_text(hole, "name")?.unwrap_or("hole");
        if hole.get("outline").is_some() {
            ring(&mut sketch, list(hole, "outline")?, name, &what)?;
        } else {
            circle(&mut sketch, hole, name, &what)?;
        }
    }
    sketch.validate().map_err(|e| e.to_string())?;
    // A region that does not close or crosses itself is said here and not by the mesher.
    crate::drawn_plate::loops(&sketch)?;
    Ok(Some(sketch))
}

fn circle(sketch: &mut Sketch, hole: &Value, name: &str, what: &str) -> Result<(), String> {
    let centre: [f64; 2] = maybe_numbers(hole, "centre")?
        .ok_or_else(|| format!("{what} needs \"centre\" and \"radius\", or an \"outline\""))?;
    let radius = number(hole, "radius")?;
    if radius <= 0.0 {
        return Err(format!("the radius of {what} must be above zero"));
    }
    let [x, y] = centre;
    let (center, rim) = (sketch.point(x, y), sketch.point(x + radius, y));
    sketch.entities.push(Entity::Circle { center, rim });
    sketch.name(sketch.entities.len() - 1, name);
    Ok(())
}

/// A closed chain of lines and arcs.
fn ring(sketch: &mut Sketch, vertices: &[Value], name: &str, what: &str) -> Result<(), String> {
    if vertices.len() < 2 {
        return Err(format!("the {what} needs at least two vertices"));
    }
    if vertices.len() > vortia_sketch::MAX_ENTITIES {
        return Err(format!(
            "the {what} has {} vertices and a drawing takes {}",
            vertices.len(),
            vortia_sketch::MAX_ENTITIES
        ));
    }
    let mut at: Vec<[f64; 2]> = Vec::with_capacity(vertices.len());
    for (i, v) in vertices.iter().enumerate() {
        // A bare [x, y] is a vertex whose edge has the default name.
        let point = if v.is_array() { Some(v) } else { v.get("at") };
        let point = point.ok_or_else(|| format!("vertex {} of the {what} needs \"at\"", i + 1))?;
        at.push(numbers(point, &format!("vertex {} of the {what}", i + 1))?);
    }
    let ids: Vec<usize> = at.iter().map(|[x, y]| sketch.point(*x, *y)).collect();
    let next = |i: usize| (i + 1) % vertices.len();
    for (i, v) in vertices.iter().enumerate() {
        let (Some(&a), Some(&b)) = (ids.get(i), ids.get(next(i))) else {
            continue;
        };
        let (Some(from), Some(to)) = (at.get(i), at.get(next(i))) else {
            continue;
        };
        let entity = match maybe_numbers::<2>(v, "centre")? {
            None => sketch.line(a, b),
            Some([cx, cy]) => {
                let (r, s) = (
                    (from[0] - cx).hypot(from[1] - cy),
                    (to[0] - cx).hypot(to[1] - cy),
                );
                if (r - s).abs() > 1e-3 * r.max(s) {
                    return Err(format!(
                        "the arc from vertex {} of the {what} has its ends at {r:.4} and {s:.4} mm \
                         from the centre: they must be as far from it as each other",
                        i + 1
                    ));
                }
                let center = sketch.point(cx, cy);
                if flag(v, "clockwise", false)? {
                    sketch.arc(b, a, center)
                } else {
                    sketch.arc(a, b, center)
                }
            }
        };
        sketch.name(entity, maybe_text(v, "name")?.unwrap_or(name));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_outline_with_an_arc_and_a_hole_is_a_closed_region_with_its_names() {
        let input = json!({
            "outline": [
                {"at": [0, 0], "name": "bottom"},
                {"at": [100, 0], "name": "nose", "centre": [100, 25]},
                {"at": [100, 50], "name": "top"},
                {"at": [0, 50], "name": "left"},
            ],
            "holes": [{"centre": [40, 25], "radius": 8, "name": "bolt"}],
        });
        let sketch = sketch(&input).unwrap().unwrap();
        let loops = crate::drawn_plate::loops(&sketch).unwrap();
        assert_eq!(loops.len(), 2);
        assert_eq!(
            crate::drawn_plate::names(&loops),
            ["bottom", "nose", "top", "left", "bolt"]
        );
        // The arc bulges to the right: 25 mm past the end of the straight part.
        let [_, _, x1, _] = crate::drawn_plate::bounds(&loops).unwrap();
        assert!((x1 - 0.125).abs() < 1e-3, "{x1}");
    }

    #[test]
    fn what_cannot_be_an_outline_says_why() {
        for (input, words) in [
            (json!({"outline": [[0, 0]]}), "two vertices"),
            (
                json!({"outline": [[0, 0], [1, 0], {"name": "a"}]}),
                "needs \"at\"",
            ),
            (json!({"outline": [[0, 0], [1, "b"], [1, 1]]}), "2 numbers"),
            (
                json!({"outline": [{"at": [0, 0], "centre": [5, 1]}, [8, 0], [4, 9]]}),
                "as far from it",
            ),
            (
                json!({"outline": [[0, 0], [9, 0], [9, 9]], "holes": [{"radius": 1}]}),
                "needs \"centre\"",
            ),
            (
                json!({"outline": [{"at": [0, 0], "name": "no spaces"}, [9, 0], [9, 9]]}),
                "letters, digits",
            ),
        ] {
            let message = sketch(&input).unwrap_err();
            assert!(message.contains(words), "{input}: {message}");
        }
        assert_eq!(sketch(&json!({})).unwrap(), None);
    }
}

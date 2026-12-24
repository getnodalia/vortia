// SPDX-License-Identifier: GPL-3.0-or-later
//! What can be typed on the command line of the sketch editor: the name of a tool, a point as
//! `x,y`, one relative to the last as `@dx,dy` or `@length<angle`, or a number on its own.

use crate::region_editor::Tool;

/// A line of the command line, read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Use(Tool),
    /// A point of the drawing, in millimetres.
    Point(f64, f64),
    /// A number on its own: a length, a radius or a count, as the tool in use takes it.
    Number(f64),
    Undo,
    Redo,
    Fit,
    /// An empty line: stop what the tool is doing.
    Finish,
}

/// The names each tool answers to, in English and in Spanish, short ones first.
const NAMES: [(Tool, &[&str]); 30] = [
    (Tool::Select, &["s", "select", "seleccionar"]),
    (Tool::Lasso, &["lasso", "lazo"]),
    (Tool::CenterRectangle, &["rc", "rectcenter", "rectcentro"]),
    (Tool::Rectangle3, &["r3", "rect3"]),
    (Tool::TangentArc, &["at", "tangentarc", "arcotangente"]),
    (Tool::Break, &["br", "break", "partir"]),
    (Tool::Measure, &["di", "dist", "measure", "medir"]),
    (Tool::Translate, &["m", "move", "mover"]),
    (Tool::Copy, &["co", "copy", "copiar"]),
    (Tool::Rotate, &["ro", "rotate", "girar"]),
    (Tool::Scale, &["sc", "scale", "escala"]),
    (Tool::Mirror, &["mi", "mirror", "simetria", "simetría"]),
    (Tool::Array, &["ar", "array", "matriz"]),
    (Tool::Polar, &["polar", "circular"]),
    (Tool::Offset, &["o", "offset", "desfase", "equidistancia"]),
    (Tool::Arc3, &["a3", "arc3", "arco3"]),
    (Tool::Circle3, &["c3", "circle3", "circulo3", "círculo3"]),
    (Tool::Line, &["l", "line", "linea", "línea"]),
    (Tool::Arc, &["a", "arc", "arco"]),
    (
        Tool::Rectangle,
        &["r", "rec", "rectangle", "rectangulo", "rectángulo"],
    ),
    (Tool::Circle, &["c", "circle", "circulo", "círculo"]),
    (Tool::Slot, &["slot", "ranura"]),
    (Tool::Polygon, &["pol", "polygon", "poligono", "polígono"]),
    (Tool::Fillet, &["f", "fillet", "empalme", "redondeo"]),
    (Tool::Chamfer, &["cha", "chamfer", "chaflan", "chaflán"]),
    (Tool::Trim, &["tr", "trim", "recortar"]),
    (Tool::Extend, &["ex", "extend", "alargar"]),
    (
        Tool::Dimension,
        &["d", "dim", "dimension", "cota", "acotar"],
    ),
    (Tool::Constrain, &["con", "constrain", "restringir"]),
    (Tool::Delete, &["e", "erase", "delete", "borrar"]),
];

fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Reads `text`. `last` is the point relative coordinates are measured from.
pub fn read(text: &str, last: Option<(f64, f64)>) -> Option<Command> {
    let text = text.trim().to_lowercase();
    if text.is_empty() {
        return Some(Command::Finish);
    }
    match text.as_str() {
        "u" | "undo" | "deshacer" => return Some(Command::Undo),
        "redo" | "rehacer" => return Some(Command::Redo),
        "fit" | "z" | "zoom" | "encuadrar" => return Some(Command::Fit),
        _ => {}
    }
    if let Some((tool, _)) = NAMES.iter().find(|(_, n)| n.contains(&text.as_str())) {
        return Some(Command::Use(*tool));
    }
    let (relative, rest) = match text.strip_prefix('@') {
        Some(rest) => (true, rest),
        None => (false, text.as_str()),
    };
    let from = if relative {
        Some(last.unwrap_or((0.0, 0.0)))
    } else {
        None
    };
    if let Some((length, angle)) = rest.split_once('<') {
        // A length at an angle is always from the last point, with or without the `@`.
        let (length, angle) = (number(length)?, number(angle)?.to_radians());
        let (x, y) = last.unwrap_or((0.0, 0.0));
        return Some(Command::Point(
            x + length * angle.cos(),
            y + length * angle.sin(),
        ));
    }
    let parts: Vec<&str> = rest
        .split([',', ';', ' '])
        .filter(|p| !p.is_empty())
        .collect();
    match parts.as_slice() {
        [n] if !relative => number(n).map(Command::Number),
        [x, y] => {
            let (x, y) = (number(x)?, number(y)?);
            let (ox, oy) = from.unwrap_or((0.0, 0.0));
            Some(Command::Point(ox + x, oy + y))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_answer_to_their_names_in_both_languages() {
        assert_eq!(read("L", None), Some(Command::Use(Tool::Line)));
        assert_eq!(read("recortar", None), Some(Command::Use(Tool::Trim)));
        assert_eq!(read(" Círculo ", None), Some(Command::Use(Tool::Circle)));
        assert_eq!(read("", None), Some(Command::Finish));
        assert_eq!(read("nonsense", None), None);
    }

    #[test]
    fn points_are_absolute_relative_or_polar() {
        let last = Some((10.0, 20.0));
        assert_eq!(read("5,6", last), Some(Command::Point(5.0, 6.0)));
        assert_eq!(read("5 6", None), Some(Command::Point(5.0, 6.0)));
        assert_eq!(read("@5,-6", last), Some(Command::Point(15.0, 14.0)));
        let Some(Command::Point(x, y)) = read("@10<90", last) else {
            panic!("not a point");
        };
        assert!((x - 10.0).abs() < 1e-9 && (y - 30.0).abs() < 1e-9);
        assert_eq!(read("25", last), Some(Command::Number(25.0)));
        assert_eq!(read("1,2,3", last), None);
    }
}

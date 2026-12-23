// SPDX-License-Identifier: GPL-3.0-or-later
//! A picture of the work: the page or the case on screen, without the chat, as the person sees it.

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{ColorImage, Context, Rect};
use nodalia_assistant::{Image, ToolOutput};
use serde_json::{Value, json};

use super::input::{maybe_number, maybe_text, number, numbers, text};
use super::{key_of, paint_soon, study};
use crate::app::{Screen, Tab, VortiaApp};
use crate::{solids, stress};

/// The frames drawn before the picture, for what was just shown to be laid out and painted.
const SETTLE: u32 = 4;
/// The longest side of the picture given to the model.
const LONGEST: u32 = 1568;
const PATIENCE: Duration = Duration::from_secs(30);

/// A picture on its way.
pub(super) struct Shot {
    key: String,
    asked: Instant,
    frames: u32,
    /// What the window looks like, and the part of it with the work, once asked for.
    rx: Option<Receiver<std::sync::Arc<ColorImage>>>,
    image: Option<Result<std::sync::Arc<ColorImage>, String>>,
    /// Whether the choices over the mesh were shut for the picture, which they cover in part.
    shut: bool,
}

/// The viewer of the case on screen.
fn viewer(app: &mut VortiaApp) -> Option<&mut crate::viewer::Viewer> {
    match &mut app.screen {
        Screen::Case(case) if !app.home && case.tab == Tab::Mesh => match &mut case.viewer {
            Some(Ok(viewer)) => Some(viewer),
            _ => None,
        },
        _ => None,
    }
}

/// Shows what was asked for, waits for it to be drawn and takes the picture. True when there is
/// one, or an error to give.
pub(super) fn ready(app: &mut VortiaApp, ctx: &Context, input: &Value) -> bool {
    let key = key_of("view", input);
    if app.assistant_rt.shot.as_ref().is_none_or(|s| s.key != key) {
        let shown = show(app, input);
        app.assistant_rt.shot = Some(Shot {
            key,
            asked: Instant::now(),
            frames: 0,
            rx: None,
            image: shown.err().map(Err),
            shut: false,
        });
    }
    let drawn = study::settled(app, ctx) && case_drawn(app);
    let shut = drawn && viewer(app).is_some_and(|v| v.open_legend(false));
    let Some(shot) = &mut app.assistant_rt.shot else {
        return true;
    };
    shot.shut |= shut;
    if shot.image.is_none()
        && let Some(rx) = &shot.rx
        && let Ok(image) = rx.try_recv()
    {
        shot.image = Some(Ok(image));
    }
    if shot.image.is_none() && shot.asked.elapsed() > PATIENCE {
        shot.image = Some(Err("the window did not draw in time: try again".to_owned()));
    }
    if shot.image.is_some() {
        if shot.shut {
            shot.shut = false;
            viewer(app).map(|v| v.open_legend(true));
        }
        return true;
    }
    if drawn {
        shot.frames += 1;
    }
    if shot.frames == SETTLE && shot.rx.is_none() {
        let (tx, rx) = channel();
        let wake = ctx.clone();
        ctx.request_screenshot(move |image| {
            let _ = tx.send(image);
            paint_soon(&wake);
        });
        shot.rx = Some(rx);
    }
    paint_soon(ctx);
    false
}

/// Whether the mesh of the case, when that is what is on screen, has been read and coloured.
fn case_drawn(app: &VortiaApp) -> bool {
    let Screen::Case(case) = &app.screen else {
        return true;
    };
    if app.home || case.tab != Tab::Mesh {
        return true;
    }
    match &case.viewer {
        None => false,
        Some(Err(_)) => true,
        Some(Ok(viewer)) => !viewer.reading(),
    }
}

/// Puts on screen the diagram, the field or the cut that was asked for.
fn show(app: &mut VortiaApp, input: &Value) -> Result<(), String> {
    let diagram = maybe_text(input, "diagram")?;
    let field = maybe_text(input, "field")?;
    let page = app.structures.is_some()
        || app.heat.is_some()
        || app.stress.is_some()
        || app.solids.is_some();
    let at_home = app.home && page;
    if let Some(diagram) = diagram {
        if app.structures.is_none() {
            return Err("a \"diagram\" is of a structure, and there is none on screen".to_owned());
        }
        const DIAGRAMS: [&str; 10] = [
            "loads",
            "axial",
            "shear",
            "moment",
            "deflection",
            "modes",
            "buckling",
            "seismic",
            "torque",
            "momenty",
        ];
        if !DIAGRAMS.contains(&diagram) {
            return Err(format!("\"diagram\" is one of {}", DIAGRAMS.join(", ")));
        }
        app.home = true;
        app.show_structures_view(diagram);
        return Ok(());
    }
    if at_home {
        return match field {
            None => Ok(()),
            Some(name) => page_field(app, name),
        };
    }
    let Screen::Case(case) = &mut app.screen else {
        return Ok(());
    };
    app.home = false;
    let slice = match input.get("slice").filter(|s| !s.is_null()) {
        None => None,
        Some(s) => {
            let axis = match text(s, "axis")? {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                _ => return Err("the \"axis\" of a slice is x, y or z".to_owned()),
            };
            let at = maybe_number(s, "at")?.unwrap_or(0.5).clamp(0.0, 1.0);
            Some((axis, at as f32))
        }
    };
    let near = match input.get("near").filter(|n| !n.is_null()) {
        None => None,
        Some(n) => {
            let at = numbers::<3>(n.get("at").unwrap_or(&Value::Null), "\"at\"")?;
            let across = number(n, "across")?;
            if across <= 0.0 {
                return Err("\"across\" is a length in metres, more than 0".to_owned());
            }
            Some((at.map(|v| v as f32), across as f32))
        }
    };
    case.tab = match maybe_text(input, "tab")? {
        _ if field.is_some() || slice.is_some() || near.is_some() => Tab::Mesh,
        Some("run") => Tab::Run,
        Some("mesh") => Tab::Mesh,
        Some("results") => Tab::Results,
        None => return Ok(()),
        Some(_) => return Err("\"tab\" is run, mesh or results".to_owned()),
    };
    if let Some(name) = field {
        let there = case.summary.as_ref().map(|s| s.fields.as_slice());
        if there.is_some_and(|f| !f.iter().any(|f| f == name)) {
            return Err(format!(
                "there is no field \"{name}\"; there are {}",
                there.unwrap_or_default().join(", ")
            ));
        }
    }
    match &mut case.viewer {
        Some(Ok(viewer)) => {
            if field.is_some() {
                viewer.colour_by(field, None);
            }
            if let Some((axis, at)) = slice {
                viewer.show_slice(axis, at);
            }
            if let Some((at, across)) = near {
                viewer.look_near(at, across);
            }
        }
        _ => {
            case.viewer = None;
            if field.is_some() {
                case.first_field = field.map(str::to_owned);
            }
            case.first_slice = slice;
            case.first_near = near;
        }
    }
    Ok(())
}

fn page_field(app: &mut VortiaApp, name: &str) -> Result<(), String> {
    let same = |title: &str| title.eq_ignore_ascii_case(name.trim());
    if let Some(page) = &mut app.stress {
        let all = stress::Field::ALL;
        page.field = all.into_iter().find(|f| same(f.title())).ok_or_else(|| {
            let names: Vec<&str> = all.iter().map(|f| f.title()).collect();
            format!("\"field\" is one of {}", names.join(", "))
        })?;
        return Ok(());
    }
    if let Some(page) = &mut app.solids {
        let all = solids::Field::ALL;
        page.field = all.into_iter().find(|f| same(f.title())).ok_or_else(|| {
            let names: Vec<&str> = all.iter().map(|f| f.title()).collect();
            format!("\"field\" is one of {}", names.join(", "))
        })?;
        return Ok(());
    }
    Err("this page has one picture: leave \"field\" out".to_owned())
}

/// The picture [`ready`] took.
pub(super) fn picture(app: &mut VortiaApp, input: &Value) -> Result<ToolOutput, String> {
    let shot = app
        .assistant_rt
        .shot
        .take()
        .filter(|s| s.key == key_of("view", input))
        .ok_or("there is no picture: the window has to be open to take one")?;
    let image = shot.image.ok_or("the picture was not taken")??;
    let points = app.assistant_rt.content;
    let png = png(&image, points, app.assistant_rt.scale)?;
    Ok(ToolOutput {
        value: json!({"picture": "what is on screen, without the chat"}),
        images: vec![Image::png(&png)],
    })
}

/// The part of the window at `points` as a PNG no larger than the model takes.
fn png(window: &ColorImage, points: Rect, scale: f32) -> Result<Vec<u8>, String> {
    let [width, height] = window.size.map(|n| u32::try_from(n).unwrap_or(0));
    let mut rgb = Vec::with_capacity(window.pixels.len().saturating_mul(3));
    for p in &window.pixels {
        rgb.extend_from_slice(&[p.r(), p.g(), p.b()]);
    }
    let full = image::RgbImage::from_raw(width, height, rgb).ok_or("the picture is broken")?;
    let px = |v: f32, most: u32| (v * scale).round().clamp(0.0, most as f32) as u32;
    let (x0, y0) = (px(points.left(), width), px(points.top(), height));
    let (x1, y1) = (px(points.right(), width), px(points.bottom(), height));
    let part = if x1 > x0 + 1 && y1 > y0 + 1 {
        image::imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image()
    } else {
        full
    };
    let long = part.width().max(part.height());
    let part = if long > LONGEST {
        let to = |n: u32| (u64::from(n) * u64::from(LONGEST) / u64::from(long)).max(1) as u32;
        let (w, h) = (to(part.width()), to(part.height()));
        image::imageops::resize(&part, w, h, image::imageops::FilterType::Triangle)
    } else {
        part
    };
    let mut out = std::io::Cursor::new(Vec::new());
    part.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Color32, pos2};

    #[test]
    fn the_picture_is_the_work_and_fits_what_the_model_takes() {
        let window = ColorImage::filled([4000, 2000], Color32::RED);
        let work = Rect::from_min_max(pos2(0.0, 40.0), pos2(1600.0, 1000.0));
        let out = image::load_from_memory(&png(&window, work, 2.0).unwrap()).unwrap();
        assert_eq!((out.width(), out.height()), (1568, 940));
        // A rectangle that is not known yet is the whole window.
        let out = image::load_from_memory(&png(&window, Rect::NOTHING, 1.0).unwrap()).unwrap();
        assert_eq!((out.width(), out.height()), (1568, 784));
    }
}

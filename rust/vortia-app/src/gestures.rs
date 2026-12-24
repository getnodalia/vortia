// SPDX-License-Identifier: GPL-3.0-or-later
//! What a trackpad or a mouse asks of a view: two fingers slide it, a pinch zooms it, and the
//! notches of a mouse wheel zoom it too.

use eframe::egui::{self, Event, MouseWheelSource, MouseWheelUnit, Vec2};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};

/// How far a drag turns a view and how much a notch zooms, in percent of the normal, and whether
/// the wheel zooms the other way round, set from the Preferences.
static ORBIT: AtomicU16 = AtomicU16::new(100);
static ZOOM: AtomicU16 = AtomicU16::new(100);
static INVERT: AtomicBool = AtomicBool::new(false);

/// Makes every view turn and zoom at these speeds (percent) from now on.
pub fn configure(orbit: u16, zoom: u16, invert_wheel: bool) {
    ORBIT.store(orbit, Ordering::Relaxed);
    ZOOM.store(zoom, Ordering::Relaxed);
    INVERT.store(invert_wheel, Ordering::Relaxed);
}

/// How many times the normal turn a drag gives a 3-D view.
pub fn orbit_speed() -> f32 {
    f32::from(ORBIT.load(Ordering::Relaxed)) / 100.0
}

/// How much a scroll of `points` of mouse wheel magnifies a view.
fn wheel_zoom(points: f32, notch: f32, percent: u16, invert: bool) -> f32 {
    let way = if invert { -1.0 } else { 1.0 };
    (points * notch * way * f32::from(percent) / 100.0).exp()
}

/// What the wheel or the trackpad did over a view this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gesture {
    /// How far to slide the view, in points, as a drag would.
    pub pan: Vec2,
    /// How much to magnify it: above 1 comes closer.
    pub zoom: f32,
}

/// Reads the gesture and takes the scroll, so the page under the view stays put. Call it only
/// while the pointer is over the view. `notch` is how much a point of mouse wheel magnifies.
pub fn read(ui: &mut egui::Ui, notch: f32) -> Gesture {
    let id = egui::Id::unique("vortia_scroll_from_trackpad");
    // The platform says which it is; where it does not, a trackpad scrolls in points and a mouse
    // wheel in lines. The delta is smoothed over later
    // frames, which carry no event, so the last kind seen is kept.
    let seen = ui.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            Event::MouseWheel { unit, source, .. } => Some(match source {
                MouseWheelSource::Trackpad | MouseWheelSource::Momentum => true,
                MouseWheelSource::Wheel => false,
                _ => *unit == MouseWheelUnit::Point,
            }),
            _ => None,
        })
    });
    let trackpad = ui.data_mut(|d| {
        if let Some(seen) = seen {
            d.insert_temp(id, seen);
        }
        d.get_temp::<bool>(id).unwrap_or(false)
    });
    let (scroll, pinch) = ui.input_mut(|i| {
        let scroll = i.smooth_scroll_delta;
        i.smooth_scroll_delta = Vec2::ZERO;
        (scroll, i.zoom_delta())
    });
    if trackpad {
        Gesture {
            pan: scroll,
            zoom: pinch,
        }
    } else {
        Gesture {
            pan: Vec2::ZERO,
            zoom: pinch
                * wheel_zoom(
                    scroll.y,
                    notch,
                    ZOOM.load(Ordering::Relaxed),
                    INVERT.load(Ordering::Relaxed),
                ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gesture(events: Vec<Event>) -> Gesture {
        let ctx = egui::Context::default();
        let mut got = None;
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| got = Some(read(ui, 0.003)));
        out.textures_delta.clear();
        got.unwrap()
    }

    fn wheel(unit: MouseWheelUnit) -> Event {
        Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, 40.0),
            phase: egui::TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn the_wheel_zooms_faster_and_the_other_way_round_when_asked() {
        let normal = wheel_zoom(40.0, 0.002, 100, false);
        assert!(normal > 1.0 && wheel_zoom(40.0, 0.002, 200, false) > normal);
        assert!((wheel_zoom(40.0, 0.002, 100, true) * normal - 1.0).abs() < 1e-6);
    }

    #[test]
    fn two_fingers_slide_and_a_wheel_or_a_pinch_zooms() {
        let slide = gesture(vec![wheel(MouseWheelUnit::Point)]);
        assert!(slide.pan.y > 0.0 && (slide.zoom - 1.0).abs() < 1e-6);
        let notch = gesture(vec![wheel(MouseWheelUnit::Line)]);
        assert!(notch.pan == Vec2::ZERO && notch.zoom > 1.0);
        let pinch = gesture(vec![Event::Zoom(1.5)]);
        assert!((pinch.zoom - 1.5).abs() < 1e-6);
    }
}

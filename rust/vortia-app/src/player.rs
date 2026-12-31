// SPDX-License-Identifier: GPL-3.0-or-later
//! The player every module with a time axis shares: play and pause, one frame back and forward,
//! a slider over the frames, a speed, and a loop. The heat page plays a transient run, the case
//! viewer plays the times a solver wrote, and the modes of a structure play their swing, all with
//! the same bar and the same keys (space, left and right), so a person learns it once.
//!
//! [`Player`] is the clock and holds no widgets, so it is tested without a window; [`bar`] draws
//! it.

use crate::i18n::tr;
use eframe::egui::{self, Key, Sense, Vec2};
use nodalia_theme::{Palette, for_egui, icons, slider::Capsule};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// The speeds on offer, as a multiple of the normal one.
pub const SPEEDS: [f32; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
/// How they read in the speed menu.
pub const SPEED_NAMES: [&str; 5] = ["¼×", "½×", "1×", "2×", "4×"];
/// Where in [`SPEEDS`] a player starts: the normal speed.
pub const NORMAL: usize = 2;
/// Where in [`SPEEDS`] a swinging motion starts: twice the normal speed.
const SWING_SPEED: usize = 3;
/// How long a whole run takes to play at the normal speed, in seconds.
pub const RUN_SECONDS: f32 = 6.0;
/// A long frame (a window dragged, a stall) is played as this much time, so playback never leaps.
const LONGEST_FRAME: f32 = 0.1;

/// How a run's player starts, set from the Preferences.
static START_LOOPING: AtomicBool = AtomicBool::new(false);
static START_SPEED: AtomicU8 = AtomicU8::new(NORMAL as u8);

/// Makes the runs opened from now on start with this loop and speed (an index into [`SPEEDS`]).
pub fn configure(looping: bool, speed: u8) {
    START_LOOPING.store(looping, Ordering::Relaxed);
    START_SPEED.store(speed, Ordering::Relaxed);
}

/// Where a run is, whether it is playing, how fast, and whether it starts over.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    /// The frame on show.
    pub frame: usize,
    pub playing: bool,
    /// Whether the end leads back to the start rather than stopping.
    pub looping: bool,
    /// An index into [`SPEEDS`].
    speed: usize,
    /// The part of a frame the clock has run on and not yet shown.
    carry: f32,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            frame: 0,
            playing: false,
            looping: false,
            speed: NORMAL,
            carry: 0.0,
        }
    }
}

impl Player {
    /// The player of a run just opened, as the Preferences ask for it.
    pub fn preferred() -> Self {
        Self::starting(
            START_LOOPING.load(Ordering::Relaxed),
            START_SPEED.load(Ordering::Relaxed),
        )
    }

    fn starting(looping: bool, speed: u8) -> Self {
        let mut player = Self {
            looping,
            ..Self::default()
        };
        player.set_speed(usize::from(speed));
        player
    }

    /// A player that starts over at the end: for a motion that is a cycle, like a mode.
    pub fn cycling() -> Self {
        Self {
            looping: true,
            ..Self::default()
        }
    }

    /// A player for a motion that repeats (a mode's swing): playing, looping, a little quicker.
    pub fn swinging() -> Self {
        Self {
            playing: true,
            speed: SWING_SPEED,
            ..Self::cycling()
        }
    }

    /// The speed as a multiple of the normal one.
    pub fn speed(&self) -> f32 {
        SPEEDS.get(self.speed).copied().unwrap_or(1.0)
    }

    /// Takes the speed from its place in [`SPEEDS`]; a place past the end is the fastest.
    pub fn set_speed(&mut self, index: usize) {
        self.speed = index.min(SPEEDS.len() - 1);
    }

    /// Keeps the frame inside a run of `frames` frames, for when the run changed under it.
    pub fn clamp(&mut self, frames: usize) {
        self.frame = self.frame.min(frames.saturating_sub(1));
        if frames < 2 {
            self.playing = false;
        }
    }

    /// Runs the clock on by `dt` seconds over `frames` frames; true when the frame moved. The whole
    /// run lasts [`RUN_SECONDS`] at the normal speed, however many frames it has.
    pub fn tick(&mut self, dt: f32, frames: usize) -> bool {
        self.advance(dt, frames, usize::MAX)
    }

    /// Like [`Player::tick`] for frames that have to be read before they can be shown: the clock
    /// waits while the next one is not `ready`, and never moves on by more than one frame, so a
    /// slow read slows the playback down and does not skip what it has not shown.
    pub fn tick_loaded(&mut self, dt: f32, frames: usize, ready: bool) -> bool {
        if self.playing && !ready {
            return false;
        }
        self.advance(dt, frames, 1)
    }

    fn advance(&mut self, dt: f32, frames: usize, most: usize) -> bool {
        if !self.playing {
            return false;
        }
        if frames < 2 {
            self.playing = false;
            return false;
        }
        let dt = if dt.is_finite() {
            dt.clamp(0.0, LONGEST_FRAME)
        } else {
            0.0
        };
        self.carry += frames as f32 * dt * self.speed() / RUN_SECONDS;
        let whole = self.carry.floor().max(0.0);
        self.carry -= whole;
        let steps = (whole as usize).min(most);
        let before = self.frame;
        let last = frames - 1;
        let target = self.frame.saturating_add(steps);
        if target > last {
            if self.looping {
                self.frame = target % frames;
            } else {
                self.frame = last;
                self.playing = false;
            }
        } else {
            self.frame = target;
            if target == last && !self.looping {
                self.playing = false;
            }
        }
        before != self.frame
    }

    /// Moves `by` frames and stops: back from the start wraps to the end if it loops, and stays
    /// at the start if it does not (and the same at the other end).
    pub fn step(&mut self, frames: usize, by: isize) {
        self.playing = false;
        self.carry = 0.0;
        if frames == 0 {
            self.frame = 0;
            return;
        }
        let at = self.frame.min(frames - 1) as isize;
        let target = at.saturating_add(by);
        let count = frames as isize;
        self.frame = if self.looping {
            target.rem_euclid(count) as usize
        } else {
            target.clamp(0, count - 1) as usize
        };
    }

    /// Plays, or pauses; at the end of a run that does not loop, play starts it over.
    pub fn toggle(&mut self, frames: usize) {
        if self.playing {
            self.playing = false;
        } else if frames > 1 {
            if self.frame + 1 >= frames && !self.looping {
                self.frame = 0;
            }
            self.carry = 0.0;
            self.playing = true;
        }
    }

    /// Back to the first frame, stopped.
    pub fn rewind(&mut self) {
        self.frame = 0;
        self.carry = 0.0;
        self.playing = false;
    }
}

/// How tall the bar is when it takes one row.
pub const HEIGHT: f32 = 30.0;
const BUTTON: f32 = HEIGHT;
/// The height of the scrubber.
const CAPSULE: f32 = 22.0;

/// One round icon button of the bar.
fn icon_button(
    ui: &mut egui::Ui,
    p: &Palette,
    name: &str,
    on: bool,
    accent: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(BUTTON), Sense::click());
    let painter = ui.painter();
    let ink = if accent {
        for_egui::color(p.text_on_accent)
    } else if on {
        for_egui::color(p.accent_default)
    } else {
        for_egui::color(p.text_secondary)
    };
    let fill = if accent {
        Some(for_egui::color(p.accent_default))
    } else if on {
        Some(for_egui::color(p.accent_default).gamma_multiply(0.18))
    } else if response.hovered() {
        Some(for_egui::color(p.text_secondary).gamma_multiply(0.14))
    } else {
        None
    };
    if let Some(fill) = fill {
        painter.circle_filled(rect.center(), BUTTON / 2.0, fill);
    }
    if let Some(icon) = icons::get(name) {
        icons::suite::paint_color_tool(painter, rect.shrink(8.0), icon, ink, ink);
    }
    response
}

/// Below this width the bar breaks over several rows.
const COMPACT_BELOW: f32 = 430.0;

/// One frame back, play or pause, one frame forward.
fn transport(ui: &mut egui::Ui, p: &Palette, player: &mut Player, frames: usize) {
    if icon_button(ui, p, "skip-previous", false, false).clicked() {
        player.step(frames, -1);
    }
    let name = if player.playing { "pause" } else { "play" };
    if icon_button(ui, p, name, false, true).clicked() {
        player.toggle(frames);
    }
    if icon_button(ui, p, "skip-next", false, false).clicked() {
        player.step(frames, 1);
    }
}

/// The scrubber over the frames, `width` points long: NDL's capsule, filled up to the frame shown.
fn slider(ui: &mut egui::Ui, player: &mut Player, frames: usize, width: f32) {
    let last = frames.saturating_sub(1);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width.max(60.0), BUTTON), Sense::click_and_drag());
    let reach = rect.shrink2(Vec2::new(Capsule::overhang(CAPSULE), 0.0));
    if frames > 1
        && (response.dragged() || response.clicked() || response.drag_started())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let at = ((pos.x - reach.left()) / reach.width().max(1.0)).clamp(0.0, 1.0);
        let frame = (at * last as f32).round() as usize;
        if frame != player.frame {
            player.frame = frame.min(last);
        }
        player.playing = false;
        player.carry = 0.0;
    }
    let part = if last == 0 {
        0.0
    } else {
        player.frame.min(last) as f32 / last as f32
    };
    Capsule::new(reach, part)
        .height(CAPSULE)
        .paint(ui, &response);
}

/// The speed and the loop.
fn options(ui: &mut egui::Ui, p: &Palette, player: &mut Player) {
    let mut speed = player.speed;
    egui::ComboBox::from_id_salt("player-speed")
        .width(58.0)
        .selected_text(SPEED_NAMES.get(speed).copied().unwrap_or("1×"))
        .show_ui(ui, |ui| {
            for (i, name) in SPEED_NAMES.iter().enumerate() {
                ui.selectable_value(&mut speed, i, *name);
            }
        });
    player.set_speed(speed);
    let repeat = if player.looping {
        tr("Loop")
    } else {
        tr("Once")
    };
    if icon_button(ui, p, "repeat", player.looping, false)
        .on_hover_text(repeat)
        .clicked()
    {
        player.looping = !player.looping;
    }
}

/// Draws the bar over a run of `frames` frames and reads what the person does with it: the
/// buttons, the slider, and the keys (space plays and pauses, left and right step) unless a text
/// field has the keyboard. `label` is what the moment on show is called ("3.5 min", "Mode 1…").
/// Returns true when the person moved the frame.
pub fn bar(
    ui: &mut egui::Ui,
    p: &Palette,
    player: &mut Player,
    frames: usize,
    label: &str,
) -> bool {
    let before = player.frame;
    keys(ui, player, frames);
    // A narrow panel (the case viewer's) gets the slider on a row of its own.
    let compact = ui.available_width() < COMPACT_BELOW;
    if compact {
        ui.horizontal(|ui| {
            transport(ui, p, player, frames);
            ui.add_space(4.0);
            options(ui, p, player);
        });
        ui.horizontal(|ui| {
            let width = ui.available_width();
            slider(ui, player, frames, width);
        });
        ui.label(
            egui::RichText::new(label)
                .monospace()
                .color(for_egui::color(p.text_secondary)),
        );
    } else {
        one_row(ui, p, player, frames, label);
    }
    player.frame != before
}

/// The same controls on one row however narrow it is: the slider gives way first, then the label.
pub fn strip(ui: &mut egui::Ui, p: &Palette, player: &mut Player, frames: usize, label: &str) {
    keys(ui, player, frames);
    let label = if ui.available_width() < 380.0 {
        ""
    } else {
        label
    };
    one_row(ui, p, player, frames, label);
}

fn one_row(ui: &mut egui::Ui, p: &Palette, player: &mut Player, frames: usize, label: &str) {
    ui.horizontal(|ui| {
        transport(ui, p, player, frames);
        ui.add_space(4.0);
        let beside = match (label.is_empty(), ui.available_width() < 400.0) {
            (true, _) => 124.0,
            (false, true) => 200.0,
            (false, false) => 250.0,
        };
        let width = (ui.available_width() - beside).max(40.0);
        slider(ui, player, frames, width);
        options(ui, p, player);
        if !label.is_empty() {
            ui.label(
                egui::RichText::new(label)
                    .monospace()
                    .color(for_egui::color(p.text_secondary)),
            );
        }
    });
}

/// Keeps the player inside the run, moving while it plays, and answering its keys.
fn keys(ui: &egui::Ui, player: &mut Player, frames: usize) {
    player.clamp(frames);
    if player.playing {
        ui.ctx().request_repaint();
    }
    if !ui.ctx().egui_wants_keyboard_input() {
        let (space, left, right) = ui.input(|i| {
            (
                i.key_pressed(Key::Space),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
            )
        });
        if space {
            player.toggle(frames);
        }
        if left {
            player.step(frames, -1);
        }
        if right {
            player.step(frames, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_starts_with_the_loop_and_the_speed_asked_for() {
        let p = Player::starting(true, 4);
        assert!(p.looping && !p.playing);
        assert_eq!(p.speed(), 4.0);
        // A place past the end is the fastest, never a panic.
        assert_eq!(Player::starting(false, 200).speed(), 4.0);
    }

    fn playing(frames_at: usize) -> Player {
        Player {
            frame: frames_at,
            playing: true,
            ..Player::default()
        }
    }

    #[test]
    fn a_run_takes_six_seconds_at_normal_speed_whatever_its_length() {
        for frames in [11, 61, 240] {
            let mut p = playing(0);
            let mut seconds = 0.0;
            while p.playing && seconds < 30.0 {
                p.tick(0.016, frames);
                seconds += 0.016;
            }
            assert!(!p.playing, "{frames} frames never ended");
            assert_eq!(p.frame, frames - 1);
            // The last frame is reached when the clock gets to it, one frame short of the whole.
            let expected = RUN_SECONDS * (frames - 1) as f32 / frames as f32;
            assert!((seconds - expected).abs() < 0.3, "{frames}: {seconds}");
        }
    }

    #[test]
    fn a_faster_speed_plays_the_run_in_less_time() {
        let mut normal = playing(0);
        let mut fast = playing(0);
        fast.set_speed(4);
        let (mut a, mut b) = (0, 0);
        while normal.playing {
            normal.tick(0.016, 100);
            a += 1;
        }
        while fast.playing {
            fast.tick(0.016, 100);
            b += 1;
        }
        assert!(b * 3 < a, "{b} vs {a}");
    }

    #[test]
    fn at_the_end_it_stops_or_starts_over_as_asked() {
        let mut once = playing(8);
        for _ in 0..20 {
            once.tick(0.1, 10);
        }
        assert_eq!((once.frame, once.playing), (9, false));
        let mut again = Player::cycling();
        again.playing = true;
        again.frame = 9;
        for _ in 0..20 {
            again.tick(0.1, 10);
        }
        assert!(again.playing);
        assert!(again.frame < 10);
    }

    #[test]
    fn playing_from_the_end_starts_over_and_pausing_keeps_the_place() {
        let mut p = Player {
            frame: 9,
            ..Player::default()
        };
        p.toggle(10);
        assert!(p.playing);
        assert_eq!(p.frame, 0);
        p.frame = 4;
        p.toggle(10);
        assert!(!p.playing);
        assert_eq!(p.frame, 4);
        // A run of one frame has nothing to play.
        let mut one = Player::default();
        one.toggle(1);
        assert!(!one.playing);
    }

    #[test]
    fn stepping_stops_the_playback_and_wraps_only_when_it_loops() {
        let mut p = playing(0);
        p.step(5, -1);
        assert_eq!((p.frame, p.playing), (0, false));
        p.step(5, 3);
        assert_eq!(p.frame, 3);
        p.step(5, 9);
        assert_eq!(p.frame, 4);
        let mut c = Player::cycling();
        c.step(5, -1);
        assert_eq!(c.frame, 4);
        c.step(5, 1);
        assert_eq!(c.frame, 0);
    }

    #[test]
    fn a_clock_that_waits_for_a_read_does_not_skip_frames() {
        let mut p = playing(2);
        assert!(!p.tick_loaded(0.1, 50, false));
        assert_eq!(p.frame, 2);
        // A long frame with the next one ready still moves on by one at most.
        p.set_speed(4);
        for _ in 0..5 {
            let before = p.frame;
            p.tick_loaded(0.1, 50, true);
            assert!(p.frame <= before + 1);
        }
    }

    #[test]
    fn nonsense_never_panics_or_leaps() {
        let mut p = playing(3);
        for dt in [f32::NAN, f32::INFINITY, -1.0, 1e9] {
            p.playing = true;
            p.tick(dt, 20);
            assert!(p.frame < 20);
        }
        p.playing = true;
        p.tick(0.1, 0);
        assert!(!p.playing);
        p.frame = 99;
        p.clamp(4);
        assert_eq!(p.frame, 3);
        p.clamp(0);
        assert_eq!(p.frame, 0);
        p.step(0, 5);
        assert_eq!(p.frame, 0);
        p.set_speed(usize::MAX);
        assert_eq!(p.speed(), 4.0);
        p.step(3, isize::MAX);
        assert_eq!(p.frame, 2);
        let mut c = Player::cycling();
        c.step(3, isize::MIN);
        assert!(c.frame < 3);
    }

    #[test]
    fn rewinding_stops_at_the_first_frame() {
        let mut p = playing(7);
        p.rewind();
        assert_eq!((p.frame, p.playing), (0, false));
    }

    #[test]
    fn every_icon_of_the_bar_is_in_the_set() {
        for name in ["skip-previous", "skip-next", "play", "pause", "repeat"] {
            assert!(icons::get(name).is_some(), "{name} is not in the NDL icons");
        }
    }
}

//! The part of a sound that a view shows over its width.

use eframe::egui::{
    Align2, FontId, Painter, Pos2, Rangef, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2,
};
use ns_core::DEFAULT_SAMPLE_RATE;
use rust_i18n::t;

use crate::{format::clock, theme::Colors};

/// Height of the time scale under a view.
pub const SCALE_HEIGHT: f32 = 14.0;
/// Least room for a time on the scale.
const LABEL_WIDTH: f32 = 50.0;

/// Width of each of the two buttons at the right of the scale.
const BUTTON_WIDTH: f32 = 20.0;

/// Turns of the mouse wheel meant for a view.
#[derive(Debug, Clone, Copy)]
pub struct Wheel {
    pub zoom: f32,
    pub scroll: Vec2,
}

/// What is shown, in frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub start: f64,
    pub length: f64,
}

impl Span {
    pub fn whole(frames: usize) -> Self {
        Self {
            start: 0.0,
            length: frames as f64,
        }
    }

    /// The same, within a sound of `frames`.
    pub fn within(self, frames: usize) -> Self {
        let length = self.length.min(frames as f64);
        Self {
            start: self.start.clamp(0.0, frames as f64 - length),
            length,
        }
    }

    /// Shows `factor` times less, but at least `shortest` frames. What is at
    /// `fraction` of the width stays there.
    pub fn zoomed(self, factor: f64, fraction: f64, shortest: f64, frames: usize) -> Self {
        let least = shortest.min(frames as f64);
        let length = (self.length / factor).clamp(least, frames as f64);
        Self {
            start: self.start + (self.length - length) * fraction,
            length,
        }
        .within(frames)
    }

    /// Moves by a part of the width.
    pub fn scrolled(self, widths: f64, frames: usize) -> Self {
        Self {
            start: self.start + self.length * widths,
            ..self
        }
        .within(frames)
    }

    pub fn contains(self, frame: f64) -> bool {
        (self.start..=self.start + self.length).contains(&frame)
    }

    /// Turns the page when playback goes from `last`, which was shown, to `now`,
    /// which is not.
    pub fn following(self, last: f64, now: f64, frames: usize) -> Self {
        if !self.contains(last) || self.contains(now) {
            return self;
        }
        Self {
            start: now - self.length * 0.1,
            ..self
        }
        .within(frames)
    }

    pub fn x(self, width: Rangef, frame: f64) -> f32 {
        width.min + width.span() * ((frame - self.start) / self.length) as f32
    }

    /// The frame shown at `x`, or the nearest one shown.
    pub fn frame(self, width: Rangef, x: f32) -> f64 {
        self.start + self.length * self.fraction(width, x)
    }

    pub fn fraction(self, width: Rangef, x: f32) -> f64 {
        f64::from(((x - width.min) / width.span()).clamp(0.0, 1.0))
    }
}

/// Seconds between two times of the scale, for `span` seconds over `width`.
fn step(span: f64, width: f32) -> f64 {
    const STEPS: [f64; 19] = [
        0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0,
        600.0, 900.0, 1800.0, 3600.0,
    ];
    let least = span * f64::from(LABEL_WIDTH / width);
    let known = STEPS.into_iter().find(|&step| step >= least);
    known.unwrap_or_else(|| (least / 3600.0).ceil() * 3600.0)
}

/// The buttons that show more or less of the sound, over `view`. Returns how many
/// times less to show, if one is clicked.
pub fn buttons(
    ui: &Ui,
    view: &Response,
    span: Span,
    shortest: f64,
    frames: usize,
    colors: Colors,
) -> Option<f64> {
    let whole = frames as f64;
    let mut chosen = None;
    let corner = view.rect.right_bottom();
    for (place, text, enabled, factor, hint) in [
        (2.0, "−", span.length < whole, 0.5, t!("view.zoom_out")),
        (
            1.0,
            "+",
            span.length > shortest.min(whole),
            2.0,
            t!("view.zoom_in"),
        ),
    ] {
        let left_top = corner - vec2(place * BUTTON_WIDTH, SCALE_HEIGHT);
        // The line under the times stays visible.
        let rect = Rect::from_min_size(left_top, vec2(BUTTON_WIDTH, SCALE_HEIGHT - 2.0));
        let button = ui.interact(rect, view.id.with(text), Sense::click());
        let color = match (enabled, button.hovered()) {
            (false, _) => colors.grid,
            (true, false) => colors.text,
            (true, true) => colors.signal,
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::monospace(14.0),
            color,
        );
        if button.on_hover_text(hint).clicked() && enabled {
            chosen = Some(factor);
        }
    }
    chosen
}

/// Draws the times shown, and which part of the sound it is.
pub fn scale(painter: &Painter, rect: Rect, span: Span, frames: usize, colors: Colors) {
    let rate = f64::from(DEFAULT_SAMPLE_RATE);
    let step = step(span.length / rate, rect.width());
    let decimals = match step {
        s if s < 0.1 => 2,
        s if s < 1.0 => 1,
        _ => 0,
    };
    let first = (span.start / rate / step - 1e-6).ceil() as u64;
    for index in first.. {
        let time = index as f64 * step;
        let x = span.x(rect.x_range(), time * rate);
        // Written after its mark: the last one may lack room.
        if x > rect.right() - LABEL_WIDTH * 0.7 - 2.0 * BUTTON_WIDTH {
            break;
        }
        let top = pos2(x, rect.top());
        let mark = Stroke::new(1.0, colors.weak_text);
        painter.line_segment([top, pos2(x, rect.top() + 4.0)], mark);
        painter.text(
            pos2(x + 2.0, rect.top() + 1.0),
            Align2::LEFT_TOP,
            clock(time, decimals),
            FontId::monospace(9.0),
            colors.weak_text,
        );
    }
    if span.length < frames as f64 {
        let whole = Span::whole(frames);
        let end =
            |frame: f64| -> Pos2 { pos2(whole.x(rect.x_range(), frame), rect.bottom() - 1.0) };
        let (from, to) = (end(span.start), end(span.start + span.length));
        // Still seen in a very long sound.
        let to = pos2(to.x.max(from.x + 3.0), to.y);
        painter.line_segment([from, to], Stroke::new(2.0, colors.signal));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zooms_under_the_mouse_and_stays_in_the_sound() {
        let whole = Span::whole(1000);
        let zoomed = whole.zoomed(2.0, 0.25, 10.0, 1000);
        assert_eq!((zoomed.start, zoomed.length), (125.0, 500.0));
        // The frame under the mouse did not move.
        let width = Rangef::new(0.0, 100.0);
        assert_eq!(whole.frame(width, 25.0), zoomed.frame(width, 25.0));
        assert_eq!(zoomed.x(width, 250.0), 25.0);
        assert_eq!(whole.zoomed(1e9, 1.0, 10.0, 1000).length, 10.0);
        assert_eq!(whole.zoomed(1e9, 1.0, 10.0, 4).length, 4.0);
        assert_eq!(zoomed.zoomed(0.1, 0.9, 10.0, 1000), whole);
        assert_eq!(zoomed.scrolled(-9.0, 1000).start, 0.0);
        assert_eq!(zoomed.scrolled(9.0, 1000).start, 500.0);
        // The sound got shorter.
        assert_eq!(zoomed.scrolled(9.0, 1000).within(600).start, 100.0);
        assert_eq!(zoomed.within(300), Span::whole(300));
    }

    #[test]
    fn follows_playback_only_when_it_was_shown() {
        let span = Span {
            start: 100.0,
            length: 100.0,
        };
        assert_eq!(span.following(150.0, 160.0, 1000), span);
        assert_eq!(span.following(199.0, 201.0, 1000).start, 191.0);
        // Back to the start of a repeated part.
        assert_eq!(span.following(199.0, 20.0, 1000).start, 10.0);
        // The user looks elsewhere.
        assert_eq!(span.following(300.0, 301.0, 1000), span);
    }

    #[test]
    fn the_scale_has_round_times_with_room_between() {
        assert_eq!(step(8.0, 320.0), 2.0);
        assert_eq!(step(3600.0, 320.0), 600.0);
        assert_eq!(step(0.05, 320.0), 0.01);
        assert_eq!(step(12.0 * 3600.0, 320.0), 7200.0);
    }
}

//! Keeps the audio output in step with the edited graph, and shows the
//! transport bar.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use eframe::egui::{self, Key, Modifiers, Rect, Sense, Stroke, pos2, style::HandleShape, vec2};
use ns_audio::{Clock, Player};
use ns_core::{AudioBuffer, Chapter, Connection, DEFAULT_SAMPLE_RATE, Graph, NodeKind, Plan};
use rust_i18n::t;

use crate::{errors::Translate, format::duration};

pub type Clips = HashMap<u32, Arc<AudioBuffer>>;

/// What the sound depends on: moving a node changes nothing.
pub struct Sound {
    nodes: Vec<(u32, NodeKind)>,
    connections: Vec<Connection>,
    clips: Clips,
}

impl Sound {
    pub fn new(graph: &Graph, clips: Clips) -> Self {
        Self {
            nodes: graph
                .nodes
                .iter()
                .map(|node| (node.id, node.kind.clone()))
                .collect(),
            connections: graph.connections.clone(),
            clips,
        }
    }

    pub fn matches(&self, graph: &Graph, clips: &Clips) -> bool {
        self.connections == graph.connections
            && self.nodes.len() == graph.nodes.len()
            && self
                .nodes
                .iter()
                .zip(&graph.nodes)
                .all(|((id, kind), node)| *id == node.id && *kind == node.kind)
            && self.clips.len() == clips.len()
            && self
                .clips
                .iter()
                .all(|(id, clip)| clips.get(id).is_some_and(|other| Arc::ptr_eq(clip, other)))
    }
}

/// Shortest part that can be repeated, in frames.
const SHORTEST: u64 = DEFAULT_SAMPLE_RATE as u64 / 10;
/// Height of what shows the part to repeat, and how near its ends are grabbed.
const REGION_HEIGHT: f32 = 12.0;
const GRAB: f32 = 8.0;

#[derive(Default)]
pub struct Playback {
    /// Opened on first use, so the program starts without a sound card.
    player: Option<Player>,
    sound: Option<Sound>,
    /// Not sent to the player yet.
    plan: Option<Plan>,
    frames: u64,
    /// When each node heard is read, the first time.
    offsets: HashMap<u32, i64>,
    /// Nodes only heard through a node that changes the time.
    untimed: HashSet<u32>,
    /// Position while there is no player.
    position: u64,
    /// The part to repeat, in frames, as chosen: the sound may be shorter now.
    region: Option<(u64, u64)>,
    looping: bool,
    /// What the player repeats.
    sent: Option<(u64, u64)>,
    /// The button that records was clicked.
    record: bool,
    /// Where the take being recorded over the sound started.
    take: Option<u64>,
    /// While the part is drawn or changed by the mouse, its other end.
    anchor: Option<u64>,
}

impl Playback {
    /// Sends the graph to the player if the sound changed. Returns a message if
    /// the graph cannot be played or the device was lost.
    pub fn update(&mut self, graph: &Graph, clips: Clips) -> Option<String> {
        if !self
            .sound
            .as_ref()
            .is_some_and(|sound| sound.matches(graph, &clips))
        {
            // The editor only builds valid graphs, but they can be too complex.
            let mut failure = None;
            match Plan::new(graph, &clips, DEFAULT_SAMPLE_RATE) {
                Ok(plan) => {
                    self.frames = plan.frames();
                    self.offsets.clear();
                    for (node, offset) in plan.offsets() {
                        // The reading in step with the start, if there is one.
                        let known = self.offsets.entry(node).or_insert(offset);
                        if offset == 0 {
                            *known = 0;
                        }
                    }
                    self.untimed = graph
                        .nodes
                        .iter()
                        .filter(|node| node.kind.changes_time())
                        .flat_map(|node| {
                            let upstream = graph.upstream(node.id).nodes;
                            let own = node.id;
                            upstream
                                .into_iter()
                                .map(|n| n.id)
                                .filter(move |&n| n != own)
                        })
                        .filter(|id| !self.offsets.contains_key(id))
                        .collect();
                    self.plan = Some(plan);
                }
                Err(error) => {
                    failure = Some(format!("{}\n{}", t!("error.graph"), error.translated()))
                }
            }
            self.sound = Some(Sound::new(graph, clips));
            if failure.is_some() {
                return failure;
            }
        }
        if self.player.as_ref().is_some_and(Player::failed) {
            self.position = self.position();
            self.player = None;
            self.sent = None;
            self.sound = None;
            return Some(t!("error.device_lost").into_owned());
        }
        self.send();
        None
    }

    fn send(&mut self) {
        if let Some(player) = &mut self.player {
            player.collect();
            if let Some(plan) = self.plan.take()
                && !player.set_plan(plan)
            {
                // Build it again on the next frame.
                self.sound = None;
            }
            // A take goes on past the part to repeat.
            let looping = self.looping && self.take.is_none();
            let region = self.region().filter(|_| looping);
            if let Some(player) = &mut self.player
                && self.sent != region
                && player.set_region(region)
            {
                self.sent = region;
            }
        }
    }

    /// The part to repeat, within the sound.
    pub fn region(&self) -> Option<(u64, u64)> {
        let (start, end) = self.region?;
        let end = end.min(self.frames);
        (end >= start + SHORTEST).then_some((start, end))
    }

    /// Keeps this part if it is long enough. Its ends come in any order.
    fn set_region(&mut self, one: u64, other: u64) {
        let (start, end) = (one.min(other), one.max(other).min(self.frames));
        if end >= start + SHORTEST {
            self.region = Some((start, end));
        }
    }

    /// The part to repeat starts where the sound is.
    pub fn start_region(&mut self) {
        let position = self.position();
        let end = self.region().map(|(_, end)| end);
        let end = end.filter(|&end| end >= position + SHORTEST);
        self.set_region(position, end.unwrap_or(self.frames));
    }

    /// The part to repeat ends where the sound is.
    pub fn end_region(&mut self) {
        let position = self.position();
        let start = self.region().map(|(start, _)| start);
        let start = start.filter(|&start| start + SHORTEST <= position);
        self.set_region(start.unwrap_or(0), position);
    }

    pub fn clear_region(&mut self) {
        self.region = None;
        self.looping = false;
        self.anchor = None;
    }

    /// Repeats the part chosen, or the whole sound without one.
    pub fn toggle_loop(&mut self) {
        self.looping = !self.looping;
        if self.looping {
            if self.region().is_none() {
                self.set_region(0, self.frames);
            }
            self.enter_region();
        }
        self.looping &= self.region().is_some();
    }

    /// Goes to the part to repeat, if the sound is elsewhere.
    fn enter_region(&mut self) {
        if let Some((start, end)) = self.region()
            && !(start..end).contains(&self.position())
        {
            self.seek(start);
        }
    }

    fn open(&mut self) -> Result<(), String> {
        if self.player.is_none() {
            let mut player = Player::new(DEFAULT_SAMPLE_RATE)
                .map_err(|error| format!("{}\n{}", t!("error.device"), error.translated()))?;
            player.seek(self.position);
            self.player = Some(player);
            self.send();
        }
        Ok(())
    }

    pub fn playing(&self) -> bool {
        self.player.as_ref().is_some_and(Player::playing)
    }

    /// What to add to the position to get the time of a node. Zero for nodes
    /// that are not heard.
    pub fn offset(&self, node: u32) -> i64 {
        self.heard(node).unwrap_or(0)
    }

    /// The offset of a node, or none if it is not heard.
    pub fn heard(&self, node: u32) -> Option<i64> {
        self.offsets.get(&node).copied()
    }

    /// Whether the playback position means something in the time of a node.
    pub fn timed(&self, node: u32) -> bool {
        !self.untimed.contains(&node)
    }

    pub fn position(&self) -> u64 {
        self.player
            .as_ref()
            .map_or(self.position, Player::position)
            .min(self.frames)
    }

    pub fn seek(&mut self, position: u64) {
        let position = position.min(self.frames);
        self.position = position;
        if let Some(player) = &mut self.player {
            player.seek(position);
        }
    }

    /// The position, in seconds.
    pub fn seconds(&self) -> f64 {
        self.position() as f64 / f64::from(DEFAULT_SAMPLE_RATE)
    }

    pub fn seek_seconds(&mut self, seconds: f64) {
        self.seek((seconds.max(0.0) * f64::from(DEFAULT_SAMPLE_RATE)).round() as u64);
    }

    /// How long the sound lasts, in seconds.
    pub fn length(&self) -> f64 {
        self.frames as f64 / f64::from(DEFAULT_SAMPLE_RATE)
    }

    /// Plays or pauses.
    pub fn toggle(&mut self) -> Result<(), String> {
        if self.frames == 0 {
            return Ok(());
        }
        let playing = self.playing();
        if !playing && self.looping {
            self.enter_region();
        }
        self.open()?;
        if let Some(player) = &mut self.player {
            if playing {
                player.pause();
            } else {
                player.play();
            }
        }
        Ok(())
    }

    pub fn pause(&mut self) {
        if let Some(player) = &mut self.player {
            player.pause();
        }
    }

    /// Whether there is a sound to listen to.
    pub fn ready(&self) -> bool {
        self.frames > 0
    }

    /// Gets ready to play from the current position for a take. Returns the clock
    /// of the player and this position, in seconds.
    pub fn start_take(&mut self) -> Result<(Arc<Clock>, f64), String> {
        let position = self.position();
        // Playing from the end starts over.
        let start = if position < self.frames { position } else { 0 };
        self.open()?;
        self.seek(start);
        self.take = Some(start);
        self.send();
        let Some(player) = &self.player else {
            return Err(t!("error.device").into_owned());
        };
        Ok((
            player.clock(),
            start as f64 / f64::from(DEFAULT_SAMPLE_RATE),
        ))
    }

    pub fn play_take(&mut self) {
        if let Some(player) = &mut self.player {
            player.play();
        }
    }

    /// Goes back where the take started, if one was recorded over the sound.
    pub fn end_take(&mut self) {
        if let Some(start) = self.take.take() {
            self.pause();
            self.seek(start);
        }
    }

    /// Whether the button that records was clicked, and forgets it.
    pub fn take_record(&mut self) -> bool {
        std::mem::take(&mut self.record)
    }

    /// Back to the start, silent.
    pub fn stop(&mut self) {
        self.position = 0;
        if let Some(player) = &mut self.player {
            player.stop();
        }
    }

    /// The space bar plays and pauses, unless a text is being typed.
    pub fn shortcuts(&mut self, ctx: &egui::Context) -> Result<(), String> {
        // Consumed before the widgets, so a focused button is not also pressed.
        if !ctx.text_edit_focused()
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Space))
        {
            self.toggle()?;
        }
        Ok(())
    }

    /// Shows the marks of the `chapters` too.
    pub fn transport_bar(&mut self, ui: &mut egui::Ui, chapters: &[Chapter]) -> Result<(), String> {
        let playing = self.playing();
        if playing {
            ui.ctx().request_repaint();
        } else if self.player.is_some() {
            // The callback may report a change a little after the last frame.
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        let ready = self.frames > 0;
        let mut result = Ok(());
        ui.horizontal(|ui| {
            ui.add_enabled_ui(ready, |ui| {
                let (icon, hint) = if playing {
                    ("⏸", t!("transport.pause"))
                } else {
                    ("▶", t!("transport.play"))
                };
                if ui.button(icon).on_hover_text(hint).clicked() {
                    result = self.toggle();
                }
                if ui.button("⏹").on_hover_text(t!("transport.stop")).clicked() {
                    self.stop();
                }
                let repeat = egui::Button::selectable(self.looping, "🔁");
                if ui.add(repeat).on_hover_text(t!("transport.loop")).clicked() {
                    self.toggle_loop();
                }
            });
            let record = ui.button("🎤").on_hover_text(t!("transport.record"));
            self.record |= record.clicked();
            let rate = f64::from(DEFAULT_SAMPLE_RATE);
            let mut position = self.position();
            ui.monospace(format!(
                "{} / {}",
                duration(position as f64 / rate),
                duration(self.frames as f64 / rate)
            ));
            if ready {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.spacing_mut().slider_width = ui.available_width() - 8.0;
                    let size = vec2(ui.spacing().slider_width, REGION_HEIGHT);
                    let (strip, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
                    let slider =
                        egui::Slider::new(&mut position, 0..=self.frames).show_value(false);
                    let slider = ui.add(slider);
                    if slider.changed() {
                        self.seek(position);
                    }
                    let rail = rail(ui, slider.rect);
                    let mark = self.chapter_near(chapters, rail, response.hover_pos());
                    self.region_bar(ui, strip, &response, rail, mark);
                    self.chapter_marks(ui, strip, rail, chapters);
                });
            } else {
                ui.weak(t!("transport.nothing"));
            }
        });
        result
    }

    /// Shows the part to repeat above the position, and lets the mouse draw it
    /// or move its ends.
    fn region_bar(
        &mut self,
        ui: &egui::Ui,
        strip: Rect,
        response: &egui::Response,
        rail: egui::Rangef,
        chapter: Option<&Chapter>,
    ) {
        let frames = self.frames as f32;
        let x = |frame: u64| rail.min + rail.span() * (frame as f32 / frames);
        let near = |x: f32, frame_x: f32| (x - frame_x).abs() <= GRAB;
        let ends = self.region();
        let on_end = |at: f32| ends.is_some_and(|(a, b)| near(at, x(a)) || near(at, x(b)));
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|input| input.pointer.press_origin())
        {
            let frame = |x: f32| self.frame_at(rail, x);
            self.anchor = Some(match ends {
                // The nearest end follows the mouse, the other one stays.
                Some((start, end)) if on_end(origin.x) => {
                    let first = (origin.x - x(start)).abs() < (origin.x - x(end)).abs();
                    if first { end } else { start }
                }
                _ => frame(origin.x),
            });
        }
        if response.dragged_by(egui::PointerButton::Primary)
            && let (Some(anchor), Some(pointer)) = (self.anchor, response.interact_pointer_pos())
        {
            self.set_region(anchor, self.frame_at(rail, pointer.x));
        } else {
            self.anchor = None;
        }
        if let Some(chapter) = chapter {
            if response.clicked() {
                self.seek_seconds(chapter.time);
            }
        } else if response.double_clicked() {
            self.clear_region();
        }
        if response.dragged() || response.hover_pos().is_some_and(|at| on_end(at.x)) {
            ui.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        response.clone().on_hover_ui(|ui| {
            match chapter {
                Some(chapter) => ui.label(&chapter.title),
                None => ui.label(t!("transport.region")),
            };
        });

        let track = Rect::from_x_y_ranges(rail, strip.y_range().shrink(3.0));
        let painter = ui.painter();
        let empty = ui.visuals().widgets.noninteractive.bg_stroke.color;
        painter.rect_filled(track, 2.0, empty);
        if let Some((start, end)) = self.region() {
            let accent = ui.visuals().hyperlink_color;
            let color = if self.looping {
                accent
            } else {
                ui.visuals().weak_text_color()
            };
            let part = Rect::from_x_y_ranges(x(start)..=x(end), track.y_range());
            painter.rect_filled(part, 2.0, color.gamma_multiply(0.4));
            for end in [part.left(), part.right()] {
                let (top, bottom) = (pos2(end, strip.top()), pos2(end, strip.bottom()));
                painter.line_segment([top, bottom], Stroke::new(3.0, color));
            }
        }
    }

    /// The chapter whose mark is under the pointer, the nearest one if several.
    fn chapter_near<'a>(
        &self,
        chapters: &'a [Chapter],
        rail: egui::Rangef,
        pointer: Option<egui::Pos2>,
    ) -> Option<&'a Chapter> {
        let pointer = pointer?;
        let away = |chapter: &Chapter| (self.chapter_at(rail, chapter) - pointer.x).abs();
        chapters
            .iter()
            .filter(|chapter| chapter.time < self.length() && away(chapter) <= GRAB)
            .min_by(|a, b| away(a).total_cmp(&away(b)))
    }

    /// Where the mark of a chapter is.
    fn chapter_at(&self, rail: egui::Rangef, chapter: &Chapter) -> f32 {
        rail.min + rail.span() * (chapter.time / self.length()) as f32
    }

    /// Shows where the chapters start, as small flags above the position.
    fn chapter_marks(&self, ui: &egui::Ui, strip: Rect, rail: egui::Rangef, chapters: &[Chapter]) {
        let color = ui.visuals().warn_fg_color;
        for chapter in chapters.iter().filter(|c| c.time < self.length()) {
            let x = self.chapter_at(rail, chapter);
            let (top, bottom) = (strip.top(), strip.bottom());
            let painter = ui.painter();
            painter.line_segment([pos2(x, top), pos2(x, bottom)], Stroke::new(1.5, color));
            let flag = vec![pos2(x, top), pos2(x + 6.0, top + 3.0), pos2(x, top + 6.0)];
            painter.add(egui::Shape::convex_polygon(flag, color, Stroke::NONE));
        }
    }

    /// The frame shown at `x`.
    fn frame_at(&self, rail: egui::Rangef, x: f32) -> u64 {
        let part = ((x - rail.min) / rail.span().max(1.0)).clamp(0.0, 1.0);
        (f64::from(part) * self.frames as f64).round() as u64
    }
}

/// Where the handle of a slider goes, from its first value to its last.
fn rail(ui: &egui::Ui, slider: Rect) -> egui::Rangef {
    let radius = slider.height() / 2.5;
    let inset = match ui.visuals().handle_shape {
        HandleShape::Circle => radius,
        HandleShape::Rect { aspect_ratio } => radius * aspect_ratio,
    };
    slider.x_range().shrink(inset)
}

#[cfg(test)]
mod tests {
    use ns_core::{LoopLength, Node, Port};

    use super::*;

    #[test]
    fn nodes_before_a_change_of_time_have_no_position() {
        let repeat = NodeKind::Loop {
            length: LoopLength::Times,
            times: 2,
            seconds: 0.0,
            crossfade: 0.0,
        };
        for changing in [NodeKind::Speed { speed: 2.0 }, NodeKind::Reverse, repeat] {
            let kinds = [NodeKind::Meter, changing, NodeKind::Output];
            let graph = Graph {
                nodes: (0..)
                    .zip(kinds)
                    .map(|(id, kind)| Node {
                        id,
                        kind,
                        pos: [0.0, 0.0],
                        disabled: false,
                    })
                    .collect(),
                connections: [(0, 1), (1, 2)]
                    .map(|(from, to)| Connection {
                        from: Port {
                            node: from,
                            port: 0,
                        },
                        to: Port { node: to, port: 0 },
                    })
                    .to_vec(),
                ..Graph::default()
            };
            let mut playback = Playback::default();
            playback.update(&graph, Clips::new());
            assert!(!playback.timed(0));
            assert!(playback.timed(1) && playback.timed(2));
        }
    }

    #[test]
    fn moving_a_node_does_not_change_the_sound() {
        let mut playback = Playback::default();
        let mut graph = Graph {
            nodes: vec![Node {
                id: 0,
                kind: NodeKind::Gain {
                    db: 0.0,
                    depth: 1.0,
                },
                pos: [0.0, 0.0],
                disabled: false,
            }],
            connections: vec![],
            ..Graph::default()
        };
        playback.update(&graph, Clips::new());
        playback.plan = None;
        graph.nodes[0].pos = [50.0, 0.0];
        playback.update(&graph, Clips::new());
        assert!(playback.plan.is_none());
        graph.nodes[0].kind = NodeKind::Gain {
            db: -3.0,
            depth: 1.0,
        };
        playback.update(&graph, Clips::new());
        assert!(playback.plan.is_some());
    }

    /// A sound of ten seconds.
    fn ten_seconds() -> Playback {
        Playback {
            frames: 480_000,
            ..Playback::default()
        }
    }

    #[test]
    fn a_region_is_set_from_where_the_sound_is() {
        let mut playback = ten_seconds();
        playback.seek(96_000);
        playback.start_region();
        assert_eq!(playback.region(), Some((96_000, 480_000)));
        playback.seek(192_000);
        playback.end_region();
        assert_eq!(playback.region(), Some((96_000, 192_000)));
        // Before its start: from the beginning of the sound.
        playback.seek(48_000);
        playback.end_region();
        assert_eq!(playback.region(), Some((0, 48_000)));
        // Too short: nothing changes.
        playback.seek(10);
        playback.end_region();
        assert_eq!(playback.region(), Some((0, 48_000)));
    }

    #[test]
    fn looping_goes_to_the_region() {
        let mut playback = ten_seconds();
        playback.toggle_loop();
        assert_eq!(playback.region(), Some((0, 480_000)), "the whole sound");
        playback.set_region(200_000, 100_000);
        playback.toggle_loop();
        assert!(!playback.looping);
        playback.toggle_loop();
        assert_eq!(playback.position(), 100_000);
        // A shorter sound, then as before.
        playback.frames = 150_000;
        assert_eq!(playback.region(), Some((100_000, 150_000)));
        playback.frames = 50_000;
        assert_eq!(playback.region(), None);
        playback.frames = 480_000;
        assert_eq!(playback.region(), Some((100_000, 200_000)));
        playback.clear_region();
        assert!(!playback.looping && playback.region().is_none());
        // Nothing to repeat.
        playback.frames = 0;
        playback.toggle_loop();
        assert!(!playback.looping);
    }

    #[test]
    fn the_mouse_draws_a_region_and_moves_its_ends() {
        let ctx = egui::Context::default();
        let mut playback = ten_seconds();
        let chapters = [3.0, 12.0].map(|time| Chapter {
            time,
            title: "One".into(),
        });
        let show = |playback: &mut Playback, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 60.0))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                playback.transport_bar(ui, &chapters).unwrap();
            });
            output.textures_delta.clear();
        };
        let button = |x: f32, pressed| egui::Event::PointerButton {
            pos: pos2(x, 8.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let drag = |playback: &mut Playback, from: f32, to: f32| {
            let moved = |x| egui::Event::PointerMoved(pos2(x, 8.0));
            show(playback, vec![moved(from)]);
            show(playback, vec![button(from, true)]);
            show(playback, vec![moved((from + to) / 2.0)]);
            show(playback, vec![moved(to)]);
            show(playback, vec![button(to, false)]);
            show(playback, vec![]);
        };
        drag(&mut playback, 800.0, 500.0);
        let (start, end) = playback.region().expect("a region");
        assert!(start > 100_000 && end > start + 100_000);
        // A click on the flag of a chapter goes there, and only there.
        let scale = 300.0 / (end - start) as f32;
        let flag = 500.0 + (144_000.0 - start as f32) * scale;
        for (x, position) in [(flag + 40.0, 0), (flag + 3.0, 144_000)] {
            show(&mut playback, vec![egui::Event::PointerMoved(pos2(x, 8.0))]);
            show(&mut playback, vec![button(x, true)]);
            show(&mut playback, vec![button(x, false)]);
            show(&mut playback, vec![]);
            assert_eq!(playback.position(), position);
        }
        assert_eq!(playback.region(), Some((start, end)));
        playback.seek(0);
        // Its start follows, its end stays.
        drag(&mut playback, 501.0, 600.0);
        let (later, same) = playback.region().unwrap();
        assert!(later > start + 30_000);
        assert_eq!(same, end);
        // Past the other end, they change places.
        drag(&mut playback, 601.0, 900.0);
        let (start, longer) = playback.region().unwrap();
        assert_eq!(start, end);
        assert!(longer > end + 30_000);
        assert_eq!(playback.position(), 0, "the sound stays where it is");
    }
}

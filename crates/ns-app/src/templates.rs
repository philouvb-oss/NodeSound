//! Projects to start from, wired and set: only the files are missing.

use eframe::egui::{self, Ui};
use ns_core::{Connection, DenoiseMode, Graph, Measure, Node, NodeKind, Port};
use rust_i18n::t;

/// Width of the list in an empty editor.
const WIDTH: f32 = 480.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Podcast,
    Music,
    Clean,
    Video,
    Soundtrack,
}

impl Template {
    pub const ALL: [Self; 5] = [
        Self::Podcast,
        Self::Music,
        Self::Clean,
        Self::Video,
        Self::Soundtrack,
    ];

    fn label(self) -> String {
        match self {
            Self::Podcast => t!("template.podcast"),
            Self::Music => t!("template.music"),
            Self::Clean => t!("template.clean"),
            Self::Video => t!("template.video"),
            Self::Soundtrack => t!("template.soundtrack"),
        }
        .into_owned()
    }

    fn hint(self) -> String {
        match self {
            Self::Podcast => t!("template.podcast_hint"),
            Self::Music => t!("template.music_hint"),
            Self::Clean => t!("template.clean_hint"),
            Self::Video => t!("template.video_hint"),
            Self::Soundtrack => t!("template.soundtrack_hint"),
        }
        .into_owned()
    }

    /// The nodes and their wires, to be tidied up once drawn.
    pub fn graph(self) -> Graph {
        let mut draft = Draft::default();
        match self {
            Self::Podcast => {
                let file = draft.add(file(), &[]);
                let voice = draft.voice(file);
                let level = draft.add(loudness(-16.0, true), &[voice]);
                draft.add(NodeKind::Output, &[level]);
            }
            Self::Music => {
                let file_of_voice = draft.add(file(), &[]);
                let voice = draft.voice(file_of_voice);
                let music = draft.add(file(), &[]);
                // As loud as the voice, whatever the file.
                let music = draft.add(loudness(-20.0, false), &[music]);
                let duck = NodeKind::Duck {
                    threshold: -35.0,
                    reduction: 15.0,
                    attack: 100.0,
                    hold: 500.0,
                    release: 800.0,
                };
                let music = draft.add(duck, &[music, voice]);
                let mix = draft.add(NodeKind::Mixer { inputs: 2 }, &[voice, music]);
                let level = draft.add(loudness(-16.0, true), &[mix]);
                draft.add(NodeKind::Output, &[level]);
            }
            Self::Clean => {
                let file = draft.add(file(), &[]);
                let before = draft.add(NodeKind::Spectrogram, &[file]);
                let clean = draft.add(denoise(DenoiseMode::Print), &[before]);
                let after = draft.add(NodeKind::Spectrogram, &[clean]);
                draft.add(NodeKind::Output, &[after]);
            }
            Self::Video => {
                let video = draft.add(video(), &[]);
                let sound = Port { port: 1, ..video };
                let voice = draft.voice(sound);
                let level = draft.add(loudness(-14.0, true), &[voice]);
                draft.add(NodeKind::VideoOutput, &[video, level]);
            }
            Self::Soundtrack => {
                let video = draft.add(video(), &[]);
                // To be set if the cut is heard.
                let fade = NodeKind::Fade {
                    fade_in: 0.0,
                    fade_out: 0.0,
                };
                let fade = draft.add(fade, &[Port { port: 1, ..video }]);
                let level = draft.add(loudness(-14.0, true), &[fade]);
                draft.add(NodeKind::Output, &[level]);
            }
        }
        draft.graph
    }
}

fn file() -> NodeKind {
    NodeKind::File {
        path: String::new(),
    }
}

fn video() -> NodeKind {
    NodeKind::Video {
        path: String::new(),
        start: 0.0,
        end: None,
    }
}

/// `last` for the level of the result, whose peaks are held.
fn loudness(lufs: f32, last: bool) -> NodeKind {
    NodeKind::Normalize {
        measure: Measure::Loudness,
        peak: -1.0,
        lufs,
        ceiling: last.then_some(-1.0),
    }
}

fn denoise(mode: DenoiseMode) -> NodeKind {
    NodeKind::Denoise {
        mode,
        strength: 0.9,
        reduction: 15.0,
        sensitivity: 3.0,
        from: 0.0,
        to: 0.0,
    }
}

#[derive(Default)]
struct Draft {
    graph: Graph,
}

impl Draft {
    /// Adds a node fed by these outputs, and gives its first output.
    fn add(&mut self, kind: NodeKind, inputs: &[Port]) -> Port {
        let id = self.graph.nodes.len() as u32;
        self.graph.nodes.push(Node {
            id,
            kind,
            // Apart from each other until they are tidied up.
            pos: [id as f32 * 280.0, 0.0],
            disabled: false,
        });
        for (port, &from) in inputs.iter().enumerate() {
            let to = Port { node: id, port };
            self.graph.connections.push(Connection { from, to });
        }
        Port { node: id, port: 0 }
    }

    /// What makes a recorded voice clean and even.
    fn voice(&mut self, sound: Port) -> Port {
        let clean = self.add(denoise(DenoiseMode::Voice), &[sound]);
        // The thresholds that follow suit any recording at this level.
        let level = self.add(loudness(-20.0, false), &[clean]);
        let gate = NodeKind::Gate {
            threshold: -45.0,
            reduction: 20.0,
            attack: 2.0,
            hold: 200.0,
            release: 150.0,
        };
        let gate = self.add(gate, &[level]);
        let compressor = NodeKind::Compressor {
            threshold: -20.0,
            ratio: 3.0,
            attack: 10.0,
            release: 150.0,
            makeup: 3.0,
        };
        let compressor = self.add(compressor, &[gate]);
        let de_esser = NodeKind::DeEsser {
            frequency: 6_000.0,
            threshold: -30.0,
            reduction: 6.0,
        };
        self.add(de_esser, &[compressor])
    }
}

/// The entries of the menu.
pub fn menu(ui: &mut Ui) -> Option<Template> {
    let mut chosen = None;
    ui.menu_button(t!("menu.template"), |ui| {
        for template in Template::ALL {
            let button = ui.button(template.label());
            if button.on_hover_text(template.hint()).clicked() {
                chosen = Some(template);
                ui.close();
            }
        }
    });
    chosen
}

/// What is chosen in an empty editor.
pub enum Start {
    Template(Template),
    /// To read how to begin.
    Guide,
}

/// The list in the middle of an empty editor, which covers `area`.
pub fn list(ui: &mut Ui, area: egui::Rect) -> Option<Start> {
    let mut chosen = None;
    let top = area.center().y - (area.height() * 0.3).min(150.0);
    let corner = egui::pos2(area.center().x - WIDTH / 2.0, top);
    // Over the editor, which would take the clicks, and under the windows.
    let response = egui::Area::new(egui::Id::unique("templates"))
        .order(egui::Order::Background)
        .fixed_pos(corner)
        .show(ui.ctx(), |ui| {
            ui.set_width(WIDTH);
            ui.vertical_centered_justified(|ui| {
                ui.heading(t!("template.title"));
                ui.add_space(8.0);
                for template in Template::ALL {
                    if ui.button(template.label()).clicked() {
                        chosen = Some(Start::Template(template));
                    }
                    ui.weak(template.hint());
                    ui.add_space(8.0);
                }
                if ui.link(t!("template.guide")).clicked() {
                    chosen = Some(Start::Guide);
                }
            });
        });
    ui.ctx().move_to_top(response.response.layer_id);
    chosen
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, fs, process::Command, sync::Arc};

    use ns_core::{AudioBuffer, DEFAULT_SAMPLE_RATE, Plan};

    use super::*;

    #[test]
    fn templates_only_miss_their_files() {
        for template in Template::ALL {
            let graph = template.graph();
            graph.validate().unwrap();
            assert_eq!(graph.paths().count(), 0);
            // Every input has its wire.
            for node in &graph.nodes {
                let wired = graph.connections.iter().filter(|w| w.to.node == node.id);
                assert_eq!(wired.count(), node.kind.inputs(), "{template:?}: {node:?}");
            }
            assert_eq!(
                graph.video_output().is_some(),
                template == Template::Video,
                "{template:?}"
            );
            // With a sound in each file, there is something to export.
            let sound = Arc::new(AudioBuffer {
                sample_rate: DEFAULT_SAMPLE_RATE,
                channels: vec![vec![0.1; 48_000]],
            });
            let mut clips: HashMap<_, _> = graph
                .nodes
                .iter()
                .filter(|node| node.kind.path().is_some())
                .map(|node| (node.id, sound.clone()))
                .collect();
            ns_media::prepare(&graph, &mut clips, DEFAULT_SAMPLE_RATE).unwrap();
            let plan = Plan::new(&graph, &clips, DEFAULT_SAMPLE_RATE).unwrap();
            assert!(plan.frames() >= 48_000, "{template:?}");
        }
    }

    #[test]
    fn a_video_becomes_a_sound_with_its_cover() {
        let folder =
            std::env::temp_dir().join(format!("nodesound-soundtrack-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let film = folder.join("film.mp4");
        let made = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc=s=320x240:r=10:d=8"])
            .args(["-f", "lavfi", "-i", "sine=duration=8"])
            .arg(&film)
            .status()
            .expect("the ffmpeg command is needed to run the tests");
        assert!(made.success());
        let square = ns_media::Square {
            x: 40.0,
            y: 0.0,
            side: 240.0,
        };
        let cover = folder.join("cover.jpg");
        let image = ns_media::cover_from_video(&film, 3.0, square).unwrap();
        fs::write(&cover, image).unwrap();

        let mut graph = Template::Soundtrack.graph();
        graph.nodes[0].kind = NodeKind::Video {
            path: film.to_str().unwrap().into(),
            start: 2.0,
            end: Some(6.0),
        };
        graph.info.title = "Title".into();
        graph.info.artist = "Artist".into();
        graph.info.cover = cover.to_str().unwrap().into();
        let clips = ns_media::load_sources(&graph, DEFAULT_SAMPLE_RATE)
            .unwrap()
            .clips;
        let mut plan = Plan::audio(&graph, &clips, DEFAULT_SAMPLE_RATE).unwrap();
        let song = folder.join("song.mp3");
        ns_media::export(
            &mut plan,
            DEFAULT_SAMPLE_RATE,
            crate::export::first_settings(true),
            &graph.info,
            &song,
            &mut |_| true,
        )
        .unwrap();

        let told = Command::new("ffprobe")
            .args(["-v", "error", "-of", "default=nw=1", "-show_entries"])
            .arg(
                "format=duration:format_tags=title,artist:\
                 stream=codec_name,bit_rate,width,height:stream_disposition=attached_pic",
            )
            .arg(&song)
            .output()
            .unwrap();
        let told = String::from_utf8(told.stdout).unwrap();
        for wanted in [
            "codec_name=mp3",
            "bit_rate=320000",
            "width=240",
            "height=240",
            "DISPOSITION:attached_pic=1",
            "TAG:title=Title",
            "TAG:artist=Artist",
        ] {
            assert!(told.lines().any(|line| line == wanted), "{wanted}: {told}");
        }
        let duration = told
            .lines()
            .find_map(|line| line.strip_prefix("duration="))
            .and_then(|seconds| seconds.parse::<f64>().ok())
            .unwrap();
        assert!((duration - 4.0).abs() < 0.1, "{duration}");
        fs::remove_dir_all(&folder).unwrap();
    }
}

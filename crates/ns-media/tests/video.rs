//! Reads videos produced by the `ffmpeg` command line tool.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use ns_core::{Connection, DenoiseMode, Graph, Node, NodeKind, Port, Waveshape};
use ns_media::{
    Cover, MediaError, Picture, Quality, Reader, Square, VideoFormat, VideoJob, VideoSettings,
    cover_from_video, export_video, load_video, load_video_sources,
};

const RATE: u32 = 48_000;

/// A directory removed at the end of the test.
struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("nodesound-{}-{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn generate(&self, name: &str, arguments: &[&str]) -> PathBuf {
        let path = self.0.join(name);
        let status = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(arguments)
            .arg(&path)
            .status()
            .expect("the ffmpeg command is needed to run the tests");
        assert!(status.success(), "ffmpeg could not create {name}");
        path
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Red for one second, then blue, then green, with few key pictures.
const COLOURS: &str = "color=red:s=64x32:r=10:d=1[a];color=blue:s=64x32:r=10:d=1[b];\
                       color=lime:s=64x32:r=10:d=1[c];[a][b][c]concat=n=3";
const TONE: &str = "sine=frequency=440:sample_rate=44100:duration=3";

/// The colour of one point, as the strongest of red, green and blue.
fn colour(picture: &Picture, x: usize, y: usize) -> char {
    let start = (y * picture.width + x) * 3;
    let [r, g, b] = [0, 1, 2].map(|i| picture.rgb[start + i]);
    if r > 150 && g < 100 && b < 100 {
        'r'
    } else if g > 150 && r < 100 && b < 100 {
        'g'
    } else if b > 150 && r < 100 && g < 100 {
        'b'
    } else {
        '?'
    }
}

fn colours_at(path: &Path, times: &[f64]) -> String {
    let mut reader = Reader::open(path).unwrap();
    times
        .iter()
        .map(|&time| colour(&reader.picture(time, 320, 240).unwrap(), 5, 5))
        .collect()
}

#[test]
fn gives_the_picture_of_a_time_in_any_order() {
    let directory = Directory::new("pictures");
    for name in ["colours.mp4", "colours.mkv", "colours.webm"] {
        let path = directory.generate(name, &["-f", "lavfi", "-i", COLOURS, "-g", "50"]);
        // Forwards, backwards, far ahead and past the end.
        let times = [0.0, 0.9, 1.0, 1.9, 2.5, 0.5, 2.9, 1.5, 99.0, 0.0];
        assert_eq!(colours_at(&path, &times), "rrbbgrgbgr", "{name}");
    }
}

#[test]
fn describes_the_video_and_shrinks_pictures() {
    let directory = Directory::new("description");
    let path = directory.generate("colours.mp4", &["-f", "lavfi", "-i", COLOURS]);
    let mut reader = Reader::open(&path).unwrap();
    let info = reader.info();
    assert_eq!((info.width, info.height), (64, 32));
    assert!((info.duration - 3.0).abs() < 0.05, "{}", info.duration);
    assert!((info.frame_rate - 10.0).abs() < 0.01);
    assert!(!info.has_audio);
    let picture = reader.picture(0.0, 32, 32).unwrap();
    assert_eq!((picture.width, picture.height), (32, 16));
    assert_eq!(picture.rgb.len(), 32 * 16 * 3);
}

#[test]
fn turns_pictures_the_way_the_file_asks() {
    let directory = Directory::new("rotation");
    // Red on the left, blue on the right.
    let halves = "color=red:s=32x32:d=1[a];color=blue:s=32x32:d=1[b];[a][b]hstack";
    let flat = directory.generate("flat.mp4", &["-f", "lavfi", "-i", halves]);
    for (degrees, size, first, last) in [
        // Counterclockwise: the left side goes to the bottom.
        ("90", (32, 64), 'b', 'r'),
        ("-90", (32, 64), 'r', 'b'),
        ("180", (64, 32), 'b', 'r'),
    ] {
        let turned = directory.generate(
            &format!("turned{degrees}.mp4"),
            &[
                "-display_rotation",
                degrees,
                "-i",
                flat.to_str().unwrap(),
                "-c",
                "copy",
            ],
        );
        let mut reader = Reader::open(&turned).unwrap();
        assert_eq!(
            (reader.info().width, reader.info().height),
            size,
            "{degrees}"
        );
        let picture = reader.picture(0.0, 320, 240).unwrap();
        let (x, y) = (picture.width - 3, picture.height - 3);
        assert_eq!(colour(&picture, 2, 2), first, "{degrees}");
        assert_eq!(colour(&picture, x, y), last, "{degrees}");
    }
}

#[test]
fn high_definition_keeps_its_colours() {
    let directory = Directory::new("bt709");
    let video = directory.generate(
        "hd.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=0x30B050:s=64x64:d=1",
            "-vf",
            "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
        ],
    );
    let picture = Reader::open(&video).unwrap().picture(0.0, 64, 64).unwrap();
    for (found, wanted) in picture.rgb[..3].iter().zip([0x30u8, 0xB0, 0x50]) {
        assert!(found.abs_diff(wanted) <= 3, "{:?}", &picture.rgb[..3]);
    }
}

#[test]
fn takes_a_square_cover_from_a_video() {
    let directory = Directory::new("take-cover");
    // Red, then blue on the left and green on the right.
    let scenes = "color=red:s=640x360:r=10:d=1[a];color=blue:s=320x360:r=10:d=1[b];\
                  color=lime:s=320x360:r=10:d=1[c];[b][c]hstack[d];[a][d]concat";
    let flat = directory.generate("flat.mp4", &["-f", "lavfi", "-i", scenes]);
    let turned = directory.generate(
        "turned.mp4",
        &[
            "-display_rotation",
            "-90",
            "-i",
            flat.to_str().unwrap(),
            "-c",
            "copy",
        ],
    );
    let file = directory.0.join("cover.jpg");
    let square = |x: f64, y: f64, side: f64| Square { x, y, side };
    for (video, time, part, side, corners) in [
        (&flat, 0.5, square(100.0, 0.0, 360.0), 360, ['r', 'r']),
        (&flat, 1.5, square(0.0, 50.0, 300.0), 300, ['b', 'b']),
        (&flat, 1.5, square(170.0, 30.0, 300.0), 300, ['b', 'g']),
        // Brought back inside the picture, with an even side.
        (&flat, 1.5, square(900.0, -5.0, 201.0), 200, ['g', 'g']),
        // Clockwise: the left side goes to the top.
        (&turned, 1.5, square(0.0, 0.0, 300.0), 300, ['b', 'b']),
        (&turned, 1.5, square(0.0, 340.0, 300.0), 300, ['g', 'g']),
    ] {
        let image = cover_from_video(video, time, part).unwrap();
        fs::write(&file, image).unwrap();
        Cover::read(file.to_str().unwrap()).unwrap();
        let mut reader = Reader::open(&file).unwrap();
        let picture = reader.picture(0.0, 3000, 3000).unwrap();
        assert_eq!((picture.width, picture.height), (side, side), "{part:?}");
        let found = [5, side - 5].map(|x| colour(&picture, x, side / 2));
        assert_eq!(found, corners, "{part:?}");
    }
    let whole = square(0.0, 0.0, 360.0);
    assert!(cover_from_video(&directory.0.join("missing.mp4"), 0.0, whole).is_err());
}

#[test]
fn the_sound_lasts_as_long_as_the_pictures() {
    let directory = Directory::new("sound");
    let with = directory.generate(
        "with.mp4",
        &["-f", "lavfi", "-i", COLOURS, "-f", "lavfi", "-i", TONE],
    );
    let clip = load_video(&with, RATE).unwrap();
    assert!(clip.video.as_ref().unwrap().has_audio);
    assert_eq!(clip.audio.frames(), 3 * RATE as usize);
    assert!(clip.audio.channels[0].iter().any(|&s| s.abs() > 0.05));

    let without = directory.generate("without.mp4", &["-f", "lavfi", "-i", COLOURS]);
    let clip = load_video(&without, RATE).unwrap();
    assert!(!clip.video.unwrap().has_audio);
    assert_eq!(clip.audio.frames(), 3 * RATE as usize);
    assert!(clip.audio.channels[0].iter().all(|&s| s == 0.0));
}

#[test]
fn sound_that_starts_late_stays_in_step() {
    let directory = Directory::new("late");
    let path = directory.generate(
        "late.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            COLOURS,
            "-itsoffset",
            "1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1",
            "-c:a",
            "pcm_s16le",
        ],
    );
    let clip = load_video(&path, RATE).unwrap();
    let second = |i: usize| &clip.audio.channels[0][i * RATE as usize..][..RATE as usize];
    let loud = |samples: &[f32]| samples.iter().filter(|s| s.abs() > 0.05).count();
    assert!(loud(second(0)) < 100, "{}", loud(second(0)));
    assert!(loud(second(1)) > 10_000, "{}", loud(second(1)));
    assert!(loud(second(2)) < 100, "{}", loud(second(2)));
}

#[test]
fn sound_missing_in_a_video_stays_missing() {
    let directory = Directory::new("gaps");
    let cut = "aselect='not(between(t,1,2))'";
    for (name, codec) in [
        ("a.mkv", "pcm_s16le"),
        ("b.mkv", "libopus"),
        ("a.mp4", "aac"),
        ("a.ts", "aac"),
    ] {
        let source = ["-f", "lavfi", "-i", COLOURS, "-f", "lavfi", "-i", TONE];
        let options = ["-af", cut, "-c:v", "libx264", "-c:a", codec];
        let path = directory.generate(name, &[&source[..], &options].concat());
        let video = load_video(&path, RATE).unwrap();
        let sound = &video.audio.channels[0];
        assert_eq!(
            sound.len(),
            (video.video.unwrap().duration * f64::from(RATE)).round() as usize
        );
        // The loudest sample around a time.
        let level = |time: f64| {
            let start = (time * f64::from(RATE)) as usize;
            let part = &sound[start..start + 2_400];
            part.iter().fold(0.0f32, |level, s| level.max(s.abs()))
        };
        for (time, heard) in [
            (0.8, true),
            (1.2, false),
            (1.8, false),
            (2.2, true),
            (2.8, true),
        ] {
            assert_eq!(level(time) > 0.05, heard, "{name} at {time} s");
        }
    }
}

#[test]
fn refuses_what_has_no_pictures() {
    let directory = Directory::new("nopictures");
    let path = directory.generate("tone.wav", &["-f", "lavfi", "-i", TONE]);
    assert!(matches!(load_video(&path, RATE), Err(MediaError::NoVideo)));
}

/// A video node playing `path` from `start` to `end`, wired to a video output.
fn project(path: &Path, start: f64, end: Option<f64>) -> Graph {
    let video = NodeKind::Video {
        path: path.to_str().unwrap().to_owned(),
        start,
        end,
    };
    let node = |id, kind| Node {
        id,
        kind,
        pos: [0.0, 0.0],
        disabled: false,
    };
    let wire = |port| Connection {
        from: Port { node: 0, port },
        to: Port { node: 1, port },
    };
    Graph {
        nodes: vec![node(0, video), node(1, NodeKind::VideoOutput)],
        connections: vec![wire(0), wire(1)],
        ..Graph::default()
    }
}

fn job(graph: &Graph) -> VideoJob {
    let clips = load_video_sources(graph, RATE).unwrap().clips;
    VideoJob::new(graph, &clips, RATE).unwrap()
}

fn settings(format: VideoFormat) -> VideoSettings {
    VideoSettings {
        format,
        quality: Quality::Medium,
        copy: false,
    }
}

fn copy_to(format: VideoFormat) -> VideoSettings {
    VideoSettings {
        copy: true,
        ..settings(format)
    }
}

/// What `ffprobe` says of one entry of the first video or audio stream.
fn probe(path: &Path, stream: &str, entry: &str) -> String {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-count_frames", "-select_streams", stream])
        .args([
            "-show_entries",
            &format!("stream={entry}"),
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("the ffprobe command is needed to run the tests");
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_end_matches(',')
        .to_owned()
}

#[test]
fn exports_exactly_the_selected_part() {
    let directory = Directory::new("export");
    // Key pictures only every five seconds: cutting on them would not do.
    let source = directory.generate(
        "colours.mp4",
        &[
            "-f", "lavfi", "-i", COLOURS, "-f", "lavfi", "-i", TONE, "-g", "50",
        ],
    );
    let graph = project(&source, 0.9, Some(2.2));
    for (name, format, codecs) in [
        ("cut.mp4", VideoFormat::Mp4, ("h264", "aac")),
        ("cut.webm", VideoFormat::Webm, ("vp9", "opus")),
    ] {
        let path = directory.0.join(name);
        let mut last = 0.0;
        export_video(&mut job(&graph), settings(format), &path, &mut |done| {
            assert!(done >= last);
            last = done;
            true
        })
        .unwrap();
        assert_eq!(probe(&path, "v:0", "codec_name"), codecs.0);
        assert_eq!(probe(&path, "a:0", "codec_name"), codecs.1);
        assert_eq!(probe(&path, "v:0", "nb_read_frames"), "13", "{name}");
        assert_eq!(
            colours_at(&path, &[0.0, 0.15, 1.05, 1.15]),
            "rbbg",
            "{name}"
        );
        let clip = load_video(&path, RATE).unwrap();
        let seconds = clip.video.unwrap().duration;
        assert!((seconds - 1.3).abs() < 0.08, "{name}: {seconds} s");
        assert!(clip.audio.channels[0].iter().any(|&s| s.abs() > 0.05));
    }
}

#[test]
fn exported_sound_stays_in_step() {
    let directory = Directory::new("exportsync");
    // Silent, except for the second second.
    let source = directory.generate(
        "late.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            COLOURS,
            "-itsoffset",
            "1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1",
            "-c:a",
            "pcm_s16le",
        ],
    );
    let path = directory.0.join("out.mp4");
    let graph = project(&source, 0.5, None);
    export_video(
        &mut job(&graph),
        settings(VideoFormat::Mp4),
        &path,
        &mut |_| true,
    )
    .unwrap();
    let clip = load_video(&path, RATE).unwrap();
    let first_loud = clip.audio.channels[0]
        .iter()
        .position(|s| s.abs() > 0.05)
        .unwrap();
    let seconds = first_loud as f64 / f64::from(RATE);
    assert!((seconds - 0.5).abs() < 0.05, "{seconds} s");
}

#[test]
fn exports_turned_videos_upright() {
    let directory = Directory::new("exportturned");
    let halves = "color=red:s=64x32:d=1[a];color=blue:s=64x32:d=1[b];[a][b]hstack";
    let flat = directory.generate("flat.mp4", &["-f", "lavfi", "-i", halves]);
    let turned = directory.generate(
        "turned.mp4",
        &[
            "-display_rotation",
            "90",
            "-i",
            flat.to_str().unwrap(),
            "-c",
            "copy",
        ],
    );
    let path = directory.0.join("out.mp4");
    let graph = project(&turned, 0.0, None);
    export_video(
        &mut job(&graph),
        settings(VideoFormat::Mp4),
        &path,
        &mut |_| true,
    )
    .unwrap();
    let mut reader = Reader::open(&path).unwrap();
    let info = reader.info();
    assert_eq!((info.width, info.height, info.quarter_turns), (32, 128, 0));
    let picture = reader.picture(0.0, 320, 240).unwrap();
    assert_eq!(colour(&picture, 8, 8), 'b');
    assert_eq!(colour(&picture, 8, picture.height - 8), 'r');
}

#[test]
fn a_cancelled_or_refused_export_loses_nothing() {
    let directory = Directory::new("exportcancel");
    let source = directory.generate("colours.mp4", &["-f", "lavfi", "-i", COLOURS]);
    let graph = project(&source, 0.0, None);
    let size = fs::metadata(&source).unwrap().len();
    let mp4 = settings(VideoFormat::Mp4);
    let onto_itself = export_video(&mut job(&graph), mp4, &source, &mut |_| true);
    assert!(matches!(onto_itself, Err(MediaError::SameFile)));
    assert_eq!(fs::metadata(&source).unwrap().len(), size);

    // Nor onto any other file of the project.
    let path = directory.0.join("out.mp4");
    let mut with_cover = graph.clone();
    fs::write(&path, "a cover").unwrap();
    with_cover.info.cover = path.to_str().unwrap().into();
    let onto_cover = export_video(&mut job(&with_cover), mp4, &path, &mut |_| true);
    assert!(matches!(onto_cover, Err(MediaError::SameFile)));
    assert_eq!(fs::read(&path).unwrap(), b"a cover");
    fs::remove_file(&path).unwrap();

    let cancelled = export_video(&mut job(&graph), mp4, &path, &mut |done| done < 0.3);
    assert!(matches!(cancelled, Err(MediaError::Cancelled)));
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);

    // A link leads to the file to write.
    let link = directory.0.join("link.mp4");
    std::os::unix::fs::symlink("out.mp4", &link).unwrap();
    for settings in [mp4, copy_to(VideoFormat::Mp4)] {
        export_video(&mut job(&graph), settings, &link, &mut |_| true).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(load_video(&path, RATE).is_ok());
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 3);
        fs::remove_file(&path).unwrap();
    }

    let nothing = Graph::default();
    assert!(matches!(
        VideoJob::new(&nothing, &Default::default(), RATE),
        Err(MediaError::NoVideoOutput)
    ));
}

#[test]
fn copies_pictures_from_the_key_picture_before_the_start() {
    let directory = Directory::new("copy");
    // A key picture each second, and pictures out of decoding order.
    let source = ["-f", "lavfi", "-i", COLOURS, "-f", "lavfi", "-i", TONE];
    for (name, codec, formats) in [
        ("h264.mp4", "libx264", &["mp4", "mkv"][..]),
        ("h264.mkv", "libx264", &["mkv"][..]),
        ("hevc.mp4", "libx265", &["mp4", "mkv"][..]),
        ("vp9.webm", "libvpx-vp9", &["webm", "mkv"][..]),
        ("mpeg4.mov", "mpeg4", &["mov", "mkv"][..]),
    ] {
        let mut arguments = source.to_vec();
        arguments.extend(["-c:v", codec, "-g", "10", "-keyint_min", "10"]);
        let path = directory.generate(name, &arguments);
        let graph = project(&path, 1.5, Some(2.5));
        let mut job = job(&graph);
        assert!((job.key_picture().unwrap() - 1.0).abs() < 0.01, "{name}");
        let offered: Vec<_> = job.copy_formats().iter().map(|f| f.extension()).collect();
        assert_eq!(offered, formats, "{name}");
        for format in job.copy_formats() {
            let out = directory.0.join(format!("{name}.{}", format.extension()));
            export_video(&mut job, copy_to(format), &out, &mut |_| true)
                .unwrap_or_else(|error| panic!("{name} to {format:?}: {error}"));
            let what = format!("{name} to {format:?}");
            assert_eq!(
                probe(&out, "v:0", "codec_name"),
                probe(&path, "v:0", "codec_name"),
                "{what}"
            );
            // From 1.0 to 2.5 seconds: blue, then green.
            assert_eq!(probe(&out, "v:0", "nb_read_frames"), "15", "{what}");
            assert_eq!(colours_at(&out, &[0.0, 0.9, 1.0, 1.4]), "bbgg", "{what}");
            let clip = load_video(&out, RATE).unwrap();
            let seconds = clip.video.unwrap().duration;
            assert!((seconds - 1.5).abs() < 0.1, "{what}: {seconds} s");
        }
    }
}

#[test]
fn a_copy_keeps_sound_in_step_and_the_rotation() {
    let directory = Directory::new("copyturned");
    let halves = "color=red:s=64x32:r=10:d=3[a];color=blue:s=64x32:r=10:d=3[b];[a][b]hstack";
    let flat = directory.generate(
        "flat.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            halves,
            // Sound in the second second only.
            "-itsoffset",
            "1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1",
            "-g",
            "5",
            "-keyint_min",
            "5",
        ],
    );
    let turned = directory.generate(
        "turned.mp4",
        &[
            "-display_rotation",
            "90",
            "-i",
            flat.to_str().unwrap(),
            "-c",
            "copy",
        ],
    );
    let out = directory.0.join("out.mp4");
    // Starts on the key picture at 0.5 seconds.
    let graph = project(&turned, 0.7, None);
    let mp4 = copy_to(VideoFormat::Mp4);
    export_video(&mut job(&graph), mp4, &out, &mut |_| true).unwrap();
    let mut reader = Reader::open(&out).unwrap();
    assert_eq!(reader.info().quarter_turns, 3);
    let picture = reader.picture(0.0, 320, 240).unwrap();
    assert_eq!(colour(&picture, 8, 8), 'b');
    let clip = load_video(&out, RATE).unwrap();
    let first_loud = clip.audio.channels[0]
        .iter()
        .position(|s| s.abs() > 0.05)
        .unwrap();
    let seconds = first_loud as f64 / f64::from(RATE);
    assert!((seconds - 0.5).abs() < 0.06, "{seconds} s");
}

#[test]
fn videos_keep_information_and_chapters() {
    let directory = Directory::new("videoinfo");
    // Key pictures every second.
    let source = directory.generate(
        "colours.mp4",
        &[
            "-f", "lavfi", "-i", COLOURS, "-f", "lavfi", "-i", TONE, "-g", "10",
        ],
    );
    let mut graph = project(&source, 1.5, None);
    graph.info.title = "Un été".into();
    graph.info.add_chapter(0.0, "Début".into());
    graph.info.add_chapter(0.7, "Suite".into());
    // A copy starts half a second earlier: the chapters stay on their pictures.
    for (name, settings, times) in [
        ("a.mp4", settings(VideoFormat::Mp4), [0.0, 0.7]),
        ("a.webm", settings(VideoFormat::Webm), [0.0, 0.7]),
        // The first chapter of this format always starts with the video.
        ("b.mp4", copy_to(VideoFormat::Mp4), [0.0, 1.2]),
        ("b.mkv", copy_to(VideoFormat::Mkv), [0.5, 1.2]),
    ] {
        let path = directory.0.join(name);
        export_video(&mut job(&graph), settings, &path, &mut |_| true).unwrap();
        let output = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries"])
            .args(["format_tags=title:chapter=start_time:chapter_tags=title"])
            .args(["-of", "csv=p=0"])
            .arg(&path)
            .output()
            .unwrap();
        let found = String::from_utf8_lossy(&output.stdout);
        let lines: Vec<_> = found.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(lines.len(), 3, "{name}: {found}");
        for ((line, time), title) in lines.iter().zip(times).zip(["Début", "Suite"]) {
            let (start, name_found) = line.split_once(',').unwrap();
            let start: f64 = start.parse().unwrap();
            assert!((start - time).abs() < 0.002, "{name}: {found}");
            assert_eq!(name_found, title, "{name}: {found}");
        }
        assert_eq!(lines[2], "Un été", "{name}");
        assert!(load_video(&path, RATE).is_ok(), "{name}");
    }
}

#[test]
fn a_video_cut_short_is_told() {
    let directory = Directory::new("cut-short");
    let pictures = "testsrc2=size=64x32:rate=10:duration=10";
    let noise = "anoisesrc=duration=10:amplitude=0.3";
    let sound = &["-f", "lavfi", "-i", noise][..];
    let formats = ["-c:v", "libx264", "-g", "10", "-c:a", "aac"];
    for (name, sound) in [("heard.mkv", sound), ("silent.mkv", &[])] {
        let input = ["-f", "lavfi", "-i", pictures];
        let formats = &formats[..if sound.is_empty() { 4 } else { 6 }];
        let path = directory.generate(name, &[&input, sound, formats].concat());
        let source = path.to_str().unwrap();
        let graph = Graph {
            nodes: vec![
                Node {
                    id: 0,
                    pos: [0.0; 2],
                    disabled: false,
                    kind: NodeKind::Video {
                        path: source.into(),
                        start: 0.0,
                        end: None,
                    },
                },
                Node {
                    id: 1,
                    pos: [0.0; 2],
                    disabled: false,
                    kind: NodeKind::VideoOutput,
                },
            ],
            connections: vec![Connection {
                from: Port { node: 0, port: 0 },
                to: Port { node: 1, port: 0 },
            }],
            ..Graph::default()
        };
        let lost = |copy| {
            let clips = load_video_sources(&graph, RATE).unwrap().clips;
            let mut job = VideoJob::new(&graph, &clips, RATE).unwrap();
            let settings = VideoSettings {
                format: VideoFormat::Mkv,
                quality: Quality::Low,
                copy,
            };
            let written = directory.0.join("written.mkv");
            let report = export_video(&mut job, settings, &written, &mut |_| true);
            report.unwrap().pictures_lost
        };
        assert_eq!(load_video(&path, RATE).unwrap().damage, None, "{name}");
        assert!(!lost(false) && !lost(true), "{name}");

        let whole = fs::read(&path).unwrap();
        fs::write(&path, &whole[..whole.len() / 2]).unwrap();
        assert!(load_video(&path, RATE).unwrap().damage.is_some(), "{name}");
        assert!(lost(false) && lost(true), "{name}");
    }
}

#[test]
fn a_wrong_length_does_not_make_a_video_longer() {
    let directory = Directory::new("wrong-length");
    let tone = &["-f", "lavfi", "-i", TONE, "-c:a", "pcm_s16le"][..];
    for (name, sound) in [("heard.mkv", tone), ("silent.mkv", &[])] {
        let pictures = ["-f", "lavfi", "-i", COLOURS];
        let path = directory.generate(name, &[&pictures, sound].concat());
        let mut bytes = fs::read(&path).unwrap();
        // The length, in milliseconds.
        let id = [0x44, 0x89, 0x88];
        let place = bytes.windows(3).position(|found| found == id).unwrap() + 3;
        let mut says = |seconds: f64| {
            let length = (seconds * 1000.0).to_be_bytes();
            bytes[place..place + 8].copy_from_slice(&length);
            fs::write(&path, &bytes).unwrap();
            let clip = load_video(&path, RATE).unwrap();
            let duration = clip.video.unwrap().duration;
            let frames = (duration * f64::from(RATE)).round() as usize;
            assert_eq!(clip.audio.frames(), frames, "{name}");
            (duration, clip.damage.is_some())
        };
        // Longer than can be held in memory, for the second one.
        for wrong in [10_000.0, 1e6] {
            let (duration, told) = says(wrong);
            assert!((duration - 3.0).abs() < 0.15, "{name}: {duration}");
            assert!(told, "{name}");
        }
        // The last picture may stay.
        assert_eq!(says(20.0), (20.0, true), "{name}");
        assert_eq!(says(3.0), (3.0, false), "{name}");
    }
}

#[test]
fn a_video_without_a_length_lasts_as_long_as_what_is_in_it() {
    let directory = Directory::new("no-length");
    let tone = &["-f", "lavfi", "-i", TONE, "-c:a", "libopus"][..];
    let pictures = ["-f", "lavfi", "-i", COLOURS];
    let live = ["-c:v", "libvpx-vp9", "-live", "1"];
    for (name, sound) in [("heard.webm", tone), ("silent.webm", &[])] {
        let path = directory.generate(name, &[&pictures, sound, &live].concat());
        assert_eq!(Reader::open(&path).unwrap().info().duration, 0.0, "{name}");
        let clip = load_video(&path, RATE).unwrap();
        let duration = clip.video.unwrap().duration;
        assert!((duration - 3.0).abs() < 0.15, "{name}: {duration}");
        let frames = (duration * f64::from(RATE)).round() as usize;
        assert_eq!(clip.audio.frames(), frames, "{name}");
        assert_eq!(clip.damage, None, "{name}");
        let heard = clip.audio.channels[0].iter().any(|s| s.abs() > 0.05);
        assert_eq!(heard, !sound.is_empty(), "{name}");
        // Its pictures are written to the end, in a file with a length.
        let graph = project(&path, 0.0, None);
        for settings in [settings(VideoFormat::Mp4), copy_to(VideoFormat::Mkv)] {
            let written = directory.0.join("written");
            export_video(&mut job(&graph), settings, &written, &mut |_| true).unwrap();
            let duration = load_video(&written, RATE).unwrap().video.unwrap().duration;
            assert!((duration - 3.0).abs() < 0.15, "{name}: {duration}");
        }
    }
}

#[test]
fn a_longer_sound_does_not_lengthen_a_video() {
    let directory = Directory::new("longer-sound");
    let long = "sine=frequency=440:sample_rate=48000:duration=5";
    let of = |name: &str, before: &[&str], pictures: &str, codec: &str| {
        let sources = ["-f", "lavfi", "-i", pictures, "-f", "lavfi", "-i", long];
        let output = ["-fps_mode", "passthrough", "-c:v", codec, "-c:a", "libopus"];
        let path = directory.generate(name, &[before, &sources, &output].concat());
        let clip = load_video(&path, RATE).unwrap();
        let duration = clip.video.unwrap().duration;
        let frames = (duration * f64::from(RATE)).round() as usize;
        assert_eq!(clip.audio.frames(), frames, "{name}");
        assert_eq!(clip.damage, None, "{name}");
        duration
    };
    let late = ["-itsoffset", "1"];
    for (name, before, codec) in [
        ("a.mp4", &[][..], "libx264"),
        ("a.mkv", &[], "libx264"),
        ("a.webm", &[], "libvpx-vp9"),
        ("late.mkv", &late, "libx264"),
    ] {
        let duration = of(name, before, COLOURS, codec);
        assert!((duration - 3.0).abs() < 0.02, "{name}: {duration}");
    }
    // The last picture is meant to stay: a single one, then slides.
    let slides = "color=red:s=64x32:r=1:d=5,select='eq(n,0)+eq(n,2)'";
    for (name, pictures) in [
        ("still.mkv", "color=red:s=64x32:r=10:d=0.1"),
        ("slides.mkv", slides),
    ] {
        let duration = of(name, &[], pictures, "libx264");
        assert!((duration - 5.0).abs() < 0.05, "{name}: {duration}");
    }
}

/// White, black, grey and orange.
const BANDS: &str = "color=white:s=64x64:r=10:d=1[a];color=black:s=64x64:r=10:d=1[b];\
                     color=0x808080:s=64x64:r=10:d=1[c];color=0xE06020:s=64x64:r=10:d=1[d];\
                     [a][b][c][d]hstack=4,format=gbrp";

/// The most that the colours of `path` differ from those of `BANDS`, as shown in
/// the editor.
fn shown_off(path: &Path) -> i32 {
    let picture = Reader::open(path).unwrap().picture(0.0, 256, 64).unwrap();
    let wanted = [[255; 3], [0; 3], [128; 3], [0xE0, 0x60, 0x20]];
    let at = |band: usize| &picture.rgb[(32 * picture.width + band * 64 + 32) * 3..][..3];
    let off = |band: usize| {
        let pairs = at(band).iter().zip(wanted[band]);
        pairs.map(|(&got, wanted)| (i32::from(got) - wanted).abs())
    };
    (0..4).flat_map(off).max().unwrap()
}

#[test]
fn colours_do_not_depend_on_the_levels_of_the_source() {
    let directory = Directory::new("levels");
    let x264 = &["-c:v", "libx264", "-crf", "5"][..];
    let mjpeg = &["-c:v", "mjpeg", "-q:v", "2"][..];
    let vp9 = &["-c:v", "libvpx-vp9", "-crf", "5", "-b:v", "0"][..];
    let sources = [
        ("limited.mp4", "tv", "bt709", "yuv420p", x264),
        ("full.mp4", "pc", "bt709", "yuvj420p", x264),
        ("full601.mp4", "pc", "smpte170m", "yuvj420p", x264),
        ("camera.avi", "pc", "smpte170m", "yuvj422p", mjpeg),
        ("screen.webm", "pc", "bt709", "yuv420p", vp9),
        ("screen601.webm", "pc", "smpte170m", "yuv444p", vp9),
        ("rgb.mkv", "", "", "", &["-c:v", "ffv1"]),
    ];
    for (name, range, space, format, encoder) in sources {
        let mut filter = BANDS.to_owned();
        let mut tags = Vec::new();
        if !format.is_empty() {
            filter += &format!(",scale=out_range={range}:out_color_matrix={space},format={format}");
            tags = vec!["-color_range", range, "-colorspace", space];
        }
        let input = ["-filter_complex", &filter];
        let path = directory.generate(name, &[&input[..], encoder, &tags].concat());
        assert!(shown_off(&path) <= 6, "{name}: {}", shown_off(&path));

        let graph = Graph {
            nodes: [
                NodeKind::Video {
                    path: path.to_str().unwrap().into(),
                    start: 0.0,
                    end: None,
                },
                NodeKind::VideoOutput,
            ]
            .into_iter()
            .zip(0..)
            .map(|(kind, id)| Node {
                id,
                pos: [0.0; 2],
                disabled: false,
                kind,
            })
            .collect(),
            connections: vec![Connection {
                from: Port { node: 0, port: 0 },
                to: Port { node: 1, port: 0 },
            }],
            ..Graph::default()
        };
        let clips = load_video_sources(&graph, RATE).unwrap().clips;
        for format in [VideoFormat::Mp4, VideoFormat::Webm] {
            let settings = VideoSettings {
                format,
                quality: Quality::High,
                copy: false,
            };
            let mut job = VideoJob::new(&graph, &clips, RATE).unwrap();
            let written = directory.0.join(format!("written-{name}"));
            export_video(&mut job, settings, &written, &mut |_| true).unwrap();
            let off = shown_off(&written);
            assert!(off <= 8, "{name} as {format:?}: {off}");
        }
    }
}

/// The sound of the video goes through a node computed ahead.
fn through(path: &Path, start: f64, kind: NodeKind) -> Graph {
    let mut graph = project(path, start, None);
    graph.nodes.push(Node {
        id: 2,
        kind,
        pos: [0.0, 0.0],
        disabled: false,
    });
    let wire = graph
        .connections
        .iter_mut()
        .find(|wire| wire.from.port != 0)
        .unwrap();
    let to = std::mem::replace(&mut wire.to, Port { node: 2, port: 0 });
    let from = Port { node: 2, port: 0 };
    graph.connections.push(Connection { from, to });
    graph
}

fn pitch(semitones: f32) -> NodeKind {
    NodeKind::Pitch {
        semitones,
        cents: 0.0,
        formants: false,
    }
}

#[test]
fn a_copy_tells_what_it_computes_first_and_can_be_cancelled() {
    let directory = Directory::new("copyahead");
    let pictures = ["-f", "lavfi", "-i", "color=red:s=64x32:r=10:d=15"];
    let sound = ["-f", "lavfi", "-i", "sine=duration=15"];
    let source = directory.generate("long.mp4", &[&pictures[..], &sound[..]].concat());
    let path = directory.0.join("out.mp4");
    let voice = NodeKind::Denoise {
        mode: DenoiseMode::Voice,
        strength: 1.0,
        reduction: 12.0,
        sensitivity: 6.0,
        from: 0.0,
        to: 1.0,
    };
    let mp4 = copy_to(VideoFormat::Mp4);
    let mut ready = job(&through(&source, 0.5, voice));
    let mut told = Vec::new();
    export_video(&mut ready, mp4, &path, &mut |done| {
        told.push(done);
        true
    })
    .unwrap();
    assert!(told.is_sorted(), "{told:?}");
    assert_eq!(told.last(), Some(&1.0));
    let ahead = told.iter().filter(|&&done| 0.0 < done && done < 0.5);
    assert!(ahead.count() > 1, "{told:?}");

    fs::remove_file(&path).unwrap();
    let mut last = 0.0;
    let cancelled = export_video(&mut ready, mp4, &path, &mut |done| {
        last = done;
        done == 0.0
    });
    assert!(matches!(cancelled, Err(MediaError::Cancelled)));
    // Before any picture was copied.
    assert!(last < 0.5, "{last}");
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn a_copy_does_not_compute_what_is_not_heard() {
    let directory = Directory::new("copyunheard");
    let inputs = ["-f", "lavfi", "-i", COLOURS, "-f", "lavfi", "-i", TONE];
    let source = directory.generate("colours.mp4", &inputs);
    let path = directory.0.join("out.mp4");
    let mut graph = project(&source, 0.5, None);
    // It would take minutes to compute, and leads nowhere.
    let tone = NodeKind::Oscillator {
        wave: Waveshape::Sine,
        frequency: 440.0,
        level: -6.0,
        duration: 30_000.0,
        pitch: 0.0,
        depth: 0.0,
    };
    for (id, kind) in [(5, tone), (6, pitch(3.0))] {
        graph.nodes.push(Node {
            id,
            kind,
            pos: [0.0, 0.0],
            disabled: false,
        });
    }
    graph.connections.push(Connection {
        from: Port { node: 5, port: 0 },
        to: Port { node: 6, port: 0 },
    });
    let mut told = Vec::new();
    let mut ready = job(&graph);
    export_video(&mut ready, copy_to(VideoFormat::Mp4), &path, &mut |done| {
        told.push(done);
        true
    })
    .unwrap();
    // Nothing comes before the copy.
    assert!(
        told.iter().any(|&done| 0.0 < done && done < 0.4),
        "{told:?}"
    );
}

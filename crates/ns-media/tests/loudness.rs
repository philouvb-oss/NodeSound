//! Compares the loudness measured with the one that `ffmpeg` finds.

use std::{fs, process::Command};

use ns_core::analysis::loudness;

#[test]
fn agrees_with_ffmpeg() {
    let directory = std::env::temp_dir().join(format!("nodesound-{}-loudness", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let ffmpeg = |arguments: &[&str]| {
        let output = Command::new("ffmpeg")
            .args(["-hide_banner", "-nostats", "-y"])
            .args(arguments)
            .output()
            .expect("the ffmpeg command is needed to run the tests");
        assert!(output.status.success(), "{arguments:?}");
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    for (name, source) in [
        ("bass", "sine=frequency=60:sample_rate=48000:duration=5"),
        ("treble", "sine=frequency=6000:sample_rate=48000:duration=5"),
        (
            "pink",
            "anoisesrc=color=pink:sample_rate=48000:duration=6:amplitude=0.4:seed=7",
        ),
        // Loud, silent, then quiet, with different sides.
        (
            "uneven",
            "aevalsrc='0.5*sin(2*PI*300*t)*lt(t,3)+0.02*sin(2*PI*900*t)*gt(t,6)\\
             |0.2*sin(2*PI*2000*t)*lt(t,3)':sample_rate=48000:duration=9",
        ),
    ] {
        let path = directory.join(format!("{name}.wav"));
        let file = path.to_str().unwrap();
        // Two channels, as sounds are played.
        let mut make = vec!["-f", "lavfi", "-i", source];
        if name != "uneven" {
            make.extend(["-af", "pan=stereo|c0=c0|c1=c0"]);
        }
        make.extend(["-c:a", "pcm_f32le", file]);
        ffmpeg(&make);
        let log = ffmpeg(&["-i", file, "-af", "ebur128", "-f", "null", "-"]);
        let summary = &log[log.rfind("Integrated loudness").expect("a summary")..];
        let expected: f32 = summary
            .split_whitespace()
            .skip_while(|word| *word != "I:")
            .nth(1)
            .and_then(|value| value.parse().ok())
            .expect("a loudness");
        let clip = ns_media::load(&path, 48_000).unwrap();
        let found = loudness(&clip.audio).expect("a sound");
        // It gives one decimal.
        assert!(
            (found - expected).abs() <= 0.1,
            "{name}: {found}, {expected}"
        );
    }
    fs::remove_dir_all(directory).unwrap();
}

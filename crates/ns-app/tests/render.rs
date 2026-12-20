//! `nodesound render`, from a project file to an audio file.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn nodesound(arguments: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nodesound"))
        .args(arguments)
        .output()
        .unwrap()
}

fn project(directory: &Path, input: &Path, gain: f32) -> PathBuf {
    let path = directory.join("project.nsound");
    let input = input.to_str().unwrap().replace('\\', "\\\\");
    let json = format!(
        r#"{{"version":1,"graph":{{"nodes":[
        {{"id":0,"kind":{{"type":"file","path":"{input}"}},"pos":[0,0]}},
        {{"id":1,"kind":{{"type":"gain","db":{gain}}},"pos":[0,0]}},
        {{"id":2,"kind":{{"type":"output"}},"pos":[0,0]}}],
        "connections":[
        {{"from":{{"node":0,"port":0}},"to":{{"node":1,"port":0}}}},
        {{"from":{{"node":1,"port":0}},"to":{{"node":2,"port":0}}}}]}}}}"#
    );
    fs::write(&path, json).unwrap();
    path
}

#[test]
fn renders_a_project() {
    let directory = std::env::temp_dir().join(format!("nodesound-{}-render", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let input = directory.join("tone.wav");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi"])
        .args(["-i", "sine=duration=2"])
        .arg(&input)
        .status()
        .expect("the ffmpeg command is needed to run the tests");
    assert!(status.success());

    let output = directory.join("out.flac");
    let result = nodesound(&[
        "render".as_ref(),
        &project(&directory, &input, -6.0),
        "-o".as_ref(),
        &output,
    ]);
    assert!(result.status.success(), "{result:?}");
    assert!(result.stderr.is_empty(), "{result:?}");
    let clip = ns_media::load(&output, 48_000).unwrap();
    assert!((clip.audio.seconds() - 2.0).abs() < 0.1);
    assert_eq!(clip.source.codec, "flac");

    // A missing input is an error, not a silent file.
    let output = directory.join("none.wav");
    let result = nodesound(&[
        "render".as_ref(),
        &project(&directory, &directory.join("absent.wav"), 0.0),
        "-o".as_ref(),
        &output,
    ]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("absent.wav"));
    assert!(!output.exists());

    fs::remove_dir_all(directory).unwrap();
}

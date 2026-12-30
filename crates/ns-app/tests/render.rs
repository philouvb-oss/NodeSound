//! `nodesound render` and `nodesound batch`, from a project file to audio files.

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

    // One cut short is written, with a warning.
    let whole = fs::read(&input).unwrap();
    fs::write(&input, &whole[..whole.len() / 2]).unwrap();
    let result = nodesound(&[
        "render".as_ref(),
        &project(&directory, &input, -6.0),
        "-o".as_ref(),
        &output,
    ]);
    assert!(result.status.success(), "{result:?}");
    let told = String::from_utf8_lossy(&result.stderr);
    assert!(told.contains("tone.wav: damaged or incomplete, about 1.0 s"));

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

#[test]
fn never_writes_over_a_file_of_the_project() {
    let directory =
        std::env::temp_dir().join(format!("nodesound-{}-render-over", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let input = directory.join("tone.wav");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi"])
        .args(["-i", "sine=duration=1"])
        .arg(&input)
        .status()
        .expect("the ffmpeg command is needed to run the tests");
    assert!(status.success());
    let link = directory.join("link.wav");
    std::os::unix::fs::symlink(&input, &link).unwrap();
    // Only a disabled node uses it.
    let unheard = directory.join("unheard.wav");
    fs::copy(&input, &unheard).unwrap();
    let project = project(&directory, &input, -6.0);
    let node = format!(
        r#""nodes":[{{"id":3,"kind":{{"type":"file","path":"{}"}},"pos":[0,0],"disabled":true}},"#,
        unheard.to_str().unwrap()
    );
    let json = fs::read_to_string(&project).unwrap();
    fs::write(&project, json.replace(r#""nodes":["#, &node)).unwrap();

    let before = fs::read(&input).unwrap();
    for output in [&input, &link, &unheard] {
        let result = nodesound(&["render".as_ref(), &project, "-o".as_ref(), output]);
        assert!(!result.status.success(), "{}", output.display());
        let error = String::from_utf8_lossy(&result.stderr).into_owned();
        assert!(error.contains("used by the project"), "{error}");
        assert_eq!(fs::read(output).unwrap(), before);
    }
    assert!(link.is_symlink());

    // A file that the project does not use can still be replaced.
    let output = directory.join("out.wav");
    fs::write(&output, "old").unwrap();
    let result = nodesound(&["render".as_ref(), &project, "-o".as_ref(), &output]);
    assert!(result.status.success(), "{result:?}");
    assert!(fs::metadata(&output).unwrap().len() > 1_000);

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn passes_several_files_through_a_project() {
    let directory =
        std::env::temp_dir().join(format!("nodesound-{}-batch-cli", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let tone = |name: &str, seconds: u32| {
        let path = directory.join(name);
        let status = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi"])
            .args(["-i", &format!("sine=duration={seconds}")])
            .arg(&path)
            .status()
            .expect("the ffmpeg command is needed to run the tests");
        assert!(status.success());
        path
    };
    let (one, two) = (tone("one.wav", 1), tone("two.wav", 2));
    let project = project(&directory, &directory.join("gone.wav"), -6.0);
    let out = directory.join("new/out");
    let run = |files: &[&Path], more: &[&str]| {
        let mut arguments: Vec<&Path> = vec!["batch".as_ref(), &project];
        arguments.extend(files);
        arguments.extend(["--output".as_ref(), out.as_path()]);
        arguments.extend(more.iter().map(Path::new));
        nodesound(&arguments)
    };
    let result = run(&[&one, &two], &["--format", "mp3"]);
    assert!(result.status.success(), "{result:?}");
    for (name, seconds) in [("one.mp3", 1.0), ("two.mp3", 2.0)] {
        let clip = ns_media::load(&out.join(name), 48_000).unwrap();
        assert!((clip.audio.seconds() - seconds).abs() < 0.1, "{name}");
    }
    // The others are written, and the failure is told.
    let result = run(&[&directory.join("absent.wav"), &one], &["--format", "wav"]);
    assert!(!result.status.success());
    let errors = String::from_utf8_lossy(&result.stderr).into_owned();
    assert!(
        errors.contains("absent.wav") && errors.contains("1 of 2"),
        "{errors}"
    );
    assert!(out.join("one.wav").is_file() && !out.join("absent.wav").exists());
    // Only a file that the project plays can be replaced.
    let result = run(&[&one], &["--replace", "other.wav"]);
    assert!(String::from_utf8_lossy(&result.stderr).contains("gone.wav"));
    assert!(!result.status.success() && !out.join("one.flac").exists());

    fs::remove_dir_all(directory).unwrap();
}

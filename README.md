# NodeSound

A node-based audio editor for Linux, written in Rust with [egui](https://github.com/emilk/egui).
The interface is available in English, French and Dutch.

A project saved by any version 1.x opens in all later versions; those saved since
0.1 still open too. What was done, version by version, is in
[ROADMAP.md](ROADMAP.md).

## Install

Download the AppImage from the
[releases](https://github.com/philouvb-oss/NodeSound/releases), then:

```sh
chmod +x NodeSound-*.AppImage
./NodeSound-*.AppImage
```

It needs x86_64 Linux with glibc 2.39 or later (Ubuntu 24.04, Debian 13, Fedora 40…).

An AppImage installs nothing: for NodeSound to be in the menus, and to open a
project with a double click, use a tool such as
[Gear Lever](https://github.com/mijorus/gearlever), or these commands. They work
from version 1.1.3 on. Run them again if the AppImage is moved or updated:

```sh
app=$(realpath NodeSound-*.AppImage)
mkdir -p ~/.local/share
(cd "$(mktemp -d)" && "$app" --appimage-extract 'usr/share/*' > /dev/null &&
  cp -r squashfs-root/usr/share/{applications,icons,mime} ~/.local/share/)
sed -i "s|^Exec=nodesound|Exec=\"$app\"|" ~/.local/share/applications/nodesound.desktop
update-mime-database ~/.local/share/mime
update-desktop-database ~/.local/share/applications
```

From version 1.0.0 on, to update it, open the AppImage with
[AppImageUpdate](https://github.com/AppImageCommunity/AppImageUpdate/releases):
it downloads only what changed. The new version is put beside the old one, which
is kept. NodeSound itself never connects to the Internet, so it does not tell when
there is a new version.

From version 1.1.3 on, the AppImage comes with an
[attestation](https://docs.github.com/en/actions/concepts/security/artifact-attestations)
that it was built by this repository. To verify it, with
[GitHub CLI](https://cli.github.com) 2.67 or later (older ones may not tell that
an attestation is missing), signed in to any GitHub account if it asks for it:

```sh
gh attestation verify NodeSound-*.AppImage --repo philouvb-oss/NodeSound
```

## Build

The FFmpeg (6.1 or later) and ALSA development libraries are needed, and a C++
compiler for Rubber Band, which is built from source. On Debian or Ubuntu:

```sh
sudo apt install g++ clang libclang-dev pkg-config ffmpeg libasound2-dev \
  libavcodec-dev libavformat-dev libavutil-dev libswresample-dev libswscale-dev
```

```sh
cargo run --release -p ns-app
# or open a project directly
cargo run --release -p ns-app -- project.nsound
```

An empty editor offers templates, also in *File > New from a template*: a
podcast with one voice, a voice with music, cleaning a recording, the sound of a
video, a music video to an audio file with a cover. Only the files are missing.

Right-click on the canvas to add a node, or type `a` over an empty part of it
to search for one by name. Drag between pins to wire them,
right-click a node to remove it, right-click a pin to unplug it.
What reaches an output node is heard: the space bar plays and pauses. Type `i`
and `o` where a part starts and ends, then `b` to repeat it. The 🎤 button records from a
microphone, over the project if you like.

Type `m` over a node, tick its *Disabled* box or use its right-click menu to
leave it out: sound goes through it unchanged. Do the same to enable it again.

Double-click a wire, or type `l` over it, to put a splitter in it: a dot that
hands one sound to several nodes. A wire dropped on an empty part of the canvas
ends with one; right-click while pulling a wire to give it up.

Type `r` over the editor, or use *Edit > Tidy up nodes*, to line up all the nodes
along the signal and show them all.

*File > Open recent* lists the last ten projects opened or saved.

A project can be moved or copied together with its files: it knows where they are
from its own folder. If files are missing, *File > Find missing files…* looks for
them by name in a folder of your choice.

*File > Collect the project…* copies the project and all its files into a new
folder, to archive it or hand it over.

Unsaved changes are copied aside every few seconds, in
`~/.local/share/nodesound/recovery`, and offered again after a crash.
A copy that cannot be read is told once and kept there, with the extension
`.unreadable`.

If NodeSound stops because of an error, the next start shows a report to copy.
*Help > Error log…* lists the last ten. They stay in
`~/.local/share/nodesound/errors`: nothing is sent. Your name is hidden in them, but
not those of your files: read a report again before making it public.

*Help > My first episode* shows with pictures how to go from a voice to a file
ready to publish. F1 or the *Help* menu opens the help. The `?` button of a
node, or *Help* in its right-click menu, opens the page about that node.

The *Theme* menu changes the colours: system, light, dark, Nord, Dracula,
Solarized light or high contrast.

## Nodes

| Node | What it does |
|---|---|
| Audio file | Any audio file, or the sound of a video |
| Video | A video file: choose where it starts and ends, and use its sound |
| Gain | Changes the level |
| Fade | Fades in at the start and out at the end |
| Trim | Cuts off the start and the end |
| Offset | Adds silence before and after, to place a sound in a mix |
| Loop | Repeats a sound, a number of times or for a duration, with a crossfade at the join |
| Pan | Moves the sound to the left or right |
| Invert phase | Turns the wave upside down, on both sides or one |
| Mixer | Plays up to 16 inputs together |
| Concatenate | Plays up to 16 inputs one after the other, with crossfades if you like |
| Splitter | A dot that hands one sound to several nodes, to keep wires tidy |
| Filter | Low-pass, high-pass, band-pass or notch |
| Equalizer | Bass, middle and treble |
| Noise reduction | Removes the noise under a voice, or a steady noise learned from a part where it is alone |
| Noise gate | Turns down what is quiet, such as the noise between sentences |
| Ducking | Turns music down while a voice speaks |
| De-esser | Softens the hissing "s" of a voice |
| Compressor | Turns down what is loud |
| Limiter | Keeps the sound under a ceiling, so that it never clips |
| Normalize | Brings a whole sound to a peak or loudness (LUFS) of your choice, with presets for podcasts, the web and television |
| Delay | Echoes |
| Reverb | The reverberation of a room |
| Pitch | Raises or lowers the pitch, keeping the duration |
| Speed | Plays faster or slower, the pitch following |
| Tempo | Plays faster or slower, keeping the pitch |
| Reverse | Plays backwards |
| Oscillator | Sine, square, saw or triangle wave |
| Noise | White or pink noise |
| LFO | A slow wave that drives a setting |
| Envelope | Attack, decay, sustain and release, to drive a setting |
| Loudness (LUFS) | Measures the loudness, its range and the true peak, as platforms do |
| Meters, Waveform, Spectrum, Spectrogram | Pass the sound through and show it; click a waveform or spectrogram to move there |
| Output | What is heard and exported as audio |
| Video output | A video and its mixed sound: heard instead of the outputs, and as long as the pictures |

Green wires carry sound, orange wires carry controls. An LFO or an envelope
drives the volume of a gain or an oscillator, the pitch of an oscillator, the
frequency of a filter or the panning.

## Add files

Copy files in a file manager and press Ctrl+V over the editor, or use *File >
Add files…*: each becomes a node. On X11, they can also be dropped on the window.

## Copy and paste

Click a node to select it; Shift+click adds others, and Shift+drag takes those
around which it goes. Ctrl+C, Ctrl+X and
Ctrl+V copy, cut and paste them with the wires between them, also from one
project or window to another; Ctrl+D duplicates them and Delete removes them.
Without a selection, the node under the pointer is taken.

## Undo

*Edit > Undo* (Ctrl+Z) and *Redo* (Ctrl+Shift+Z or Ctrl+Y) go back and forth
through the changes to the graph. A whole drag counts as one change.

## Export

*File > Export…* (Ctrl+E) writes WAV, FLAC, MP3, Ogg Vorbis, Opus, AAC (`.m4a`)
or AIFF. A project can also be rendered without the editor:

```sh
nodesound render project.nsound -o song.flac
nodesound render --help
```

Sound is kept whole in memory: count about 3 GB of free memory per hour with
the one-voice podcast template, 5 GB with voice and music. A file lasts at most
three hours in stereo, six in mono. WAV files over 4 GB are written as RF64.

## Several files at once

*File > Process several files…* passes each chosen file through the project, in
place of one of its own, and exports it under its name. Without the editor:

```sh
nodesound batch project.nsound takes/*.wav --output cleaned --format mp3
```

If the project plays several files, `--replace voice.wav` tells which one gives
its place. Nothing is overwritten, and a file that fails does not stop the
others.

## Information and chapters

*File > Information and chapters…* gives the result a title, an author, an
album, a year, a genre and a comment. Type `c` while listening to start a
chapter there. They are stored in the project and written in the exported files;
WAV and FLAC files have no chapters.

The same window takes a cover image, JPEG or PNG. It is written in all audio
files but WAV, and not in videos.

## From a video to an audio file with a cover

1. Choose the template *Video to audio with a cover*, then the video in its node.
2. *Cut and take the cover…* opens a large window: drag the two handles over the
   sound to choose the part to keep.
3. Bring the cursor to the picture you like, place the square over it, and click
   *Use as the cover*. The image is kept beside the video.
4. Export with Ctrl+E: the sound of a video is first offered in MP3 at
   320 kbit/s, named after its author and title.

If the cut is too sudden, set the fade node.

## Video export

*File > Export video…* (Ctrl+Shift+E) writes what the video output gives: MP4
(H.264 and AAC) or WebM (VP9 and Opus). The pictures are re-encoded, so the cuts
fall exactly where chosen.

*Copy the pictures without re-encoding* (`--copy`) is fast and loses nothing, in
the container of the source or in MKV. The video then starts on the key picture
before the chosen start, sometimes several seconds earlier, and may end a few
pictures late.

```sh
nodesound render project.nsound -o clip.mp4 --quality medium
```

## Tests

```sh
cargo test --workspace
cargo test --release -p ns-audio -- --ignored --test-threads=1  # needs a sound card, and a microphone that hears its beeps
```

## Contributing

- `main` holds releases, `develop` is the integration branch.
- Each feature lives on a `feature/*` branch and reaches `develop` through a pull request with a green CI.
- Bug fixes do the same from `bugfix/*` branches.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).

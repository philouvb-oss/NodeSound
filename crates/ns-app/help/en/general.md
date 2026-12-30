NodeSound edits sound and video with nodes. Each node does one thing; wires carry the sound from node to node. What reaches an Output node is what you hear and export.

## A first project
- For a podcast, follow Help > My first episode: each step has a picture.
- Add an Audio file node and choose a file.
- Add an Output node.
- Drag from the pin of the file to the pin of the output.
- Press the space bar to listen.

## Templates
- File > New from a template, or the list in the middle of an empty editor, opens a project already wired and set: choose its files, listen, then adjust.
- Podcast with one voice: the noise is removed, the voice made even, and the result brought to -16 LUFS. The first Normalize brings any recording to the same level, for which the next nodes are set.
- Voice and music: the same, with music that goes down under the voice. The file wired to the Ducking through a Normalize is the music. The result lasts as long as the longest of the two: shorten the music with a Trim and a Fade.
- Clean a recording: take a print of a steady noise (see Noise reduction) and compare the two spectrograms.
- Sound of a video: the same as for a podcast, at -14 LUFS, for the sound of a video.
- A setting that does not suit your voice? Disable a node (key m) to hear what it does.

## Adding nodes
- Right-click an empty part of the editor and choose a node.
- Or put the pointer on an empty part and type a (lowercase): type some letters of the name, move with the arrows, press Enter. Escape closes the list.
- Or use the Add node menu.

## Adding files
- Copy files in your file manager, then press Ctrl+V over the editor: each becomes an Audio file or Video node, one below the other.
- Or choose File > Add files, which takes several at once.
- A project (.nsound) pasted alone opens.
- On X11, you can also drag them into the window. On Wayland, this is not possible yet.

## Recording your voice
- Click 🎤 in the bar at the bottom. Choose the microphone; a single voice is recorded in mono.
- Speak: the level should reach the two marks without going into the red.
- Click Record, then Stop: the take becomes an Audio file node in the middle of the editor.
- Takes are WAV files, in the Recordings folder beside the project, or in Music/NodeSound if the project is not saved yet. Removing the node does not remove the file.
- The file is written as you speak: after a crash, you will find it in that folder.
- A take lasts six hours at most in mono, three in stereo.

## Recording over the project
- In the recording window, check Listen to the project while recording, and wear headphones. Recording starts from the playback position; a part to repeat is not repeated during the take.
- The take comes with an Offset node that puts it in its place. Wire it, with the rest, to a Mixer.
- Sound takes a while to reach the headphones and to come back from the microphone. NodeSound removes what the system tells, but many USB or wireless headsets add a hidden delay. Measure it once: volume at half, an earphone against the microphone, then Measure. It is kept for this microphone; measure again if you change headphones.
- If a voice is still late, raise the delay to remove; if it is early, lower it.

## Copying nodes
- A click on a node, away from its settings, selects it; Shift and a click add another one. Shift and a drag on the background select what they surround. A thick frame surrounds the selected nodes, which move together. A click on the background deselects everything.
- Ctrl+C copies the selected nodes with their settings and the wires between them, Ctrl+X cuts them, Ctrl+V pastes them under the pointer. Ctrl+D duplicates them in place. Delete removes them.
- Without a selection, these keys act on the node under the pointer. The Edit menu and a right click on a node offer the same.
- Copied nodes can also be pasted in another project or window: set up one voice once, then copy its chain for the others.

## Disabling a node
- Tick Disabled in the node, or right-click it and choose Disable, or put the pointer on it and type m (lowercase). Do the same to enable it again.
- Sound goes through a disabled node unchanged: handy to compare with and without an effect. Of a Mixer or a Concatenate, only the first wired input goes through.
- A disabled file, video or generator gives nothing, and takes no place in a Concatenate. A setting driven by a disabled LFO or Envelope keeps its value.
- A disabled Output is neither heard nor exported. Without an enabled Video output, the Output nodes are heard.

## Wires
- Drag from an output pin to an input pin. An input takes one wire: a new one replaces the old one. An output can feed several inputs.
- Double-click a wire that carries sound to put a Splitter in it, or drop such a wire on an empty part to end it with one: this dot hands a sound to several nodes. Right-click while pulling a wire to give it up.
- Right-click a pin to unplug it.
- Green round pins carry sound, orange square pins carry controls, purple triangles carry pictures. Only pins of the same kind can be wired.
- A wire that would make a loop is refused.

## Controls
An LFO or an Envelope changes a setting over time: the volume of a Gain or an Oscillator, the pitch of an Oscillator, the frequency of a Filter or the position of a Pan.

## Moving around
- Drag the background to move the view; Ctrl and the mouse wheel to zoom.
- Shift+Ctrl+mouse wheel and Shift+mouse wheel over a Waveform, a Spectrogram or a Loudness node: zoom and move along the sound.
- Drag a node to move it. Right-click it for its help, to disable it or to remove it.
- Type r (lowercase) over the editor, or choose Tidy up nodes in the Edit or right-click menu, to line up all nodes along the signal and see them all. Long chains go on several lines. Ctrl+Z puts them back.
- The ? button of a node opens its help.

## Listening
The space bar plays and pauses. The bar at the bottom stops, shows the time and lets you move through the sound. Clicking a Waveform or a Spectrogram also moves there.

## Repeating a part
- Type i where the part starts and o where it ends, while playing or paused, then b or the 🔁 button to repeat it. Change the settings while it goes round.
- Or drag the mouse along the strip above the position bar; both its ends can be moved. A double-click forgets it.
- Without a chosen part, the whole sound is repeated.
- This is only for listening: exports ignore it. To repeat a sound in the result, use a Loop node.

## Undo and projects
- Ctrl+Z undoes, Ctrl+Shift+Z or Ctrl+Y redoes. A whole drag counts as one change.
- Ctrl+N new project, Ctrl+O open, Ctrl+S save.
- Changes not saved yet are copied aside every few seconds. If NodeSound or the computer stops suddenly, the next start offers to recover them.
- If another window or program changed the project meanwhile, for example in a synchronized folder, NodeSound asks before replacing it. To see both versions, save yours under another name.
- If NodeSound stops because of an error, the next start shows a report of it. Help > Error log shows the last ten at any time, also for exports that failed. Nothing is sent: copy a report to hand it over. Your name is taken out of the paths, not the names of your files.
- File > Open recent lists the last ten projects opened or saved. A greyed one has been moved or deleted, or its disk is not connected.
- A project (.nsound) keeps the paths of your files, not the files. Move or copy them together with the project, in the same folders, and it finds them again.
- If files are missing when a project opens, choose a folder: NodeSound looks for them there by name, folders inside included. File > Find missing files does it again at any time.
- If another program changes a sound or a video, NodeSound reads it again when you come back to its window, and before an export.
- File > Collect the project copies the project and all its files into a new folder, to archive it or hand it over. You then work in that copy; the originals stay as they are.

## Information and chapters
- File > Information and chapters: a title, an author, an album or show, a year, a genre and a comment. Players show them; what is empty is not written.
- Type c where a chapter starts, while listening or paused. It is added to the list, where you can name it, correct its time or remove it. Put the first one at 0:00: some players need it.
- The small flags above the playback bar show the chapters. Point at one to read its title, click it to go there.
- Chapters follow the time of the result: if you cut or add sound before them, move them.
- MP3, M4A, Ogg, Opus, AIFF and all videos keep the chapters. WAV and FLAC only keep the information.
- Cover image: choose a JPEG or PNG file, square if possible, from 1400 to 3000 pixels wide. All audio files but WAV keep it; videos do not. The project remembers where the image is, as for sounds: move it with the project.

## Export
- File > Export (Ctrl+E) writes what the Output nodes give: WAV, FLAC, MP3, Ogg Vorbis, Opus, AAC (.m4a) or AIFF.
- NodeSound works at 48 kHz: exporting at 88.2 or 96 kHz makes a larger file, not a better one. In 16 bits, a very faint noise keeps the quietest sounds clean.
- File > Export video (Ctrl+Shift+E) writes what the Video output gives, as MP4 or WebM. Copying the pictures without re-encoding is fast and loses nothing, but the video starts on the key picture before the chosen start.

## Long projects

- A file can last three hours in stereo, six in mono.
- The whole sound is kept in memory. Count about 3 GB of free memory per hour with the Podcast with one voice template, 5 GB with Voice and music. If not enough is left, a message says so: close other programs, or work in several parts.
- A WAV file over 4 GB is written as RF64, which old programs do not read; an AIFF file cannot exceed 4 GB. FLAC keeps the same quality and takes less room.

## Processing several files
- Set your project up on one file, then choose File > Process several files: each chosen file goes through the project in turn and is exported under its own name.
- In place of: the file of the project that each one replaces. Music or a jingle read by other nodes stay the same. If several nodes read this file, they all change.
- Nothing is overwritten: a number is added to a name already taken. A file that cannot be read does not stop the others; a summary tells you at the end.
- Settings in seconds, such as a Trim or the print of a Noise reduction, are the same for all files. A Normalize measures each one separately.
- The cover, author, album, year, genre and comment of the project go into each file, with the name of the file as its title. The chapters do not.
- Video is not processed this way: only the sound of the Output nodes is exported.

## Appearance
The Theme menu changes the colours of the interface. System follows the light or dark setting of your desktop. The choice is remembered.

## Updating NodeSound
- NodeSound never connects to the Internet: it does not tell when there is a new version. Look at the releases page of the project on GitHub.
- Open the NodeSound AppImage with the AppImageUpdate program: it downloads only what changed, and puts the new version beside the old one. Or download the new version yourself.
- Your projects and settings are not in the AppImage: they stay.

## Shortcuts
- a: add a node under the pointer
- m: disable or enable the node under the pointer
- l: add a Splitter under the pointer, in the wire that is there if any
- r: tidy up the nodes
- Ctrl+C, Ctrl+X, Ctrl+V: copy, cut, paste nodes
- Ctrl+D: duplicate nodes
- Delete: remove nodes
- Space: play or pause
- i and o: start and end of the part to repeat
- b: repeat the part or not
- c: add a chapter at the playback position
- F1: this help

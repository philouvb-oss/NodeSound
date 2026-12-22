NodeSound edits sound and video with nodes. Each node does one thing; wires carry the sound from node to node. What reaches an Output node is what you hear and export.

## A first project
- Add an Audio file node and choose a file.
- Add an Output node.
- Drag from the pin of the file to the pin of the output.
- Press the space bar to listen.

## Adding nodes
- Right-click an empty part of the editor and choose a node.
- Or put the pointer on an empty part and type a (lowercase): type some letters of the name, move with the arrows, press Enter. Escape closes the list.
- Or use the Add node menu.

## Wires
- Drag from an output pin to an input pin. An input takes one wire: a new one replaces the old one. An output can feed several inputs.
- Right-click a pin to unplug it.
- Green round pins carry sound, orange square pins carry controls, purple triangles carry pictures. Only pins of the same kind can be wired.
- A wire that would make a loop is refused.

## Controls
An LFO or an Envelope changes a setting over time: the volume of a Gain or an Oscillator, the pitch of an Oscillator, the frequency of a Filter or the position of a Pan.

## Moving around
- Drag the background to move the view; Ctrl and the mouse wheel to zoom.
- Drag a node to move it. Right-click it for its help or to remove it.
- The ? button of a node opens its help.

## Listening
The space bar plays and pauses. The bar at the bottom stops, shows the time and lets you move through the sound. Clicking a Waveform or a Spectrogram also moves there.

## Undo and projects
- Ctrl+Z undoes, Ctrl+Shift+Z or Ctrl+Y redoes. A whole drag counts as one change.
- Ctrl+N new project, Ctrl+O open, Ctrl+S save.
- A project (.nsound) keeps the paths of your files, not the files themselves: do not move or delete them.

## Export
- File > Export (Ctrl+E) writes what the Output nodes give: WAV, FLAC, MP3, Ogg Vorbis, Opus, AAC (.m4a) or AIFF.
- File > Export video (Ctrl+Shift+E) writes what the Video output gives, as MP4 or WebM. Copying the pictures without re-encoding is fast and loses nothing, but the video starts on the key picture before the chosen start.

## Shortcuts
- a: add a node under the pointer
- Space: play or pause
- F1: this help

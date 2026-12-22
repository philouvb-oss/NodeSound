Reads a video file and keeps the part you choose, with its pictures and its sound.

## Outputs
- picture (purple): goes to a Video output.
- sound (green): goes to any sound input.

## Settings
- Choose: picks the video. Another video is first played whole.
- Preview: shows the picture, and follows playback when the node is heard.
- Timeline: drag the left handle to set the start, the right one to set the end. Elsewhere, dragging only looks at a picture, and moves playback if it is inside the selection.
- Start and End: the same two times, in seconds.
- Selected: the length of the chosen part.

## Example
Video picture > Video output picture, and Video sound > Gain > Video output sound.

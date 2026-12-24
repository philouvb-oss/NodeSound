Repeats a sound.

## Inputs and outputs
- in: the sound.
- out: the sound, several times in a row.

## Settings
- Number of times: plays the whole sound 1 to 1000 times.
- Duration: repeats it for this many seconds, up to 3600. The last time is cut where the duration ends.

The repetitions follow each other without a gap. If you hear a click at the join, cut the sound where it is silent with a Trim before this node.

The sound to repeat is computed ahead: after a change before this node, wait while "Computing…" shows. Views placed before this node show no playback position.

## Examples
- Drums > Trim > Loop (8 times) > Output: a whole part from one bar.
- Music > Loop (duration of the video) > Fade > Mixer: background music as long as needed.

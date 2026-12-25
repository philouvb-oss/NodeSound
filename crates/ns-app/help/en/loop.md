Repeats a sound.

## Inputs and outputs
- in: the sound.
- out: the sound, several times in a row.

## Settings
- Number of times: plays the whole sound 1 to 1000 times.
- Duration: repeats it for this many seconds, up to 3600. The last time is cut where the duration ends.
- Crossfade: from 0 to 60 seconds, half of the sound at most. The end fades out while the start fades in again: the repetitions blend, and each one lasts a little less. 0.01 s to begin with, enough to avoid a click at the join.

The repetitions follow each other without a gap. For a rhythm, set the Crossfade to 0 if the piece is cut exactly on the bar: even a short one shifts each repetition a little. For an ambience, such as rain or a crowd, try 1 second or more. In projects made before version 0.11, it is 0.

The sound to repeat is computed ahead: after a change before this node, wait while "Computing…" shows. Views placed before this node show no playback position.

## Examples
- Drums > Trim > Loop (8 times) > Output: a whole part from one bar.
- Music > Loop (duration of the video) > Fade > Mixer: background music as long as needed.

Adds silence before and after a sound, to make it start later.

## Inputs and outputs
- in: the sound.
- out: the sound with its silences, longer by as much.

## Settings
- Silence before: seconds before the sound starts, up to 3600.
- Silence after: seconds added after its end, up to 3600. Useful to leave a pause before the next sound of a Concatenate.

Without a sound at its input, it gives nothing.

## Examples
- Voice > Mixer, and Music > Offset (12 s before) > Mixer: the music comes in after 12 seconds.
- Intro > Offset (2 s after) > Concatenate: a pause of two seconds before what follows.

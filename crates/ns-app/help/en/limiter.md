Keeps the sound under a ceiling, whatever comes in, so that it never clips.

## Inputs and outputs
- in: the sound.
- out: the result, at the same time and as long. Both sides are turned down together.

## Settings
- Ceiling: -24 to 0 dB, the level that is never exceeded.
- Release: 1 to 1000 ms, how fast the level comes back after a peak. Short is louder, but can distort bass; long is softer.
- True peak: also holds what is between the samples, which players and lossy formats bring out. The ceiling is then in dBTP, the value that platforms ask for. On for a new node; projects made before version 0.9 keep it off.

It listens 5 ms ahead, so the level is already down when a peak comes. What stays under the ceiling is not changed.

Put it last, just before the Output. Much louder sounds than the ceiling lose their relief: lower them with a Gain first, and keep the limiter for the peaks.

Leave the ceiling at -1 dB or lower when exporting to MP3, AAC, Ogg or Opus: these formats can come out slightly louder than what they were given.

## Example
Mixer > Limiter (-1 dB) > Output.

Brings a whole sound to the level you choose, with a single gain from start to end.

## Inputs and outputs
- in: the sound.
- out: the same sound, louder or softer.

## Settings
- Peak: -24 to 0 dB, the level of the highest sample. Simple and safe, but two sounds with the same peak can seem very different.
- Loudness: -40 to -5 LUFS, how loud the sound seems. Silences do not count. -14 LUFS is common on online platforms, -23 LUFS for television in Europe.

The node shows the gain it applied. In loudness, that gain never takes the peaks above 0 dB: "Held back by the peaks" then shows. Put a Compressor or a Limiter before this node to go further.

The whole sound is computed ahead: after a change, wait while "Computing…" shows. The previous result is heard meanwhile. Silence stays silence, and in loudness a sound too faint to measure is left as it is.

## Examples
- Several voices, each through a Normalize (loudness, -16 LUFS), then a Concatenate: they all seem as loud.
- Mixer > Normalize (peak, -1 dB) > Output: as loud as possible without clipping.

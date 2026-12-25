Brings a whole sound to the level you choose, with a single gain from start to end.

## Inputs and outputs
- in: the sound.
- out: the same sound, louder or softer.

## Settings
- Podcast, Web, TV: set the loudness usually asked for, -16, -14 or -23 LUFS, with the true peak at -1 dBTP or less. Check what your platform asks for.
- Peak: -24 to 0 dB, the level of the highest sample. Simple and safe, but two sounds with the same peak can seem very different.
- Loudness: -40 to -5 LUFS, how loud the sound seems. Silences do not count. -14 LUFS is common on online platforms, -23 LUFS for television in Europe.
- Hold the peaks: in loudness, a limiter lowers the peaks so that the loudness is reached without exceeding this true peak. The node shows by how much the highest one was lowered: beyond about 6 dB, listen to the result, and put a Compressor before it if it sounds crushed. Off in projects made before version 0.9, which keep their sound.

The node shows the gain it applied. In loudness without holding the peaks, that gain never takes them above 0 dB. "Held back by the peaks" shows when the loudness is not reached. Put a Compressor before this node to go further.

The whole sound is computed ahead: after a change, wait while "Computing…" shows. The previous result is heard meanwhile. Silence stays silence, and in loudness a sound too faint to measure is left as it is.

## Examples
- Several voices, each through a Normalize (loudness, -16 LUFS), then a Concatenate: they all seem as loud.
- Mixer > Normalize (peak, -1 dB) > Output: as loud as possible without clipping.
- Mixer > Normalize (Podcast) > Loudness > Output: an episode ready to publish. Nothing after it should change the level.

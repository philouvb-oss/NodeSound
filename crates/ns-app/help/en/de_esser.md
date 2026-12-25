Softens the "s", "sh" and "z" of a voice when they hiss too much.

## Inputs and outputs
- in: the sound.
- out: the result. Both sides are turned down together.

## Settings
- Frequency: 2000 to 12000 Hz, where the hissing starts. It is often around 5000 to 6000 Hz for a deep voice, 6000 to 8000 Hz for a high one.
- Threshold: -80 to 0 dB, the level of these highs above which it acts.
- Reduction: 0 to 24 dB, the most it turns the highs down.

Only the highs go down, and only while there are too many: the rest of the voice does not change.

To set it, lower the threshold until the "s" become soft. If the voice seems to lisp, raise it again or lower the reduction. A Spectrogram shows where the "s" are: bright patches at the top.

Put it after a Compressor, which often makes the "s" louder.

## Example
Audio file of a voice > Noise gate > Compressor > De-esser > Output.

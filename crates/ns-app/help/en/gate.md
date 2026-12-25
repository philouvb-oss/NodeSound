Turns down what is quiet, such as breath and background noise between sentences.

## Inputs and outputs
- in: the sound.
- out: the result, at the same time and as long. Both sides are turned down together.

## Settings
- Threshold: -80 to 0 dB, the level from which it opens and lets the sound through. It closes again 6 dB lower, so that it does not flutter.
- Reduction: 0 to 80 dB, how much it turns the sound down when closed. 80 dB is practically silence.
- Attack: 0.1 to 200 ms, the time it takes to open.
- Hold: 10 to 2000 ms, how long it stays open once the sound is too quiet. Longer, it does not close between two words.
- Release: 0.1 to 2000 ms, the time it takes to close.

It listens 5 ms ahead: with an attack of 5 ms or less, the start of words is whole.

To set it, raise the threshold until the noise goes down between sentences, then lower it a little if the ends of words are cut. About 20 dB of reduction sounds more natural on a voice than silence.

The noise under the voice stays: a gate only acts when nobody speaks. A Noise reduction before it takes care of that. Put it before a Compressor, which would raise the noise.

## Example
Audio file of a voice > Noise gate (threshold -45 dB, reduction 20 dB) > Compressor > Output.

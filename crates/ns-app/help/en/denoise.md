Removes the background noise of a voice, even while it speaks: a fan, a computer, traffic, a noisy room.

## Inputs and outputs
- input: the voice.
- output: the clean voice, at the same time and with the same duration.

## Setting
- Strength: from 0 to 100 %. At 0 %, nothing changes; at 100 %, as much noise as possible is removed. Lower it if the voice sounds muffled or if the background seems to vanish too suddenly between words: a little noise left often sounds more natural.

This node recognizes the voice and removes the rest. Do not use it on music, accompanied singing or an ambience: it damages them. It hardly lowers a steady, high hiss.

It works on your computer, without the Internet. The whole sound is computed ahead: after a change, wait while "Computing…" is shown. The previous result is heard meanwhile.

Put it first, right after the file: a Compressor before it would raise the noise. The best cure is still a microphone close to the mouth in a quiet room.

## Example
Audio file of a voice > Noise reduction (90 %) > Noise gate > Compressor > Output.

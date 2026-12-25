Removes the background noise of a sound, even while someone speaks. Two modes: Voice, the simplest, and Print, for a steady noise.

## Inputs and outputs
- input: the sound.
- output: the clean sound, at the same time and with the same duration.

## Voice mode
It recognizes the voice and removes the rest: a fan, a computer, traffic, a noisy room.
- Strength: from 0 to 100 %. At 0 %, nothing changes; at 100 %, as much noise as possible is removed. Lower it if the voice sounds muffled or if the background seems to vanish too suddenly between words: a little noise left often sounds more natural.

Do not use it on music, accompanied singing or an ambience: it damages them. It hardly lowers a steady, high hiss: use the Print mode for that.

## Print mode
It learns the noise from a part where it is alone, then lowers it everywhere. It suits a hiss, a hum or a fan that does not change, and music too.
- Find a moment without speech, half a second or more. While listening, type i where it starts and o where it ends, then click Take the chosen part. Leave a few seconds of silence at the start of your recordings: it is the best place.
- Noise alone from … to: this part, in seconds of the sound that comes in. You can type these times too. Without a part, or if it is too short, the sound does not change.
- Reduction: from 0 to 40 dB, how much the noise is lowered. 10 to 20 dB is often enough; higher, the sound may become metallic.
- Sensitivity: from 0 to 12 dB. Raise it if some twinkling noise is left; lower it if the voice loses its details or the ends of its words.

Once the print is taken, you can forget the part in the transport bar: the node keeps its times. If you cut the start of the sound before this node, take the print again.

The whole sound is computed ahead, on your computer and without the Internet: after a change, wait while "Computing…" shows. The previous result is heard meanwhile.

Put it first, right after the file: a Compressor before it would raise the noise. The best cure is still a microphone close to the mouth in a quiet room.

## Examples
- Audio file of a voice > Noise reduction (Voice, 90 %) > Noise gate > Compressor > Output.
- Old tape > Noise reduction (Print, 12 dB) > Equalizer > Output.

Turns music down while somebody speaks, and up again afterwards.

## Inputs and outputs
- music: the sound to turn down.
- voice: the sound it listens to. It is not in the result.
- out: the music alone, turned down under the voice and as long as before.

Also wire the voice to a Mixer, with the music that comes out of this node.

## Settings
- Threshold: -80 to 0 dB, the level of the voice from which the music goes down.
- Reduction: 0 to 80 dB, how much the music goes down.
- Attack: 0.1 to 200 ms, the time it takes to go down. Up to 100 ms, it starts early enough to be down when the voice starts.
- Hold: 10 to 2000 ms, how long the music stays down after the voice. Longer, it does not come up between two sentences.
- Release: 0.1 to 2000 ms, the time it takes to come up again.

If the music goes down when nobody speaks, raise the threshold, or put a Noise gate on the voice first.

## Example
Audio file of a voice > voice input of Ducking and Mixer. Audio file of music > music input of Ducking > Mixer > Output.

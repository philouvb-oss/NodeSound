Makes a sound louder or quieter.

## Inputs and outputs
- in: the sound.
- volume (control): changes the level over time.
- out: the result.

## Settings
- Level: -60 to 24 dB. 0 dB changes nothing, -6 dB is about half the amplitude.
- Control amount: 0 to 100 %, how much the volume follows its control. Shown when that input is wired.

Too much gain makes the sound clip: check it with a Meters node.

## Example
Audio file > Gain > Output, with an LFO on the volume for a tremolo.

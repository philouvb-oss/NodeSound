Removes part of the frequencies of a sound (12 dB per octave).

## Inputs and outputs
- in: the sound.
- frequency (control): moves the frequency over time.
- out: the result.

## Settings
- Low-pass keeps the lows, High-pass the highs, Band-pass what is around the frequency, Notch removes what is around it.
- Frequency: 20 to 20 000 Hz.
- Resonance (Q): 0.1 to 20. High values stress the frequency and narrow the band.
- Sweep (octaves): -4 to 4, how far the control moves the frequency. Shown when that input is wired.

## Example
Oscillator (saw) > Filter (low-pass), with an LFO on the frequency: a classic synthesizer sweep.

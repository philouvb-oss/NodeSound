Measures how loud the sound seems, as platforms and broadcasters do. The sound goes through unchanged.

## Inputs and outputs
- in: the sound.
- out: the same sound.

## Display
- Whole sound: the integrated loudness, in LUFS. It is the value that platforms ask for. Silences and quiet passages do not count.
- Range (LRA): the difference between the quiet and the loud passages, in LU. A voice for a podcast is comfortable under about 8 LU. It takes at least 3 seconds of sound, and means little under a minute.
- True peak: the highest level, between samples too, in dBTP. In red above 0 dB. Stay at -1 dBTP or less to export as MP3, AAC, Ogg or Opus.
- Short-term and momentary: the loudness of the last 3 seconds and the last 0.4 seconds, at the playback position, then the highest of the whole sound.
- The curve is the short-term loudness over time, the horizontal line that of the whole sound. Click on it to move playback there.
- − and + buttons: zoom out or in around the playback position. Shift+Ctrl+mouse wheel: zoom under the mouse. Shift+mouse wheel, or Shift and two fingers on a touchpad: go forward or back. Double-click: show everything again.
- When zoomed, the view follows playback; the line under the times tells which part of the sound is shown.

## Usual values
- Podcasts: -16 LUFS.
- Music and video on the web: -14 LUFS.
- European television (EBU R 128): -23 LUFS.

To reach one of them, use the presets of a Normalize node.

## Example
Mixer > Loudness > Output, to check a podcast before exporting it.

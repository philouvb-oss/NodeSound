From recording your voice to a file ready to publish, in seven steps. You can keep this window open beside your work.

## 1. Start from a template
An empty editor offers templates. Click Podcast with one voice.
![start]
Each box is a node: it does one thing. The sound comes in on the left, follows the wires and reaches the Output, on the right. That is what you will hear and export.

## 2. Give it your voice
In the Audio file node, click Choose… and take your recording.
![voice]
No recording yet? Click 🎤 at the bottom, then Record. Speak, then click Stop: your take comes in a new Audio file node. Pull a wire from its output to the input of Noise reduction: it replaces the old one. Then remove the node left empty.

Save your project right now: Ctrl+S.

## 3. Listen and adjust
The space bar starts and pauses the sound. If a node shows "Computing…", wait a moment.
![listen]
- Type i where a sentence starts and o where it ends, then b: it repeats while you adjust.
- The voice sounds muffled? Lower the Strength of the Noise reduction.
- Ends of words are missing? Lower the Threshold of the Noise gate.
- Put the pointer on a node and type m: you hear the sound without it. Type m again to bring it back.

## 4. Cut the start and the end
Right-click an empty part, then choose Trim. Pull a wire from Audio file to Trim, and another from Trim to Noise reduction.
![cut]
Set how many seconds to remove at the start and at the end.

To remove a part in the middle, wire the file to two Trims: one keeps what comes before, the other what comes after. Wire them in order to a Concatenate, then wire that to Noise reduction.

## 5. Add music
Choose the Voice and music template instead: File > New from a template. The file at the top is your voice, the one at the bottom the music.
![music]
The Ducking lowers the music as soon as you speak. Its Reduction tells by how much. If the music lasts longer than the voice, shorten it with a Trim, then a Fade.

## 6. Title, cover and chapters
Open File > Information and chapters. Give a title and an author, and choose a square cover image.
![chapters]
For the chapters, listen to your episode and type c where each one starts. Then name them in the list. Put the first one at 0:00.

## 7. Export
Press Ctrl+E. Take the mp3 format: it plays everywhere, and keeps the cover and the chapters. In stereo, 128 kbit/s is enough for a voice.
![export]
Click Export…, choose a name, and your episode is ready.

## What next?
- The ? button of a node explains all its settings.
- For the next episode, open this project, save it under another name and change the file: your settings stay.
- The General help describes the rest.

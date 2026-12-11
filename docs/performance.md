---
title: Performance and visualizations
---

# Performance and visualizations

These are in **Preferences › Visualizations**.

![Preferences › Visualizations](images/performance.jpg)

## Frame rates

**Performance** sets how often the waveform, spectrum and vinyl redraw: Potato, Performance, Normal, Quality or High Quality. Higher is smoother; lower saves CPU and battery. **Advanced** sets the spectrum and the vinyl each by itself, which makes the preset Custom.

## Dynamic performance adjustment

On by default. Openbar5000 then draws only as fast as your computer can easily spare, so it never competes with a game or another demanding program:

- **It starts gently.** For the first moments after it opens, the waveform, spectrum and vinyl draw at 30 fps at most. Once the computer has had plenty of room to spare for about twenty seconds, they go up to the frame rates you chose, a step at a time.
- **It backs off a step at a time.** The steps are 120, 60, 30 and 15 fps. When the graphics card or the processor stays near its limit (80% for the graphics card, 90% for the processor), or memory runs short, each frame rate drops one step within a few seconds: 120 fps to 60. Only if the computer is at its very limit (the graphics card almost fully busy, say) does it drop a second step, to 30. A busy computer that the first step relieves stays there.
- **It comes back slowly.** It goes back up one step at a time, and only after things have stayed calm for a while. If a step up is undone straight away (say a game is still running), it waits longer before trying again, up to five minutes.
- **It doesn't flicker.** A load that's busy but not at its limit holds the frame rate where it is, so it doesn't keep going up and down.

A note in Preferences says when it's holding back, and why. A short flicker of activity never counts: it looks at the last few seconds, not a single moment.

Turn it off to keep the frame rates you chose from the start, whatever else is running. Turning it back on starts over gently, as when the app opens.

## Show the waveform and spectrum

On by default. Turn it off if you'd rather not have them: the waveform, the spectrum and the cover beside them are hidden (the cover is still in the ART tab), and the bottom becomes one slim bar with the seek bar and the playback controls, giving its room to the panels above. Neither is worked out or drawn, which saves CPU and GPU. To remove the panels altogether, use **View › Edit Layout**.

## The spectrum analyzer

**Preferences › Spectrum Analyzer** sets the range of notes shown, the tuning (A4 pitch), the loudness range, and how the peaks fall.

## Next

- [Integrations](integrations.md)

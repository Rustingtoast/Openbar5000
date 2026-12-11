---
title: Themes
---

# Themes

Choose a theme in **Preferences › Appearance**: Dark, Light, One Dark, Dracula, a high-contrast theme, and any you've made.

![Preferences › Appearance: the themes, built in and your own](images/theme-list.jpg)

## Make your own

- **New Theme** makes a copy of the theme in use, to change in the theme editor.
- **Delete Theme** removes one of your own.

## Themes as CSS files

A theme can be saved as a small CSS file, to share it or edit it in a text editor:

- **Download Example CSS** saves `example.css`, with every colour explained. It's the easiest place to start.
- **Export CSS** saves the theme in use.
- **Import CSS** adds a theme from a file.
- **Themes Folder** opens the folder where themes are kept. CSS files you drop in there show up as themes too.

A theme file looks like this:

```
:root {
  --theme-name: "My Theme";
  --bg-base: #1b1b1b;
  --bg-raised: #252525;
  --bg-sunken: #141414;
  --text-primary: #e8e8e8;
  --text-muted: #9a9a9a;
  --accent: #c97a26;
  --accent-text: #ffffff;
  --waveform-unplayed: #555555;
  --spectrum-bar: #c97a26;
}
```

What each colour is for:

- **--bg-base**: the window behind everything.
- **--bg-raised**: panels, menus and dialogs.
- **--bg-sunken**: fields, lists and cards set into a panel.
- **--text-primary**: most text.
- **--text-muted**: secondary text, like artists, hints and times.
- **--accent**: highlights: the playing song, selections, sliders and buttons.
- **--accent-text**: text drawn on the accent colour.
- **--waveform-unplayed**: the part of the waveform still to play.
- **--spectrum-bar**: the spectrum analyzer's bars.

Colours are hex codes: `#rrggbb` or the short `#rgb`. Only the name and these colours are read. Anything else in the file is ignored, so a theme file can't do anything but set colours. A colour left out is taken from the theme in use when you import.

## App icons

![Preferences › Appearance › Icon: holiday logos and the app icons to choose from](images/icons.jpg)

**Preferences › Appearance › Icon** offers eight app icons, with holiday versions that follow the calendar, and Pride flags. **Preview** shows them big; you can also pin one version to always show.

## Next

- [Statistics and your year in review](statistics.md)

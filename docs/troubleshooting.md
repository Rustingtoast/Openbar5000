---
title: Troubleshooting
---

# Troubleshooting

## If it crashes

A window opens with a report of what happened: the version and system, the error, and the last lines of the log.

1. Click **Report on GitHub**. It copies the report and opens a new issue.
2. Paste the report in, and add what you were doing, if you remember.

The report can contain file names from your music library, so look it over before posting. **Copy Report** copies it without opening GitHub, and **Restart Openbar5000** starts it again.

## Where your settings live

Your settings, playlists, statistics and themes are kept in:

- **Windows**: `%APPDATA%\Openbar5000`
- **macOS**: `~/Library/Application Support/Openbar5000`
- **Linux (Flatpak)**: `~/.var/app/io.github.rustingtoast.Openbar5000/config/openbar5000`
- **Linux (outside Flatpak)**: `~/.config/openbar5000`

Crash reports are saved there too, in `crash-reports`, the newest ten kept.

## It's slow or uses a lot of CPU

- Pick a lower **Performance** preset in **Preferences › Visualizations**.
- Keep **Dynamic performance adjustment** on.
- Turn off **Show the waveform and spectrum**, or remove panels you don't use with **View › Edit Layout**.

See [Performance and visualizations](performance.md).

## Still stuck?

[Open an issue](https://github.com/Rustingtoast/Openbar5000/issues) and say what happened.

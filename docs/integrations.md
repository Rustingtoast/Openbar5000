---
title: Integrations
---

# Integrations

## Media keys and the system's player controls

Your keyboard's play, pause, next and previous keys work, and Openbar5000 shows in your system's media controls: the Windows media overlay, macOS's Now Playing, and MPRIS on Linux.

## Discord

Openbar5000 can show what you're listening to on your Discord profile. Turn it on in **Preferences › Integrations**.

It needs a Discord application's ID:

1. Go to the [Discord Developer Portal](https://discord.com/developers/applications) and log in.
2. Click **New Application**, name it (for example "Openbar5000") and create it.
3. Copy its **Application ID** from the General Information page.
4. Paste it into **Client ID** in Preferences and check **Enable Discord Rich Presence**. The status says "Connected" once Discord is found.

## Now playing in OBS

Openbar5000 can keep what's playing in a small JSON file for a stream overlay: artist, album, title, track number, times and the song's folder. It's the same format as foobar2000's foo_np_simple, so overlays made for that work as they are.

1. In **Preferences › Integrations › Now playing file (OBS)**, click **Choose** and pick the overlay's `nowplaying.json`.
2. In OBS, add the overlay's HTML file as a **Browser** source (Local file).

## Next

- [Troubleshooting](troubleshooting.md)

---
title: Integrations
---

# Integrations

## Media keys and the system's player controls

Your keyboard's play, pause, next and previous keys work, and Openbar5000 shows in your system's media controls: the Windows media overlay, macOS's Now Playing, and MPRIS on Linux.

## Global hotkeys

Global hotkeys control the player from any program, a game included, even when Openbar5000's window is in the background. Set them in **Preferences › Integrations › Global hotkeys**: click an action's field, then press the keys.

- The actions: Play / Pause, Stop, Next, Previous, Forward 10 s, Back 10 s, Volume up, Volume down, and Show the window.
- A combination needs Ctrl, Alt, Shift or the Windows/Command key, so a hotkey doesn't take a letter away from your typing. F13–F24 and Pause work on their own.
- **Backspace** clears a hotkey; **Escape** leaves it as it was.
- If another program already uses the combination, or another action has it, the field says so.

They work on Windows, macOS and Linux with X11. A Wayland desktop doesn't let programs set global hotkeys: there, make a shortcut in the desktop's own keyboard settings that runs `playerctl play-pause` (or `next`, `previous`), which reaches Openbar5000 through MPRIS.

## Discord

Openbar5000 can show what you're listening to on your Discord profile. Turn it on in **Preferences › Integrations**.

It needs a Discord application's ID:

1. Go to the [Discord Developer Portal](https://discord.com/developers/applications) and log in.
2. Click **New Application**, name it (for example "Openbar5000") and create it.
3. Copy its **Application ID** from the General Information page.
4. Paste it into **Client ID** in Preferences and check **Enable Discord Rich Presence**. The status says "Connected" once Discord is found.

## Last.fm

[Last.fm](https://www.last.fm) keeps a record of everything you listen to, across all your players and devices, and turns it into charts and recommendations. Adding each song you play to it is called **scrobbling**.

Openbar5000 keeps its own statistics either way (see [Statistics](statistics.md)). Last.fm is an extra, for those who want their listening on their Last.fm profile as well.

1. Open **Preferences › Integrations › Last.fm** and press **Connect to Last.fm…**.
2. Last.fm opens in your browser. Log in there if you need to, and press **Yes, allow access**. Your password stays on Last.fm's page: Openbar5000 never sees it.
3. Back in Openbar5000, the status says "Connected as …" by itself.

From then on:

- The song playing shows as **now playing** on your profile.
- A song counts as played once you've heard half of it, or four minutes, whichever comes first. This is the same moment Openbar5000 counts a play. Songs of 30 seconds or less, and songs without an artist or title, aren't sent, because Last.fm doesn't take them.
- **Offline?** Plays are kept and sent once Last.fm can be reached, even after you quit and start again. The status shows how many are waiting.

**Disconnect** stops sending and forgets the plays that are still waiting. Openbar5000's own statistics stay as they are. You can also take the permission back on Last.fm, in Settings › Applications.

Downloads from the project's releases come ready to connect. If you built Openbar5000 yourself, it asks for an **API key** and **secret** of your own. Make them at [last.fm/api/account/create](https://www.last.fm/api/account/create): any name works, and the callback URL can stay empty.

## Now playing in OBS

Openbar5000 can keep what's playing in a small JSON file for a stream overlay: artist, album, title, track number, times and the song's folder. It's the same format as foobar2000's foo_np_simple, so overlays made for that work as they are.

1. In **Preferences › Integrations › Now playing file (OBS)**, click **Choose** and pick the overlay's `nowplaying.json`.
2. In OBS, add the overlay's HTML file as a **Browser** source (Local file).

## Next

- [Troubleshooting](troubleshooting.md)

<h1 align="center">View Bar Spotify</h1>

<p align="center">A now-playing widget that lives inside the <a href="https://github.com/HuhDept/WinRust">WinRust</a> taskbar.</p>

<p align="center"><img src="docs/demo.gif" alt="The widget opening in the taskbar, showing the preview card, changing track, seeking, changing volume and switching styles"></p>

> [!IMPORTANT]
> This is a mod for WinRust, not a standalone app. **[WinRust](https://github.com/HuhDept/WinRust) must be installed.**

## Features

- Appears when music starts and leaves after 30 seconds of silence (adjustable).
- Play, pause, skip, seek, shuffle and repeat.
- Volume control for the player only, not for the whole system.
- Matches your WinRust style, colors and font, or uses a Glass look.
- Takes its accent color from the album art.
- Works on up to four monitors and shrinks when the bar runs out of room.
- Spotify comes first; browsers and other media players show up when it is not playing.
- Optional 3D backdrop: a player on your desktop, behind the windows.

<p align="center"><img src="docs/preview.png" alt="Preview card with album art, track details and playback controls"></p>

| Match the bar | Glass | Compact |
|:---:|:---:|:---:|
| <img src="docs/style-bar.png" width="228" alt="Widget in the bar's own style"> | <img src="docs/style-glass.png" width="228" alt="Widget in the Glass style"> | <img src="docs/style-compact.png" width="228" alt="Widget in compact mode"> |

## Requirements

- [WinRust](https://github.com/HuhDept/WinRust) with **topbar** and **rust-search**. The 3D backdrop also needs **rust-explorer**, which provides the WinRust desktop.
- Windows 11 x64. Windows 10 (version 2004 or later) should work but is untested.

## Install

1. Install WinRust.
2. Download `View-Bar-Spotify.zip` from [Releases](https://github.com/jefimdev/view-bar-spotify/releases) and extract it. Nothing else is needed.
3. Open PowerShell in the extracted folder and run:

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

Do not run it as administrator. The program is not digitally signed, so Windows may show a warning.

WinRust starts the widget every time you sign in. To open or close it yourself, press `Win+R` or use any terminal:

| Command | Result |
|---|---|
| `viewbar` | Open the widget and, if enabled, the backdrop |
| `viewbar off` | Close everything |

To update, also from version 1, download the latest version and run the script again. Your settings are kept.

<details>
<summary>Build it yourself</summary>

Clone this repository and run the same `install.ps1`. Without the ready `app` folder it builds from `src`, which needs [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and an internet connection for a few packages from crates.io. `cargo test` runs the tests, `pack.ps1` makes the release zip and `fx/compilar.sh` rebuilds the effects after a change in `fx/fundo.hlsl` (needs the Windows SDK).

</details>

## Usage

| Action | Result |
|---|---|
| Hover | Open the preview card |
| Scroll | Change the player volume |
| Click the progress line | Seek |
| Click the cover or title | Open the player |
| Drag | Move the widget along the bar |
| Right-click | Settings |

| Shortcut | Result |
|---|---|
| `Ctrl+Alt+S` | Show or hide the widget |
| `Ctrl+Alt+Up` / `Ctrl+Alt+Down` | Player volume |

To change a shortcut, add any of these lines to `%LOCALAPPDATA%\WinRust\spotify-widget\settings.ini` (create the file if it is not there) and restart the widget:

```ini
hotkey_toggle=Ctrl+Alt+S
hotkey_volume_up=Ctrl+Alt+Up
hotkey_volume_down=Ctrl+Alt+Down
```

## 3D backdrop

<p align="center"><img src="docs/backdrop.jpg" alt="3D player on the desktop with the track title in glossy 3D letters, a ring of text around it, album art and controls"></p>

Right-click the widget and choose **3D backdrop**: calm, strong, still (no motion and no music video) or off (the default). **Background** and **Title effect** are in the same menu.

- Buttons, seeking and scroll for volume work right on the desktop. Drag an empty part of the panel to move it.
- The track title gets a neon, flame or glossy effect that glows with the volume of the music. Choose one, a new one every track, or none.
- **Customize…**, also opened by right-clicking the panel, sets sizes, positions, colors, opacity, picture fit, blur, ring text, spheres, clock and how dark the music video is. Changes show right away.
- **Music video** fills the background. When the track has a video in the Spotify app, the full video is mirrored live, in time with the music. If Spotify is playing only the audio, the mod presses **Switch to video** for you; if you go back to audio after that, it stays on audio until the next track. For a sharp picture the mod opens Spotify's own miniplayer, enlarges it and parks it at the edge of the screen; it closes when the clip is turned off. Keep the Spotify window open, not minimized. Otherwise the official preview plays if there is one: about 30 seconds, muted, repeating, from Apple's public catalog. Desktop icons are covered while the full video plays.
- Pick what is behind it: scenery, your own picture, the album art in motion or your original background. Your Windows wallpaper setting is never changed.
- While it is on, the widget on the primary taskbar stays in compact mode and opens on hover.
- It shows on the primary monitor and stops drawing while windows cover the desktop.

## How it works

WinRust script mods can only show a line of text on the bar. This mod is a WinRust command mod ([`view-bar-spotify.txt`](view-bar-spotify.txt)) that starts a small program written in Rust, which draws the widget over the bar with Direct2D. The 3D backdrop is drawn by the graphics card with Direct3D 11.

Track details come from the Windows media controls, so no Spotify login is needed. To avoid covering your icons, the widget looks at the taskbar area of the screen while it is visible. The 3D backdrop is a second process inside the WinRust desktop, started only when you turn it on. For the glow it reads the player's volume meter; no sound is recorded.

The full video is shown by Windows itself, like an Alt+Tab thumbnail: nothing is recorded. To find it, the mod reads the layout of the Spotify window through Windows accessibility, and presses its miniplayer and **Switch to video** buttons the same way.

The mod goes online only for the previews. While the backdrop is on and Spotify is not showing a video, it sends the title, the artist and your Windows region to Apple's search. If there is a preview, Windows plays it straight from Apple, about 20 MB per track. Turn **Music video** off to stop this.

It saves only its own settings and a small `errors.log` with error types and no track names. Like any website, Apple sees your IP address.

## Known limits

- The bar must be horizontal and visible: the widget does not appear on vertical or auto-hidden bars, or over full-screen programs. On some WinRust styles, such as Oxid, it shows only the cover.
- Tested on one computer: Windows 11, 1920×1080 at 100% scale, Spotify in Portuguese. Other scales, monitor layouts and languages are supported but were only simulated.
- The full music video depends on the layout of the Spotify window, so a Spotify update can break it. The preview still works.
- Some players, such as Apple Music and TIDAL, may not support volume by scrolling or opening from the widget.
- On keyboards where `AltGr+S` types a character, the first shortcut is `Ctrl+Alt+Home` instead.

If something goes wrong, open an issue with `%LOCALAPPDATA%\WinRust\spotify-widget\errors.log`.

## Uninstall

In the folder you installed from, run (this also deletes the widget's settings):

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1 -Uninstall
```

## Credits

- **[WinRust](https://github.com/HuhDept/WinRust)** by [HuhDept](https://github.com/HuhDept) and its contributors: the taskbar and mod system this project depends on, and the source of the color palettes used to match the bar.
- **View Bar Spotify** by [jefimdev](https://github.com/jefimdev).

This is an independent project, not affiliated with or endorsed by WinRust or Spotify. Spotify is a trademark of Spotify AB. The tracks and artwork in the images are fictional.

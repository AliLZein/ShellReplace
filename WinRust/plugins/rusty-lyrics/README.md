# Rusty lyrics

Two lines of synced Spotify lyrics on the bar: the current line, and the next one dimmed below it.

![Top: the two lines on the bar. Bottom: the frame around them under the mouse, and the card above with the song and more of its lyrics](docs/preview.png)

- Point at them and they get a frame, as wide as the lyrics. Keep the mouse there and a card opens with the song and the lyrics around the current line.
- New lines scroll in, the text slides out of the tray and back into it, and a ♪ sways while nobody sings.
- After a minute of pause the text disappears until you press play. The time is up to you.
- Right-click the lyrics for a menu with the most important settings. **Customize…** opens a window with all of them.
- A left click does nothing, opens Spotify, or pauses: as you choose. The card lets clicks through to whatever is below it.
- Beside View Bar Spotify the lyrics make room as it grows, and come back with it.
- Colours, corners, font and language are the bar's.

It is installed with **topbar** and off at first. Press Alt+Space and run `Rusty lyrics: on`, `Rusty lyrics: off` or `Rusty lyrics: settings`.

![Left: the menu on the lyrics. Right: the settings window](docs/settings.png)

| Setting | Values |
|---|---|
| `show` | `on`, `off` |
| `side` | `right` (beside the tray, or beside View Bar Spotify if that is there), `left` (the left end of the bar) |
| `hide` | after how many seconds of pause the text leaves: `60`, or any other number. `0` is never |
| `hide_no_lyrics` | `off`, or `on`: the text leaves while a song has no lyrics (or there is no internet) |
| `monitors` | `primary`, `all`, `others` |
| `card` | `on`, or `off`: no card under the mouse |
| `click` | what a left click on the text does: `nothing`, `spotify` (opens it), `pause` (pauses, or plays on) |
| `size` | the text's size in percent: `100`, from `60` to `200` |
| `width` | the most room it takes: `360`, from `200` to `600` |
| `lines` | `2`, or `1`: only the current line |
| `offset` | in thousandths of a second. `500`: the lyrics come half a second earlier, `-500`: half a second later |

The file is `%APPDATA%\WinRust\mods\settings\rusty-lyrics.ini`. The menu and the window write there what you pick, and show what the file says. A change takes effect at once, except that after `off` only `Rusty lyrics: on` or the next sign-in starts the program again.

## What it sends

The song comes from Windows' media controls, no Spotify account is involved. While it is on, the artist, title and length of each new song go to [LRCLIB](https://lrclib.net). While it is off, it does not run.

## Good to know

- The bar does not keep room free for the text. With very many open apps their icons can run under it, and under View Bar Spotify beside it. The text gets the mouse there, so they cannot be clicked, and the wheel does not change the volume.
- It shows only on a bar that goes from end to end: not on a vertical bar, and not on a dock (Oxid, Dock, or a bar that fits its content). On the other monitors it needs "A bar on every monitor".
- The menu needs the text to be there. `Rusty lyrics: settings` opens the window at any time.
- Windows' "Animation effects" setting turns the movement off here, too.

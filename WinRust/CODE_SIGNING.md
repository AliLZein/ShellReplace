# Code signing policy

**Status:** WinRust releases are **not code-signed yet**, so Windows SmartScreen may warn about them. We intend to apply to the SignPath Foundation. If accepted, this applies to signed releases:

> Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/)

## Team

| Role | Who |
|---|---|
| Committers (write access) | [Lemxy](https://github.com/Lemxy), [Gh0st2222](https://github.com/Gh0st2222), [theguy000](https://github.com/theguy000), [ValkyrieOS](https://github.com/ValkyrieOS) |
| Reviewers (changes from non-committers) | the committers above |
| Approvers (each signing request) | [Lemxy](https://github.com/Lemxy) |

## Privacy

WinRust has no telemetry, analytics or accounts. It connects to the network only as follows:

| When | Where | What for |
|---|---|---|
| The installer window opens, or you check for updates | GitHub (this repository's releases) | to see whether a newer version exists |
| At boot and daily, once a component is installed | GitHub (this repository's releases) | automatic updates. Turn off with `WinRust.exe autoupdate off` |
| Windows reports that there is no internet, while the WinRust bar runs | TCP connection to `1.1.1.1` or `8.8.8.8`, port 443, no data sent | to check the network icon against reality |
| You open the mod store or install a mod | GitHub (`raw.githubusercontent.com`) | the mod list and mod files |
| You use the app store | GitHub for the app list and block list; the download address given in the app's manifest | to show and install community apps |
| You switch on Rusty lyrics and Spotify plays a song | [LRCLIB](https://lrclib.net) (`lrclib.net`) | the song's artist, title and length, to get its lyrics. Off until you switch it on |
| A mod that you installed asks for data | only the hosts named in the mod's `net:` permission | whatever the mod does |
| You set an upload address for screenshots | that address only | to upload your screenshot. Nothing is sent without it |
| You turn on the weekly `winget upgrade` | the sources configured in winget | to update your apps |

As with any web request, the servers above see your IP address. Their own privacy policies apply, for example [GitHub's](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

Community `.txt` mods run arbitrary commands and can use the network in any way. Read a mod before you install it.

## System changes and removal

What each component changes in Windows is listed in the [README](README.md#what-gets-installed). Components can be removed in the installer or with `WinRust.exe uninstall <name>`. The exception is **purge**, which removes bundled Windows apps and cannot be undone.

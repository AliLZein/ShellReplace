# TopBar (ShellReplace)

A lightweight Windows 11 desktop shell built in Rust and Slint, featuring a custom top bar, dynamic island, dock, app/file launcher, and integrated **WinRust** utility tools. Designed to completely replace the Windows shell (Explorer).

## Features

- **Top Bar & Dynamic Island:** Displays active app info, date/time, battery, keyboard language, system controls, media playback, audio device switching, volume mixer, and hover-triggered drawers.
- **Custom Dock:** Pinned and running apps with active indicators, right-click context menu (pin/unpin, close), and launcher integration.
- **App & File Launcher:** Search across installed apps, Start Menu/Desktop shortcuts, Steam games, local files, web search, and a built-in calculator. Matching supports initials and reordered multi-word queries.
- **Desktop Grid:** Full desktop icon replacement with double-click to open, right-click context menus, drag & drop, rename, delete, recycle bin, wallpaper support, multi-monitor, and auto-arrange.
- **WinRust Integration:** Lists built WinRust utilities from `WinRust\target\release` in the launcher. Utilities start on demand; the separate WinRust TopBar is not started alongside ShellReplace's bar.
- **Coordinated themes:** TopBar includes an Aurora palette, WinRust includes a Forge look, and both include a square, pixel-art-inspired Pixel Duo preset.
- **Lean launcher icons:** Launcher icons are cached at 64px for 36px tiles; desktop icons retain their higher-resolution cache.
- **Auto-Update:** Built into the launcher menu ("Check for Updates"). Fetches from `origin/main`, builds into a separate target dir, replaces the running executable, and restarts.
- **Low Memory Footprint (~18 MB):** Uses Slint's `winit-software` backend to avoid heavy per-window DX12/WGPU swapchain overhead (reduced from ~860–940 MB idle RAM to ~18 MB).

## Build & Run

### 1. Build the workspace

From the root workspace directory:

```powershell
cargo build --release --workspace
```

To also build the optional WinRust launcher utilities:

```powershell
cd .\WinRust
cargo build --release --workspace
cd ..
```

The ShellReplace launcher detects those binaries in `WinRust\target\release`. It does not start them in the background.

### 2. Preview without replacing the shell

Run `topbar.exe` alongside your existing shell (Explorer still runs):

```powershell
.\target\release\topbar.exe
```

Or use the provided launcher script:

```powershell
.\start_shell.bat
```

This lets you test the entire shell (bar, dock, desktop, launcher) without replacing Windows Explorer. You can sign out and back in to return to your normal shell.

### 3. Replace the Windows shell

To make ShellReplace your full shell (replaces Explorer at sign-in):

```powershell
.\install_shell.bat
```

This saves the previous per-user shell value, then sets `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell` to launch `run_hidden.vbs` → `topbar.exe` on sign-in. Sign out and back in to activate.
The hidden launcher starts the shell without waiting on network updates and restarts it if it exits unexpectedly. Restoring the Windows shell stops the restart loop.

To undo:

```powershell
.\restore_shell.bat
```

The restore script returns the previous shell registry value and restores TopBar's saved taskbar state before restarting Explorer. It also asks a built WinRust TopBar to run its own `--restore` path, if present.

Or press Ctrl+Shift+Esc → "Run new task" → `explorer.exe`, then run `restore_shell.bat`.

## Desktop: Double-Click to Open

Double-clicking any desktop icon (file, folder, shortcut, or Recycle Bin) opens it using the same mechanism as Windows Explorer (`ShellExecuteW` with the "open" verb). This works for:

- Executables and shortcuts (`.lnk`)
- Documents (opens in their associated app)
- Folders (opens in Explorer or your file manager)
- Recycle Bin (opens `shell:RecycleBinFolder`)

## Desktop: Clear Icons

Icons are extracted at 256×256 from the Windows shell image cache and cached at 128×128 for crisp rendering on high-DPI displays. The desktop grid uses `image-fit: contain` so icons are never stretched or blurry. Text labels use a white drop-shadow style (white text over a black outline) for readability on any wallpaper.

## Auto-Update

The update system is integrated into the running app:

1. Open the launcher (Win key or click the Start button on the bar).
2. Click **"Check for Updates"** at the bottom of the launcher menu.
3. If a new commit exists on `origin/main`, the app builds it into `target/update/`, replaces `target/release/topbar.exe`, backs up the old exe, kills the running instance, copies the new exe in place, and restarts.

The update runs on a background thread and requires `git` and `cargo`/`link.exe` (MSVC build tools) to be available. The previous `auto_update_shell.bat` script is kept for compatibility but the in-app update is the recommended path.

## What to write in the shell to run the entire thing

To run ShellReplace as your shell, set the Windows registry `Shell` value to launch `run_hidden.vbs`:

```powershell
reg add "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /t REG_SZ /d "wscript.exe \"C:\path\to\ShellReplace\run_hidden.vbs\"" /f
```

Or simply run `install_shell.bat` from the project directory, which does this for you.

The `run_hidden.vbs` script launches `target\release\topbar.exe` in a hidden window so no console flashes on sign-in. It restarts the shell after an unexpected exit; if the executable is missing, it falls back to Explorer.

## Project Structure

```
src/
  main.rs          - App entry point, window lifecycle, global shortcuts
  desktop.rs       - Desktop window management (hide/shift Explorer icons)
  desktop_grid.rs  - Desktop icon grid, wallpaper, multi-monitor, file ops
  win.rs           - Win32 API bindings (icons, shell execute, shortcuts, etc.)
  launcher.rs      - App/file launcher menu
  panel.rs         - Dynamic Island quick settings panel
  tray.rs          - System tray icon support
  mixer.rs         - Per-app volume mixer
  screens.rs       - Screen/monitor info
  system.rs        - Global hotkeys, taskbar visibility
  apps.rs          - Window enumeration and tracking
  calendar.rs      - Calendar popup
  media.rs         - Media playback control
  notices.rs       - Toast notifications
  office.rs        - Office integration
  pins.rs          - Dock pin management
  preview.rs       - File preview
  update.rs        - Auto-update (git fetch + cargo build + replace + restart)
  win.rs           - Low-level Win32 bindings
ui/
  bar.slint        - Top bar, dock, launcher, calendar, volume UI
  desktop_grid.slint - Desktop icon grid UI

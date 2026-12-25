# TopBar (ShellReplace)

A lightweight Windows 11 desktop shell built in Rust and Slint, featuring a custom top bar, dynamic island, dock, app/file launcher, and integrated **WinRust** utility tools.

## Features

- **Top Bar & Dynamic Island:** Displays active app info, date/time, battery, keyboard language, system controls, media playback, audio device switching, volume mixer, and hover-triggered drawers.
- **Custom Dock:** Pinned and running apps with active indicators, right-click context menu (pin/unpin, close), and launcher integration.
- **App & File Launcher:** Fast search across installed apps, Start Menu/Desktop shortcuts, Steam games, local files, web search, and a built-in calculator.
- **WinRust Integration:** Automatically detects and lists sibling WinRust executables inside the launcher when built in the same workspace:
  - **Rust Explorer** (`rust-explorer.exe`)
  - **Rust Settings** (`rust-settings.exe`)
  - **Task Manager (Rust)** (`rtaskmgr-win32.exe`)
  - **WinTools** (`wintools.exe`)
- **Low Memory Footprint (~18 MB):** Uses Slint's `winit-software` backend to avoid heavy per-window DX12/WGPU swapchain overhead (reduced from ~860–940 MB idle RAM to ~18 MB).

## Build & Run

### 1. Build the workspace
From the root workspace directory:

```powershell
cargo build --release --workspace

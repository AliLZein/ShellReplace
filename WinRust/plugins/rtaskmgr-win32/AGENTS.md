# rtaskmgr-win32

The task manager (`Task manager.exe` in the payload). Installed as an IFEO Debugger for `taskmgr.exe`, so every start of Windows'
Task Manager opens this one. Test with `scripts\check.ps1 -p rtaskmgr-win32`. User docs: `README.md`. Most source comments are in Russian.

| File under `src/` | What |
|---|---|
| `main.rs`, `events.rs` | entry point, ETW self-check, and Win32/NWG event loop bindings |
| `app/` (`mod`, `layout`, `mouse`, `clicks`, `columns`, `keyboard`, `menus`, `actions`, `row_actions`, `lifecycle`) | the window: UI state, layout, input, menus, actions, and lifecycle |
| `model/` (`mod`, `rows`, `build`, `order`) | pages, columns, table rows, per-page row construction, and which columns are shown in what order (cells, sort and widths keep the index in `columns()`) |
| `data/` (`mod`, `gather`, `slow`, `cpu`, `refresh`, `warm`, `hints`) | system data: processes, services, startup, history, rules, and diagnostic hints; `gather` is the slow polling (a thread of its own per tick) with `slow` for what is read every few seconds (services, titles, GPU temperature), `cpu` computes CPU usage from kernel counters and `GetProcessTimes`, `refresh` puts its result into `Data` on the UI thread |
| `draw/` (`mod`, `table`, `overlays`, `perf_view`, `perf_layout`, `perf_items`, `perf_names`), `ui/` (`mod`, `canvas`) | painting each page (GDI); theme, fonts, and drawing primitives |
| `perf/` (`mod`, `disk`, `gpu`, `sysinfo`), `gpu.rs`, `hw/` (`mod`, `mem`, `disk`, `gpu`), `net.rs` | PDH counters and static system info; GPUs through DXGI/D3DKMT; SMBIOS, disk, NVML; per-process network through an ETW session |
| `res.rs` | icons, description and publisher of exes (background thread, cached) |
| `startup/` (`mod`, `sources`, `apps`, `boot_log`) | Run keys, Startup folders, Store apps, scheduled tasks, services, StartupApproved toggle, and boot log impact |
| `boost/` (`mod`, `profiles`, `shell`) | the "Boost" page: Game / Work profiles, memory cache, extra shell processes |
| `suspect.rs` | hints about suspicious processes: attention hints, not an antivirus |
| `restart.rs` | "Restart" for the shell's explorer.exe: when it is offered, end and start again in the background |
| `store.rs` | settings, rules and history as plain text under `%APPDATA%\rtaskmgr` |
| `sys/` (`mod`, `process`, `launch`, `diag`, `desktops`) | thin Win32 wrappers: services, priority, cores, suspend, elevation/launch, diagnostics, and virtual desktops |
| `single.rs`, `typeahead.rs`, `tray_icon.rs` | one instance only; letter input on a list; live CPU meter icon and tooltip in the notification tray |

`rs-du.exe` (the disk cleaner, `plugins/rs-du`) is installed next to it and is read by this program as a child process (UTF-8 output over a pipe).

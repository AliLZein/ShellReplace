// What the drop-down's buttons show: networks, devices, notes and themes
use crate::{Bar, Dock, Island, Row};
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::{
    cell::RefCell,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    rc::Rc,
    time::{Duration, Instant},
};

type Theme = (String, [u8; 9]); // background, accent, words: r g b each

const THEME_PRESETS_MARKER: &str = "# shellreplace-presets-v1";

const SCAN_TTL: Duration = Duration::from_secs(4);

struct ScanCache {
    rows: Vec<Row>,
    updated_at: Option<Instant>,
}

thread_local! {
    static CACHE: RefCell<[ScanCache; 2]> = RefCell::new([
        ScanCache { rows: Vec::new(), updated_at: None },
        ScanCache { rows: Vec::new(), updated_at: None },
    ]);
}

// Older themes had no word colour: give them a readable one
fn full(mut c: Vec<u8>) -> Option<[u8; 9]> {
    if c.len() == 6 {
        let v = if c[0] as u32 + c[1] as u32 + c[2] as u32 > 380 { 20 } else { 244 };
        c.extend([v; 3]);
    }
    c.try_into().ok()
}

fn lines(text: &str, key: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|l| l.starts_with(key))
        .and_then(|l| l.split_once(':'))
        .map(|p| p.1.trim().to_string())
}

fn rows_equal(a: &[Row], b: &[Row]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.name == y.name
                && x.detail == y.detail
                && x.connected == y.connected
                && x.secure == y.secure
        })
}

fn scan(view: i32) -> Vec<Row> {
    if view == 1 {
        let now = run("netsh", &["wlan", "show", "interfaces"]);
        let joined = lines(&now, "SSID").unwrap_or_default();
        let all = run("netsh", &["wlan", "show", "networks"]);
        let mut found: Vec<Row> = all
            .split("\nSSID ")
            .skip(1)
            .filter_map(|block| {
                let name = block.lines().next()?.split_once(':')?.1.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                let secure = lines(block, "Authentication").is_some_and(|a| a != "Open");
                let on = name == joined;
                let detail = match (on, secure) {
                    (true, true) => "Connected, secured",
                    (true, false) => "Connected, open",
                    (false, true) => "Secured",
                    _ => "Open",
                };
                Some(Row {
                    name: name.into(),
                    detail: detail.into(),
                    connected: on,
                    secure,
                })
            })
            .collect();
        found.sort_by_key(|n| !n.connected);
        found
    } else {
        let script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-PnpDevice -Class Bluetooth -PresentOnly | ? { $_.InstanceId -like 'BTHENUM\\DEV*' -or $_.InstanceId -like 'BTHLE\\DEV*' } | % { $c = (Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName '{83DA6326-97A6-4088-9453-A1923F573B29} 15').Data; \"$($_.FriendlyName)|$c\" }";
        let mut found: Vec<Row> = run("powershell", &["-NoProfile", "-Command", script])
            .lines()
            .filter_map(|l| {
                let (name, state) = l.rsplit_once('|')?;
                let on = state.trim() == "True";
                Some(Row {
                    name: name.into(),
                    detail: if on { "Connected" } else { "Paired" }.into(),
                    connected: on,
                    secure: false,
                })
            })
            .collect();
        found.sort_by_key(|n| !n.connected);
        found
    }
}

fn file(name: &str) -> PathBuf {
    std::path::Path::new(&std::env::var("APPDATA").unwrap_or_default()).join(name)
}

fn run(program: &str, args: &[&str]) -> String {
    let out = Command::new(program)
        .args(args)
        .creation_flags(0x0800_0000)
        .output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn model(items: Vec<String>) -> ModelRc<SharedString> {
    ModelRc::from(Rc::new(VecModel::from(
        items.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    )))
}

fn rows_model(items: Vec<Row>) -> ModelRc<Row> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

fn set_status(island: &Island, text: &str, busy: bool) {
    island.set_status_text(text.into());
    island.set_busy(busy);
}

fn clear_status_later(weak: slint::Weak<Island>, ms: u64) {
    slint::Timer::single_shot(Duration::from_millis(ms), move || {
        if let Some(island) = weak.upgrade() {
            island.set_busy(false);
            island.set_status_text("".into());
        }
    });
}

fn themes() -> Vec<Theme> {
    let Ok(text) = std::fs::read_to_string(file("topbar_themes.txt")) else {
        return built_in_themes();
    };
    let mut list: Vec<Theme> = text.lines()
        .filter_map(|line| {
            let (name, numbers) = line.split_once('=')?;
            Some((
                name.to_string(),
                full(numbers.split(',').filter_map(|n| n.trim().parse().ok()).collect())?,
            ))
        })
        .collect();
    if !text.lines().any(|line| line.trim() == THEME_PRESETS_MARKER) {
        for theme in built_in_themes() {
            if !list.iter().any(|saved| saved.0 == theme.0) {
                list.push(theme);
            }
        }
    }
    list
}

fn built_in_themes() -> Vec<Theme> {
    [
        ("TopBar - Aurora", [13, 20, 30, 72, 196, 190, 232, 242, 244]),
        ("Pixel Duo", [9, 13, 22, 44, 255, 164, 239, 247, 255]),
    ]
    .into_iter()
    .map(|(name, colors)| (name.to_string(), colors))
    .collect()
}

fn store_themes(list: &[Theme]) {
    let mut text: Vec<String> = list
        .iter()
        .map(|(n, c)| format!("{n}={}", c.map(|v| v.to_string()).join(",")))
        .collect();
    text.insert(0, THEME_PRESETS_MARKER.to_string());
    let _ = std::fs::write(file("topbar_themes.txt"), text.join("\n"));
}

fn store_theme(c: [u8; 9]) {
    let _ = std::fs::write(file("topbar_theme.txt"), c.map(|v| v.to_string()).join(","));
}

fn paint_ui(island: &Island, c: [u8; 9]) {
    island.set_back(Color::from_rgb_u8(c[0], c[1], c[2]));
    island.set_accent(Color::from_rgb_u8(c[3], c[4], c[5]));
    island.set_fore(Color::from_rgb_u8(c[6], c[7], c[8]));
}

fn apply_ui(island: &Island, c: [u8; 9], bar: Option<&Bar>, dock: Option<&Dock>) {
    paint_ui(island, c);
    if let Some(bar) = bar {
        bar.set_back(Color::from_rgb_u8(c[0], c[1], c[2]));
        bar.set_accent(Color::from_rgb_u8(c[3], c[4], c[5]));
        bar.set_fore(Color::from_rgb_u8(c[6], c[7], c[8]));
        bar.set_pixel_art(pixel_palette(c));
    }
    if let Some(dock) = dock {
        dock.set_back(Color::from_rgb_u8(c[0], c[1], c[2]));
        dock.set_accent(Color::from_rgb_u8(c[3], c[4], c[5]));
        dock.set_fore(Color::from_rgb_u8(c[6], c[7], c[8]));
        dock.set_pixel_art(pixel_palette(c));
    }
    let values: Vec<f32> = c.iter().map(|v| *v as f32 / 255.0).collect();
    let shown = island.get_values();
    if shown.row_count() == 9 {
        for (i, v) in values.into_iter().enumerate() {
            shown.set_row_data(i, v);
        }
    } else {
        island.set_values(ModelRc::from(Rc::new(VecModel::from(values))));
    }
}

fn pixel_palette(c: [u8; 9]) -> bool {
    c == [9, 13, 22, 44, 255, 164, 239, 247, 255]
}

fn names(island: &Island, list: &[Theme]) {
    island.set_themes(model(list.iter().map(|t| t.0.clone()).collect()));
}

pub fn setup(island: &Island, bar: &Bar, dock: &Dock) {
    let list = Rc::new(RefCell::new(themes()));
    let bar = bar.as_weak();
    let dock = dock.as_weak();
    let saved: Vec<u8> = std::fs::read_to_string(file("topbar_theme.txt"))
        .unwrap_or_default()
        .split(',')
        .filter_map(|n| n.trim().parse().ok())
        .collect();
    let now = Rc::new(RefCell::new(
        full(saved).unwrap_or([0, 0, 0, 176, 79, 196, 244, 244, 245]),
    ));
    let dirty_theme = Rc::new(RefCell::new(false));
    let notes_buf = Rc::new(RefCell::new(
        std::fs::read_to_string(file("topbar_notes.txt")).unwrap_or_default(),
    ));
    let dirty_notes = Rc::new(RefCell::new(false));

    names(island, &list.borrow());
    apply_ui(island, *now.borrow(), bar.upgrade().as_ref(), dock.upgrade().as_ref());
    island.set_notes(notes_buf.borrow().as_str().into());

    // Flush dirty theme/notes on a gentle background timer instead of per-keystroke/per-drag
    let flush_timer = slint::Timer::default();
    {
        let now = now.clone();
        let notes_buf = notes_buf.clone();
        let dirty_theme = dirty_theme.clone();
        let dirty_notes = dirty_notes.clone();
        flush_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(750),
            move || {
                if *dirty_theme.borrow() {
                    let c = *now.borrow();
                    *dirty_theme.borrow_mut() = false;
                    std::thread::spawn(move || store_theme(c));
                }
                if *dirty_notes.borrow() {
                    let text = notes_buf.borrow().clone();
                    *dirty_notes.borrow_mut() = false;
                    std::thread::spawn(move || {
                        let _ = std::fs::write(file("topbar_notes.txt"), text);
                    });
                }
            },
        );
    }
    // Keep timer alive for the lifetime of the app
    std::mem::forget(flush_timer);

    island.on_noted({
        let notes_buf = notes_buf.clone();
        let dirty_notes = dirty_notes.clone();
        move |text| {
            *notes_buf.borrow_mut() = text.to_string();
            *dirty_notes.borrow_mut() = true;
        }
    });

    // Listing runs on its own thread, ALWAYS replaces the old tab's rows so Wi-Fi never leaks into Bluetooth
    let weak = island.as_weak();
    island.on_select(move |view| {
        let Some(island) = weak.upgrade() else { return };
        island.set_view(view);
        if view != 1 && view != 2 {
            island.set_busy(false);
            island.set_status_text("".into());
            return;
        }
        let slot = view as usize - 1;
        let (cached_rows, fresh) = CACHE.with_borrow(|cache| {
            let entry = &cache[slot];
            let fresh = entry.updated_at.is_some_and(|t| t.elapsed() < SCAN_TTL);
            (entry.rows.clone(), fresh)
        });

        // Always swap the model immediately (even if empty) so Wi-Fi items never show on Bluetooth!
        island.set_items(rows_model(cached_rows));
        if fresh {
            island.set_busy(false);
            island.set_status_text("".into());
            return;
        }

        let label = if view == 1 {
            "Searching Wi-Fi..."
        } else {
            "Searching Bluetooth..."
        };
        set_status(&island, label, true);

        let weak = weak.clone();
        std::thread::spawn(move || {
            let on = is_on(view);
            let _ = weak.upgrade_in_event_loop(move |island| {
                if island.get_radio_on() != on {
                    island.set_radio_on(on);
                }
            });
            let found = scan(view);
            let _ = weak.upgrade_in_event_loop(move |island| {
                let changed = CACHE.with_borrow_mut(|cache| {
                    let entry = &mut cache[slot];
                    let changed = !rows_equal(&entry.rows, &found);
                    entry.rows = found.clone();
                    entry.updated_at = Some(Instant::now());
                    changed
                });
                if island.get_view() == view {
                    if changed || island.get_items().row_count() == 0 {
                        island.set_items(rows_model(found));
                    }
                    set_status(&island, "Updated", false);
                    clear_status_later(island.as_weak(), 900);
                }
            });
        });
    });

    let weak = island.as_weak();
    island.on_radio(move |view, on| {
        if let Some(island) = weak.upgrade() {
            let name = if view == 1 { "Wi-Fi" } else { "Bluetooth" };
            let msg = if on {
                format!("Turning {name} on...")
            } else {
                format!("Turning {name} off...")
            };
            set_status(&island, &msg, true);
        }
        let weak = weak.clone();
        std::thread::spawn(move || {
            switch(view, on);
            CACHE.with_borrow_mut(|cache| {
                if view == 1 || view == 2 {
                    cache[view as usize - 1].updated_at = None;
                }
            });
            std::thread::sleep(Duration::from_millis(1200));
            let _ = weak.upgrade_in_event_loop(move |island| island.invoke_select(view));
        });
    });

    let act_weak = island.as_weak();
    island.on_act(move |view, name, connected| {
        if name == "__open_app__" {
            crate::win::open(if view == 1 {
                "ms-availablenetworks:"
            } else {
                "ms-actioncenter:controlcenter/bluetooth"
            });
            return;
        }
        if view != 1 || name.is_empty() {
            crate::win::open(if view == 1 {
                "ms-availablenetworks:"
            } else {
                "ms-actioncenter:controlcenter/bluetooth"
            });
        } else if connected {
            if let Some(island) = act_weak.upgrade() {
                set_status(&island, "Disconnecting...", true);
            }
            let weak = act_weak.clone();
            std::thread::spawn(move || {
                run("netsh", &["wlan", "disconnect"]);
                CACHE.with_borrow_mut(|cache| cache[0].updated_at = None);
                let _ = weak.upgrade_in_event_loop(|island| {
                    set_status(&island, "Disconnected", false);
                    clear_status_later(island.as_weak(), 1200);
                    island.invoke_select(1);
                });
            });
        } else {
            let ssid = name.to_string();
            if let Some(island) = act_weak.upgrade() {
                set_status(&island, &format!("Connecting to {ssid}..."), true);
            }
            let arg = format!("name={ssid}");
            let weak = act_weak.clone();
            std::thread::spawn(move || {
                let done = Command::new("netsh")
                    .args(["wlan", "connect", &arg])
                    .creation_flags(0x0800_0000)
                    .status();
                let ok = done.is_ok_and(|s| s.success());
                CACHE.with_borrow_mut(|cache| cache[0].updated_at = None);
                let _ = weak.upgrade_in_event_loop(move |island| {
                    if ok {
                        set_status(&island, &format!("Connected to {ssid}"), false);
                        clear_status_later(island.as_weak(), 1500);
                        island.invoke_select(1);
                    } else {
                        set_status(&island, "Opening Wi-Fi settings...", false);
                        clear_status_later(island.as_weak(), 1500);
                        crate::win::open("ms-availablenetworks:");
                    }
                });
            });
        }
    });

    let (weak, all, current, dirty_theme_cb, bar_ref, dock_ref) =
        (island.as_weak(), list.clone(), now.clone(), dirty_theme.clone(), bar.clone(), dock.clone());
    island.on_theme(move |i| {
        if let (Some(island), Some(theme)) = (weak.upgrade(), all.borrow().get(i as usize)) {
            let c = theme.1;
            let theme_name = theme.0.clone();
            *current.borrow_mut() = c;
            *dirty_theme_cb.borrow_mut() = false;
            island.set_chosen(i);
            let bar = bar_ref.upgrade();
            let dock = dock_ref.upgrade();
            apply_ui(&island, c, bar.as_ref(), dock.as_ref());
            set_status(&island, &format!("Theme: {theme_name}"), false);
            clear_status_later(island.as_weak(), 900);
            std::thread::spawn(move || store_theme(c));
        }
    });

    let (weak, current, dirty_theme_cb, bar_ref, dock_ref) =
        (island.as_weak(), now.clone(), dirty_theme.clone(), bar.clone(), dock.clone());
    island.on_tune(move |channel, value| {
        let Some(island) = weak.upgrade() else { return };
        let c = {
            let mut guard = current.borrow_mut();
            guard[(channel as usize).min(8)] = (value.clamp(0.0, 1.0) * 255.0) as u8;
            *guard
        };
        *dirty_theme_cb.borrow_mut() = true;
        let bar = bar_ref.upgrade();
        let dock = dock_ref.upgrade();
        apply_ui(&island, c, bar.as_ref(), dock.as_ref());
    });

    let (weak, all, current) = (island.as_weak(), list.clone(), now.clone());
    island.on_keep(move || {
        let Some(island) = weak.upgrade() else { return };
        let mut all = all.borrow_mut();
        if all.len() < 10 {
            let number = (1..)
                .find(|n| !all.iter().any(|t| t.0 == format!("Mine {n}")))
                .unwrap_or(1);
            let name = format!("Mine {number}");
            all.push((name.clone(), *current.borrow()));
            let snapshot = all.clone();
            island.set_chosen(all.len() as i32 - 1);
            names(&island, &all);
            set_status(&island, &format!("Saved {name}"), false);
            clear_status_later(island.as_weak(), 1200);
            std::thread::spawn(move || store_themes(&snapshot));
        }
    });

    let (weak, all) = (island.as_weak(), list);
    island.on_remove(move || {
        let Some(island) = weak.upgrade() else { return };
        let mut all = all.borrow_mut();
        let i = island.get_chosen();
        if i >= 0 && (i as usize) < all.len() {
            all.remove(i as usize);
            let snapshot = all.clone();
            island.set_chosen(-1);
            names(&island, &all);
            set_status(&island, "Removed theme", false);
            clear_status_later(island.as_weak(), 1200);
            std::thread::spawn(move || store_themes(&snapshot));
        }
    });
}

/// The Wi-Fi (view 1) or Bluetooth (view 2) switch.
fn radio(view: i32) -> Option<windows::Devices::Radios::Radio> {
    use windows::Devices::Radios::{Radio, RadioKind};
    let kind = if view == 1 {
        RadioKind::WiFi
    } else {
        RadioKind::Bluetooth
    };
    let _ = Radio::RequestAccessAsync().and_then(|a| a.join());
    let all = Radio::GetRadiosAsync().and_then(|a| a.join()).ok()?;
    all.into_iter().find(|r| r.Kind().ok() == Some(kind))
}

fn is_on(view: i32) -> bool {
    radio(view).and_then(|r| r.State().ok()) == Some(windows::Devices::Radios::RadioState::On)
}

fn switch(view: i32, on: bool) {
    use windows::Devices::Radios::RadioState;
    if let Some(radio) = radio(view) {
        let _ = radio
            .SetStateAsync(if on {
                RadioState::On
            } else {
                RadioState::Off
            })
            .and_then(|a| a.join());
    }
}

// The preview window only exists while you're looking at it, so it costs no memory otherwise
use crate::{apps, office, system, win, Choice, Preview, Wheel};
use slint::{ComponentHandle, Image, Model, ModelRc, PhysicalPosition, PhysicalSize, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::{cell::RefCell, os::windows::process::CommandExt, path::Path, process::Command, rc::Rc, time::Duration};

thread_local!(static OPEN: RefCell<Option<Preview>> = const { RefCell::new(None) });
thread_local!(static RING: std::cell::Cell<Option<(i32, i32, usize, f32)>> = const { std::cell::Cell::new(None) });
thread_local!(static WHEEL: RefCell<Option<Wheel>> = const { RefCell::new(None) });

/// The file selected in the Explorer window with this handle.
pub fn selected(window: isize) -> Vec<String> {
    // Explorer lists every tab under one window: keep the tab whose folder is in the title
    let script = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; $t=$env:TITLE; $w=@((New-Object -ComObject Shell.Application).Windows() | ? {{ $_.HWND -eq {window} }}); $a=@($w | ? {{ $t -eq $_.LocationName -or $t.StartsWith($_.LocationName + ' - ') -or $t.StartsWith($_.LocationName + ' and ') }}); if($a.Count){{$w=@($a[0])}}; $w | % {{ $_.Document.SelectedItems() }} | % {{ $_.Path }}");
    let out = Command::new("powershell").args(["-NoProfile", "-Command", &script]).env("TITLE", crate::win::title_of(window)).creation_flags(0x0800_0000).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    text.lines().map(str::to_string).filter(|l| !l.is_empty()).collect()
}

pub type Pixels = Option<SharedPixelBuffer<Rgba8Pixel>>;

pub fn decode(path: &str) -> Pixels {
    let picture = image::open(path).ok()?.thumbnail(1400, 900).to_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(picture.as_raw(), picture.width(), picture.height()))
}

fn image_convert(path: &str, format: &str) -> bool {
    let target = Path::new(path).with_extension(format);
    let Ok(mut picture) = image::open(path) else { return false };
    if target.exists() {
        return false;
    }
    if format == "ico" {
        picture = picture.thumbnail(256, 256);
    }
    let saved = if format == "jpg" { picture.to_rgb8().save(&target) } else { picture.to_rgba8().save(&target) };
    saved.is_ok()
}

pub fn close() {
    RING.set(None);
    system::set_showing(false);
    OPEN.with_borrow(|open| open.as_ref().map(|w| w.hide()));
    WHEEL.with_borrow(|open| open.as_ref().map(|w| w.hide()));
    // Freed a moment later, once the window has finished its own event
    slint::Timer::single_shot(Duration::from_millis(50), || {
        OPEN.with_borrow_mut(|open| {
            if open.as_ref().is_some_and(|w| !w.window().is_visible()) {
                *open = None;
            }
        });
        WHEEL.with_borrow_mut(|open| {
            if open.as_ref().is_some_and(|w| !w.window().is_visible()) {
                *open = None;
            }
        });
    });
}

/// The ring of formats, positioned directly above the selected item / cursor on the current monitor.
pub fn wheel(paths: Vec<String>, scale: f32) {
    close();
    let Ok(window) = Wheel::new() else { return };
    let kind = paths.first().map(|p| office::formats(p)).unwrap_or(&[]);
    let files: Vec<String> = paths.into_iter().filter(|p| office::formats(p) == kind).collect();
    let choices: Vec<Choice> = kind
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let angle = (i as f32 / kind.len() as f32) * std::f32::consts::TAU;
            Choice { name: (*name).into(), x: angle.sin() * 94.0, y: -angle.cos() * 94.0 }
        })
        .collect();
    window.set_choices(ModelRc::from(Rc::new(VecModel::from(choices))));
    window.set_label(if kind.is_empty() { "Can't convert this" } else { "Convert to" }.into());
    window.on_dismiss(close);
    let weak = window.as_weak();
    window.on_convert(move |format| {
        let (weak, files, format) = (weak.clone(), files.clone(), format.to_string());
        if let Some(window) = weak.upgrade() {
            window.set_label("Working…".into());
        }
        std::thread::spawn(move || {
            let done = files.iter().filter(|p| if office::formats(p).contains(&"png") { image_convert(p, &format) } else { office::convert(p, &format) }).count();
            let text = format!("Saved {done} of {}", files.len());
            let _ = weak.upgrade_in_event_loop(move |window| {
                window.set_label(text.into());
                slint::Timer::single_shot(Duration::from_millis(1500), close);
            });
        });
    });
    let _ = window.show();
    let size = (280.0 * scale) as i32;
    let (x, y) = apps::cursor();
    let (m_left, m_top, m_width, m_height, _) = win::monitor_at((x, y));

    // Place the wheel directly above the selected item/cursor
    let gap = (12.0 * scale) as i32;
    let px = (x - size / 2).clamp(m_left, (m_left + m_width - size).max(m_left));
    let py = (y - size - gap).clamp(m_top, (m_top + m_height - size).max(m_top));

    window.window().set_size(PhysicalSize::new(size as u32, size as u32));
    window.window().set_position(PhysicalPosition::new(px, py));
    system::set_showing(true);
    // Where the ring really is, for drops
    let at = window.window().position();
    RING.set(Some((at.x + size / 2, at.y + size / 2, kind.len(), scale)));
    WHEEL.set(Some(window));
}

pub fn show(path: String, pixels: Pixels, scale: f32) {
    close();
    let Ok(window) = Preview::new() else { return };
    window.set_name(Path::new(&path).file_name().unwrap_or_default().to_string_lossy().into_owned().into());
    if let Some(pixels) = pixels {
        window.set_picture(Image::from_rgba8(pixels));
        window.set_is_picture(true);
    } else {
        // Only the start of the file is read, however big it is
        use std::io::Read;
        let mut start = Vec::new();
        if let Ok(file) = std::fs::File::open(&path) {
            let _ = file.take(4000).read_to_end(&mut start);
        }
        let text = if start.contains(&0) || start.is_empty() {
            let size = std::fs::metadata(&path).map(|m| m.len() / 1024).unwrap_or(0);
            format!("No preview for this kind of file.\n\nSize: {size} KB\n{path}")
        } else {
            String::from_utf8_lossy(&start).into_owned()
        };
        window.set_body(text.into());
    }
    window.on_dismiss(close);
    let weak = window.as_weak();
    window.on_moved_by(move |dx, dy| {
        if let Some(window) = weak.upgrade() {
            let at = window.window().position();
            window.window().set_position(PhysicalPosition::new(at.x + (dx * scale) as i32, at.y + (dy * scale) as i32));
        }
    });
    let _ = window.show();
    // The scale comes from the bar: a new window doesn't know its own yet
    let (w, h) = ((760.0 * scale) as i32, (540.0 * scale) as i32);
    let (cx, cy) = apps::cursor();
    let (m_left, m_top, m_width, m_height, _) = win::monitor_at((cx, cy));
    window.window().set_size(PhysicalSize::new(w as u32, h as u32));
    window.window().set_position(PhysicalPosition::new(
        m_left + (m_width - w) / 2,
        m_top + (m_height - h) / 2,
    ));
    win::key(0xE8); // unused key: lets Windows allow us to take focus
    apps::focus(system::find("Preview"));
    system::set_showing(true);
    OPEN.set(Some(window));
}

// Filee's way: hold Ctrl, drag files, drop them on a format in the ring
#[derive(Clone, Copy)]
enum Drag {
    Idle,
    Pressed(i32, i32, isize),
    Active,
}
thread_local!(static DRAG: std::cell::Cell<Drag> = const { std::cell::Cell::new(Drag::Idle) });

/// Which format the mouse is over.
fn under_mouse() -> Option<usize> {
    let (cx, cy, count, scale) = RING.get()?;
    let (x, y) = apps::cursor();
    (0..count).find(|i| {
        let angle = (*i as f32 / count as f32) * std::f32::consts::TAU;
        let dx = x as f32 - (cx as f32 + angle.sin() * 94.0 * scale);
        let dy = y as f32 - (cy as f32 - angle.cos() * 94.0 * scale);
        dx * dx + dy * dy < (34.0 * scale) * (34.0 * scale)
    })
}

pub fn drag_tick(scale: f32) {
    let (mouse, ctrl) = system::held();
    let (x, y) = apps::cursor();
    match DRAG.get() {
        Drag::Idle if mouse && ctrl => {
            if let Some(window) = system::explorer() {
                DRAG.set(Drag::Pressed(x, y, window));
            }
        }
        Drag::Pressed(..) if !mouse => DRAG.set(Drag::Idle),
        Drag::Pressed(sx, sy, window) if (x - sx).abs() + (y - sy).abs() > 16 => {
            DRAG.set(Drag::Active);
            std::thread::spawn(move || {
                let paths = selected(window);
                let _ = slint::invoke_from_event_loop(move || {
                    if matches!(DRAG.get(), Drag::Active) && !paths.is_empty() {
                        wheel(paths, scale);
                    }
                });
            });
        }
        Drag::Active => {
            let over = under_mouse();
            WHEEL.with_borrow(|w| {
                let Some(window) = w.as_ref() else { return };
                window.set_hot(over.map_or(-1, |i| i as i32));
                if !mouse {
                    match over.and_then(|i| window.get_choices().row_data(i)) {
                        Some(choice) => window.invoke_convert(choice.name),
                        None => close(),
                    }
                }
            });
            if !mouse {
                DRAG.set(Drag::Idle);
            }
        }
        _ => {}
    }
}

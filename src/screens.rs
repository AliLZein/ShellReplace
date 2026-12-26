// Mirrors the Island and Dock onto any secondary monitors with identical smooth animations
use crate::{apps, desktop, win, Dock, Island};
use slint::{ComponentHandle, Model, PhysicalPosition, PhysicalSize, Timer, TimerMode};
use std::{cell::RefCell, rc::Rc, time::Duration};

pub fn setup(main_island: &Island, main_dock: &Dock) -> impl Fn() -> bool + 'static {
    let extras: Rc<RefCell<Vec<(Island, Dock, String, String)>>> = Default::default();
    let any_mixer_open = Rc::new(std::cell::Cell::new(false));

    let main_island_w = main_island.as_weak();
    let main_dock_w = main_dock.as_weak();
    let extras_ref = extras.clone();
    let mixer_flag = any_mixer_open.clone();

    let mut dock_positions: Vec<Option<(i32, i32, i32, i32)>> = Vec::new();
    let mut island_positions: Vec<Option<(i32, i32, i32, i32)>> = Vec::new();

    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        let (Some(mi), Some(md)) = (main_island_w.upgrade(), main_dock_w.upgrade()) else {
            return;
        };

        let monitors = win::other_monitors();
        let mut list = extras_ref.borrow_mut();

        // Sync count of secondary windows if monitors are plugged/unplugged
        while list.len() > monitors.len() {
            if let Some((i, d, _, _)) = list.pop() {
                let _ = i.hide();
                let _ = d.hide();
            }
            dock_positions.pop();
            island_positions.pop();
        }
        while list.len() < monitors.len() {
            let idx = list.len() + 2;
            let Ok(i) = Island::new() else { break };
            let Ok(d) = Dock::new() else { break };
            let i_name = format!("Island-{idx}");
            let d_name = format!("Dock-{idx}");
            i.set_name(i_name.clone().into());
            d.set_name(d_name.clone().into());

            // Wire dock actions to primary dock so both stay connected
            let md_w = main_dock_w.clone();
            d.on_launch(move |k| {
                if let Some(m) = md_w.upgrade() { m.invoke_launch(k); }
            });
            let md_w = main_dock_w.clone();
            d.on_quit_app(move |k| {
                if let Some(m) = md_w.upgrade() { m.invoke_quit_app(k); }
            });
            let md_w = main_dock_w.clone();
            d.on_menu(move || {
                if let Some(m) = md_w.upgrade() { m.invoke_menu(); }
            });
            let md_w = main_dock_w.clone();
            d.on_add(move || {
                if let Some(m) = md_w.upgrade() { m.invoke_add(); }
            });
            let md_w = main_dock_w.clone();
            d.on_media(move |k| {
                if let Some(m) = md_w.upgrade() { m.invoke_media(k); }
            });
            let md_w = main_dock_w.clone();
            d.on_show_desktop(move || {
                if let Some(m) = md_w.upgrade() { m.invoke_show_desktop(); }
            });

            // Wire island actions to primary island so both stay connected
            let mi_w = main_island_w.clone();
            i.on_media(move |k| {
                if let Some(m) = mi_w.upgrade() { m.invoke_media(k); }
            });
            let mi_w = main_island_w.clone();
            i.on_change(move |v| {
                if let Some(m) = mi_w.upgrade() { m.invoke_change(v); }
            });
            let mi_w = main_island_w.clone();
            i.on_mix(move |idx, v| {
                if let Some(m) = mi_w.upgrade() { m.invoke_mix(idx, v); }
            });
            let mi_w = main_island_w.clone();
            i.on_select(move |v| {
                if let Some(m) = mi_w.upgrade() { m.invoke_select(v); }
            });
            let mi_w = main_island_w.clone();
            i.on_act(move |v, name, conn| {
                if let Some(m) = mi_w.upgrade() { m.invoke_act(v, name, conn); }
            });
            let mi_w = main_island_w.clone();
            i.on_radio(move |v, on| {
                if let Some(m) = mi_w.upgrade() { m.invoke_radio(v, on); }
            });
            let mi_w = main_island_w.clone();
            i.on_noted(move |t| {
                if let Some(m) = mi_w.upgrade() {
                    m.set_notes(t.clone());
                    m.invoke_noted(t);
                }
            });
            let mi_w = main_island_w.clone();
            i.on_theme(move |idx| {
                if let Some(m) = mi_w.upgrade() { m.invoke_theme(idx); }
            });
            let mi_w = main_island_w.clone();
            i.on_tune(move |ch, v| {
                if let Some(m) = mi_w.upgrade() { m.invoke_tune(ch, v); }
            });
            let mi_w = main_island_w.clone();
            i.on_keep(move || {
                if let Some(m) = mi_w.upgrade() { m.invoke_keep(); }
            });
            let mi_w = main_island_w.clone();
            i.on_remove(move || {
                if let Some(m) = mi_w.upgrade() { m.invoke_remove(); }
            });
            let mi_w = main_island_w.clone();
            i.on_toggle_hide(move || {
                if let Some(m) = mi_w.upgrade() { m.invoke_toggle_hide(); }
            });
            let mi_w = main_island_w.clone();
            i.on_open_drawer(move |k| {
                if let Some(m) = mi_w.upgrade() { m.invoke_open_drawer(k); }
            });
            let mi_w = main_island_w.clone();
            i.on_close_drawer(move |r| {
                if let Some(m) = mi_w.upgrade() { m.invoke_close_drawer(r); }
            });
            let mi_w = main_island_w.clone();
            i.on_pick_audio(move |is_out, name| {
                if let Some(m) = mi_w.upgrade() { m.invoke_pick_audio(is_out, name); }
            });
            let mi_w = main_island_w.clone();
            i.on_refresh_audio(move || {
                if let Some(m) = mi_w.upgrade() { m.invoke_refresh_audio(); }
            });
            let mi_w = main_island_w.clone();
            i.on_change_brightness(move |v| {
                if let Some(m) = mi_w.upgrade() { m.invoke_change_brightness(v); }
            });
            let mi_w = main_island_w.clone();
            i.on_clear_notifs(move || {
                if let Some(m) = mi_w.upgrade() { m.invoke_clear_notifs(); }
            });
            let mi_w = main_island_w.clone();
            i.on_tray_click(move |idx, rc| {
                if let Some(m) = mi_w.upgrade() { m.invoke_tray_click(idx, rc); }
            });

            let _ = i.show();
            let _ = d.show();
            list.push((i, d, i_name, d_name));
            dock_positions.push(None);
            island_positions.push(None);
        }

        let (cx, cy) = apps::cursor();
        let mut mixer_open = false;

        for (idx, ((island, dock, i_name, d_name), &point)) in
            list.iter().zip(monitors.iter()).enumerate()
        {
            let m = win::monitor_at(point);
            let (left, top, screen, full_height, work_bottom) = m;

            desktop::keep_everywhere(i_name);
            desktop::keep_everywhere(d_name);

            // Mirror state from primary island & dock so both screens stay in sync.
            // Guard setters so we don't spam Slint redraws every 16ms.
            macro_rules! sync_prop {
                ($dst:expr, $src:expr, $get:ident, $set:ident) => {{
                    let next = $src.$get();
                    if $dst.$get() != next {
                        $dst.$set(next);
                    }
                }};
            }
            sync_prop!(island, mi, get_view, set_view);
            sync_prop!(island, mi, get_left_panel, set_left_panel);
            sync_prop!(island, mi, get_right_panel, set_right_panel);
            sync_prop!(island, mi, get_back, set_back);
            sync_prop!(island, mi, get_fore, set_fore);
            sync_prop!(island, mi, get_accent, set_accent);
            sync_prop!(island, mi, get_hidden, set_hidden);
            sync_prop!(island, mi, get_song, set_song);
            sync_prop!(island, mi, get_artist, set_artist);
            sync_prop!(island, mi, get_playing, set_playing);
            sync_prop!(island, mi, get_time, set_time);
            sync_prop!(island, mi, get_battery, set_battery);
            sync_prop!(island, mi, get_battery_icon, set_battery_icon);
            sync_prop!(island, mi, get_charging, set_charging);
            sync_prop!(island, mi, get_level, set_level);
            sync_prop!(island, mi, get_chosen, set_chosen);
            sync_prop!(island, mi, get_notes, set_notes);
            sync_prop!(island, mi, get_radio_on, set_radio_on);
            sync_prop!(island, mi, get_status_text, set_status_text);
            sync_prop!(island, mi, get_busy, set_busy);
            sync_prop!(island, mi, get_brightness, set_brightness);
            sync_prop!(island, mi, get_has_brightness, set_has_brightness);
            sync_prop!(island, mi, get_awake_on, set_awake_on);
            island.set_mixes(mi.get_mixes());
            island.set_items(mi.get_items());
            island.set_audio_outputs(mi.get_audio_outputs());
            island.set_audio_inputs(mi.get_audio_inputs());
            island.set_notif_list(mi.get_notif_list());
            island.set_tray_items(mi.get_tray_items());
            island.set_themes(mi.get_themes());
            island.set_values(mi.get_values());

            dock.set_apps(md.get_apps());
            sync_prop!(dock, md, get_back, set_back);
            sync_prop!(dock, md, get_accent, set_accent);
            sync_prop!(dock, md, get_fore, set_fore);
            sync_prop!(dock, md, get_pixel_art, set_pixel_art);

            let scale = dock.window().scale_factor();
            let px = |v: f32| (v * scale) as i32;
            let (x, y) = (cx - left, cy - top);
            let on_this_screen = x >= 0 && x <= screen && y >= 0 && y <= full_height;

            // Check THIS specific monitor independently so Monitor 2 hides instantly when covered
            let covered_here = apps::covered(point);

            // Anchor secondary dock at the bottom and animate smoothly via `set_shown`
            let count = md.get_apps().row_count();
            let tall = px(76.0);
            let width = px(count as f32 * 52.0 + 181.0);
            let dock_y = work_bottom - tall - px(4.0);
            let over_dock = on_this_screen
                && x >= (screen - width) / 2
                && x <= (screen + width) / 2;
            let dock_up = !covered_here
                || (over_dock && (cy >= top + full_height - 6 || (dock.get_shown() && cy >= dock_y)));

            dock.set_shown(dock_up);
            desktop::click_through(d_name, !dock_up);

            let d_next = (width, tall, left + (screen - width) / 2, dock_y);
            if dock_positions[idx] != Some(d_next) {
                dock_positions[idx] = Some(d_next);
                dock.window().set_size(PhysicalSize::new(d_next.0 as u32, d_next.1 as u32));
                dock.window().set_position(PhysicalPosition::new(d_next.2, d_next.3));
            }

            // Secondary island hover & smooth open/close
            let is_hidden = island.get_hidden();
            let at_top = on_this_screen && (x - screen / 2).abs() <= px(520.0) / 2 && y <= 8;
            let shown = if is_hidden || covered_here {
                island.get_open() || at_top
            } else {
                true
            };

            let drawers_open =
                island.get_open() && (island.get_right_panel() != 0 || island.get_left_panel() != 0);
            let hover_half_w = if drawers_open {
                px(452.0 / 2.0 + 260.0)
            } else {
                px(452.0) / 2
            };

            let hovering = if island.get_open() {
                let in_strip = on_this_screen && (x - screen / 2).abs() <= px(520.0) / 2 && y <= px(44.0);
                let in_panel = on_this_screen && (x - screen / 2).abs() <= hover_half_w && y <= px(island.get_full() + 14.0);
                shown && (in_strip || in_panel)
            } else {
                shown && on_this_screen && (x - screen / 2).abs() <= px(520.0) / 2 && y <= px(40.0)
            };

            if hovering && !island.get_open() {
                island.set_open(true);
                desktop::click_through(i_name, false);
                desktop::raise(i_name);
            } else if !hovering && island.get_open() {
                island.set_open(false);
                desktop::click_through(i_name, true);
            }

            if island.get_open() && island.get_view() == 5 {
                mixer_open = true;
            }

            let (iw, ih) = (px(940.0), px(460.0));
            let i_next = (iw, ih, left + (screen - iw) / 2, top + if shown { 0 } else { -ih });
            if island_positions[idx] != Some(i_next) {
                island_positions[idx] = Some(i_next);
                island.window().set_size(PhysicalSize::new(i_next.0 as u32, i_next.1 as u32));
                island.window().set_position(PhysicalPosition::new(i_next.2, i_next.3));
            }
        }

        mixer_flag.set(mixer_open);
    });
    std::mem::forget(timer);

    move || any_mixer_open.get()
}

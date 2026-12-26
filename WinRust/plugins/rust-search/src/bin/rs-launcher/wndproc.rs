use crate::*;

pub(crate) unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == winrust_common::style::msg() {
        winrust_common::style::reload();
        SetWindowTextW(h, wide(launcher_title()).as_ptr());
        apply_style(h);
        InvalidateRect(h, null(), 0);
        return 0;
    }
    if m == winrust_common::shortcuts::msg() {
        reload_hotkeys(h);
        return 0;
    }
    match m {
        WM_HOTKEY if wp >= MOD_KEY0 as usize => {
            if let Some(cmd) = st(|s| s.mod_keys.get(wp - MOD_KEY0 as usize).cloned()) {
                run_mod_cmd(&cmd);
            }
            0
        }
        WM_HOTKEY if wp == 3 => {
            store_win::open(h); // id 3: the topbar's Start banner opens the mod store window
            0
        }
        WM_HOTKEY => {
            // id 1 / 4: our search (Alt+Space, Win+S); 2: the topbar asks for Run mode (Win+R). The same key again closes, the other switches.
            let run = wp == 2;
            KillTimer(h, T_DEBOUNCE);
            QUERY_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst); // a search still running has no place in the other card
            if IsWindowVisible(h) != 0 && st(|s| s.ta > 0.0 && s.run == run) { hide(h) } else { show(h, run) }
            0
        }
        WM_ACTIVATE => {
            // Losing the activation for a moment must not close the card at once: its own `fg::force` dance and a
            // window taking the foreground back right after the card appeared both deactivate it for a few
            // milliseconds, and the foreground comes back on its own. Re-check after a delay and close only then, if
            // the card is still open and still not in front (#1829).
            if (wp & 0xffff) as u32 == WA_INACTIVE && st(|s| s.ta > 0.0 && !s.busy && !matches!(s.purge, Some(Purge::Scanning(_) | Purge::Working(_)))) {
                SetTimer(h, T_DEACTIVATE, 200, None);
            }
            0
        }
        WM_TIMER => {
            match wp {
                T_DEBOUNCE => {
                    KillTimer(h, T_DEBOUNCE);
                    refresh(h);
                }
                T_ANIM => step(h),
                mods_rt::T_MODS => mods_rt::tick(),
                T_CARET => {
                    st(|s| s.caret = !s.caret);
                    InvalidateRect(h, null(), 0);
                }
                T_SHORTCUTS => reload_hotkeys(h),
                T_DEACTIVATE => {
                    KillTimer(h, T_DEACTIVATE);
                    // a dialog or a purge in progress holds the card open, exactly as at the WM_ACTIVATE that scheduled this
                    let (blocked, ta) = st(|s| (s.busy || matches!(s.purge, Some(Purge::Scanning(_) | Purge::Working(_))), s.ta));
                    if !blocked && close_after_deactivate(IsWindowVisible(h) != 0, ta, GetForegroundWindow() == h) {
                        hide(h);
                    }
                }
                _ => {}
            }
            0
        }
        WM_CHAR => {
            on_char(h, wp as u16);
            0
        }
        mods_rt::WM_EXPAND => {
            mods_rt::expand(wp);
            0
        }
        0x031D => {
            mods_rt::clipboard_changed(); // WM_CLIPBOARDUPDATE: a mod listens to `on clipboard`
            0
        }
        WM_MODGOT => {
            let got = *Box::from_raw(lp as *mut ModGot);
            mod_got(h, got);
            0
        }
        WM_PURGE => {
            let msg = *Box::from_raw(lp as *mut PurgeMsg);
            if let Some(p) = take_if_current(msg) {
                set_purge(h, Some(p));
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if copy_path_key(wp as u32) => 0,
        WM_KEYDOWN => {
            // A held Enter must not open another prompt or retry a cancelled launch.
            if wp == VK_RETURN as usize && lp & (1 << 30) != 0 && st(|s| s.run) { return 0; }
            if st(|s| s.purge.is_some()) {
                let idle = st(|s| matches!(s.purge, Some(Purge::Confirm { .. } | Purge::Done { .. })));
                match wp as u16 {
                    VK_ESCAPE if idle => close_purge(h),
                    VK_ESCAPE => hide(h), // the work goes on; its result is shown on the next open
                    VK_RETURN => purge_press(h, st(|s| match &s.purge {
                        Some(Purge::Confirm { hot, .. } | Purge::Done { hot, .. }) => *hot,
                        _ => 0,
                    })),
                    VK_LEFT | VK_RIGHT | VK_TAB => {
                        let n = st(|s| purge_buttons(s).len());
                        st(|s| {
                            if let Some(Purge::Confirm { hot, .. } | Purge::Done { hot, .. }) = s.purge.as_mut() {
                                *hot = if n > 1 { 1 - *hot } else { 0 };
                            }
                        });
                        InvalidateRect(h, null(), 0);
                    }
                    _ => {}
                }
                return 0;
            }
            if st(|s| s.menu.is_some()) {
                match wp as u16 {
                    VK_ESCAPE => close_menu(h),
                    VK_RETURN => {
                        let admin = st(|s| s.run) && GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_SHIFT as i32) < 0;
                        run_menu(h, if admin { 1 } else { st(|s| s.menu.as_ref().map_or(0, |m| m.hot)) });
                    }
                    k @ (VK_UP | VK_DOWN) => {
                        st(|s| {
                            if let Some(m) = s.menu.as_mut() {
                                m.hot = if k == VK_DOWN { (m.hot + 1) % m.len } else { (m.hot + m.len - 1) % m.len };
                            }
                        });
                        InvalidateRect(h, null(), 0);
                    }
                    _ => {}
                }
                return 0;
            }
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_MENU as i32) >= 0; // AltGr is Ctrl+Alt: it types letters
            match wp as u16 {
                VK_ESCAPE => {
                    if st(|s| s.rename.is_some()) { end_rename(h, None) } else { hide(h) }
                }
                VK_RETURN => {
                    if st(|s| s.rename.is_some()) { finish_rename(h) } else if let Some(ctrl) = st(|s| s.press_enter(ctrl, Instant::now())) { open(h, ctrl) }
                }
                VK_DOWN => move_sel(1),
                VK_UP => move_sel(-1),
                VK_NEXT => move_sel(MAX_ROWS as isize),
                VK_PRIOR => move_sel(-(MAX_ROWS as isize)),
                key @ (VK_BACK | VK_DELETE) => {
                    st(|s| s.erase(key == VK_DELETE, ctrl));
                    text_changed(h);
                }
                0x41 if ctrl => {
                    st(|s| s.reset_edit(true));
                    ime_follow(h);
                    InvalidateRect(h, null(), 0);
                }
                0x43 | 0x58 if ctrl => {
                    let part = st(|s| s.selected());
                    if !part.is_empty() && try_copy(h, &part) && wp == 0x58 {
                        st(|s| s.replace_edit(&[]));
                        text_changed(h);
                    }
                }
                0x56 if ctrl => {
                    let text = get_clip();
                    if st(|s| s.paste(&text)) { text_changed(h); }
                }
                k @ (VK_LEFT | VK_RIGHT | VK_HOME | VK_END) => {
                    st(|s| s.navigate(k, GetKeyState(VK_SHIFT as i32) < 0, ctrl));
                    ime_follow(h);
                    InvalidateRect(h, null(), 0);
                }
                VK_TAB if st(|s| s.run) => {
                    // completes the input with the selected row (a folder row ends in \, so its entries show next)
                    if let Some(r) = st(|s| s.results.get(s.sel).cloned()) {
                        st(|s| { s.text = r.encode_utf16().collect(); s.reset_edit(false); });
                        text_changed(h);
                    }
                }
                VK_TAB if !ctrl && st(|s| s.rename.is_none()) => {
                    let count = st(|s| completion(&String::from_utf16_lossy(&s.text)));
                    if count > 0 {
                        st(|s| {
                            s.text.extend(std::iter::repeat_n(b')' as u16, count));
                            s.reset_edit(false);
                        });
                        text_changed(h);
                    }
                }
                _ => return 0,
            }
            start_anim(h);
            0
        }
        WM_MOUSEMOVE | WM_MOUSEWHEEL | winrust_common::touch::WM_GESTURENOTIFY | winrust_common::touch::WM_GESTURE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_CAPTURECHANGED | WM_LBUTTONUP | WM_RBUTTONUP => {
            handle_pointer(h, m, wp, lp).unwrap_or_else(|| DefWindowProcW(h, m, wp, lp))
        }
        WM_PROGRAMS => {
            let names = PROGRAMS.lock().unwrap().take();
            if let Some(names) = names {
                st(|s| s.programs = names);
                suggest_again(h);
            }
            0
        }
        WM_FOLDER => { folder_read(h); 0 }
        WM_GONE => { drop_gone(h); 0 }
        WM_RESULTS => {
            let a = ANSWER.lock().unwrap().take();
            // drop answers to queries the user has typed past, or that arrive after the card closed
            if let Some((seq, res)) = a {
                if seq == QUERY_SEQ.load(std::sync::atomic::Ordering::SeqCst) && st(|s| s.ta > 0.0 && s.rename.is_none()) {
                    let enter = st(|s| s.waiting_enter(Instant::now()));
                    apply_results(h, res);
                    if let Some(ctrl) = enter { open(h, ctrl) }
                }
            }
            0
        }
        // the field draws the composition itself: none of the three may reach DefWindowProc, which opens a window for it
        WM_IME_STARTCOMPOSITION => { place_ime(h); 0 }
        WM_IME_COMPOSITION => if compose(h, lp as u32) { 0 } else { DefWindowProcW(h, m, wp, lp) },
        WM_IME_ENDCOMPOSITION => { compose_step(h, &[], &[], 0); 0 }
        // the input method changed (a different IME, a different keyboard layout, or the IME was switched on again): the old
        // position is gone with it, so state it once more. Without this the candidate list of the newly picked IME opened at
        // the screen's top-left corner, because a popup with no child controls has nothing for the IME to anchor to.
        WM_INPUTLANGCHANGE | WM_IME_SETCONTEXT | WM_SETFOCUS => {
            ime_follow(h);
            let lp = if m == WM_IME_SETCONTEXT { lp & !(windows_sys::Win32::UI::Input::Ime::ISC_SHOWUICOMPOSITIONWINDOW as isize) } else { lp };
            DefWindowProcW(h, m, wp, lp)
        }
        // TSF input methods ask the window where the composition and the candidate list go instead of being told
        WM_IME_REQUEST => {
            let r = ime_request(h, wp, lp);
            if r != 0 { r } else { DefWindowProcW(h, m, wp, lp) }
        }
        WM_ICONS => {
            let done = std::mem::take(&mut *ICONS_DONE.lock().unwrap());
            st(|s| {
                for (p, i) in done {
                    if let Some(old) = s.icons.insert(p, i).filter(|o| *o != 0 && *o != i) {
                        DestroyIcon(old as _);
                    }
                }
            });
            InvalidateRect(h, null(), 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(h);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}


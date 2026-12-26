use super::*;
use super::capture::{ASIDE, Area, AsideSet, CACHE, bar_capture_area, take_look};
use super::fade::{Cache, fade_frame_with};
use super::tilt_fill::{TILT, Tilt, tilted};
use super::gpu::{FAILS, PAUSED, READY, STATE, TX, stop_worker};


static GPU_STATE_LOCK: Mutex<()> = Mutex::new(());

/// The dock's frame over new glass: shown once more as it was, then on its way, then the new frame.
#[test]
fn a_frame_over_new_glass_is_blended_in() {
    let hwnd = 0x7777usize as HWND; // no such window: nothing is shown, the frames are what is looked at
    let (w, h) = (4, 2);
    let (old, new) = (vec![0xFF20_2020u32; 8], vec![0xFF60_6060u32; 8]);
    CACHE.with_borrow_mut(|c| {
        let e = c.entry(hwnd as isize).or_default();
        (e.live, e.shown, e.baked, e.last, e.was) = (true, true, new.clone(), old.clone(), old.clone());
    });
    let mut frame = new.clone();
    unsafe {
        assert!(fade_frame_with(hwnd, &mut frame, w, h, false, true));
        assert_eq!(frame, old, "no jump: the way starts at what is on screen");
        // half a second later the dock is painted again (the same picture)
        let back = |ms| CACHE.with_borrow_mut(|c| {
            let f = c.get_mut(&(hwnd as isize)).unwrap().fade.as_mut().unwrap();
            f.t0 -= Duration::from_millis(ms);
        });
        back(500);
        frame.copy_from_slice(&new);
        assert!(fade_frame_with(hwnd, &mut frame, w, h, false, true));
        let grey = frame[0] & 255;
        assert!((0x38..=0x48).contains(&grey), "half way after half the time: {grey:#x}");
        back(600);
        frame.copy_from_slice(&new);
        fade_frame_with(hwnd, &mut frame, w, h, false, true);
        assert_eq!(frame, new, "there after a second");
        // the same glass again: nothing to go over to
        CACHE.with_borrow_mut(|c| {
            let e = c.get_mut(&(hwnd as isize)).unwrap();
            (e.fade, e.was) = (None, new.clone());
        });
        assert!(!fade_frame_with(hwnd, &mut frame, w, h, false, true));
        // a dock that lies down is shown as it is
        CACHE.with_borrow_mut(|c| c.get_mut(&(hwnd as isize)).unwrap().was = old.clone());
        assert!(!fade_frame_with(hwnd, &mut frame, w, h, true, true));
        assert_eq!(frame, new);
        // with Windows' animation effects off the new glass is there at once, nothing kept for a way
        CACHE.with_borrow_mut(|c| {
            let e = c.get_mut(&(hwnd as isize)).unwrap();
            (e.fade, e.was) = (None, old.clone());
        });
        frame.copy_from_slice(&new);
        assert!(!fade_frame_with(hwnd, &mut frame, w, h, false, false));
        assert_eq!(frame, new);
        assert!(CACHE.with_borrow(|c| c.get(&(hwnd as isize)).is_some_and(|e| e.fade.is_none() && e.was.is_empty())));
    }
    forget(hwnd);
}

/// The pacer window drives a live glass fade to completion via `winrust_common::frames::next`.
#[test]
fn vblank_pacer_completes_a_fade_and_stops() {
    unsafe {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_LAYERED, class.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 4, 2, null_mut(), null_mut(), null_mut(), std::ptr::null());
        assert!(!hwnd.is_null());
        let (old, new) = (vec![0xFF20_2020u32; 8], vec![0xFF60_6060u32; 8]);
        CACHE.with_borrow_mut(|c| {
            let e = c.entry(hwnd as isize).or_default();
            (e.live, e.shown, e.baked, e.last, e.was) = (true, true, new.clone(), old.clone(), old.clone());
        });
        let mut frame = new.clone();
        assert!(fade_frame_with(hwnd, &mut frame, 4, 2, false, true));
        // Backdate t0 so the first vblank tick finishes the fade instead of waiting 1000 ms.
        CACHE.with_borrow_mut(|c| {
            let f = c.get_mut(&(hwnd as isize)).unwrap().fade.as_mut().unwrap();
            f.t0 -= Duration::from_millis(1100);
        });
        let t0 = std::time::Instant::now();
        let mut msg: MSG = std::mem::zeroed();
        while t0.elapsed() < Duration::from_millis(500) {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            if CACHE.with_borrow(|c| c.get(&(hwnd as isize)).is_some_and(|e| e.fade.is_none())) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let done = CACHE.with_borrow(|c| c.get(&(hwnd as isize)).is_some_and(|e| e.fade.is_none()));
        forget(hwnd);
        DestroyWindow(hwnd);
        assert!(done, "pacer did not complete fade within 500 ms");
    }
}

/// Main-bar capture expands only to its own monitor, including negative-coordinate monitors, and leaves other surfaces alone.
#[test]
fn main_bar_capture_is_scoped_to_its_own_monitor() {
    let primary = [0, 0, 1920, 1080];
    let need = Area { left: 572, top: 972, right: 1348, bottom: 1080 };
    assert_eq!(bar_capture_area(need, true, primary), Area { left: 0, top: 972, right: 1920, bottom: 1080 });

    // Secondary monitor to the left of primary (negative X coordinates)
    let left_mon = [-1920, 0, 0, 1080];
    let left_need = Area { left: -1348, top: 972, right: -572, bottom: 1080 };
    assert_eq!(bar_capture_area(left_need, true, left_mon), Area { left: -1920, top: 972, right: 0, bottom: 1080 });

    // Secondary monitor to the right of primary
    let right_mon = [1920, 0, 4480, 1440];
    let right_need = Area { left: 2600, top: 1332, right: 3800, bottom: 1440 };
    assert_eq!(bar_capture_area(right_need, true, right_mon), Area { left: 1920, top: 1332, right: 4480, bottom: 1440 });

    // Blur margin slightly crossing monitor edge stays covered without pulling in the whole adjacent monitor
    let edge_need = Area { left: -18, top: 972, right: 1900, bottom: 1080 };
    assert_eq!(bar_capture_area(edge_need, true, primary), Area { left: -18, top: 972, right: 1920, bottom: 1080 });

    // Non-main-bar surfaces (flyouts, secondary docks, tooltips) keep their exact needed rectangle
    assert_eq!(bar_capture_area(need, false, primary), need);
    assert_eq!(bar_capture_area(left_need, false, left_mon), left_need);

    // Degenerate monitor rectangle falls back to need
    assert_eq!(bar_capture_area(need, true, [0, 0, 0, 0]), need);
}

/// The copy made on a thread: the old one stays until it is there, and the same picture makes no new glass.
#[test]
fn a_copy_from_the_thread_replaces_the_old_one_only_when_it_differs() {
    let at = Area { left: 0, top: 0, right: 2, bottom: 1 };
    let mut e = Cache { cap: at, cap_px: vec![1, 2], serial: 7, ..Default::default() };
    let (tx, got) = sync_channel(1);
    e.look = Some((at, got));
    take_look(&mut e);
    assert!(e.look.is_some() && e.cap_px == [1, 2], "not there yet: still waited for");
    tx.send(vec![1, 2]).unwrap();
    take_look(&mut e);
    assert!(e.look.is_none() && e.serial == 7);
    let (tx, got) = sync_channel(1);
    e.look = Some((at, got));
    tx.send(vec![3, 4]).unwrap();
    take_look(&mut e);
    assert!(e.serial != 7 && e.cap_px == [3, 4]);
}

/// A window is left out of screen copies from another thread than its own (`look_again` does that).
#[test]
fn a_window_is_hidden_from_copies_by_another_thread() {
    unsafe {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let w = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 8, 8, null_mut(), null_mut(), null_mut(), std::ptr::null());
        assert!(!w.is_null());
        let id = w as isize;
        let ok = std::thread::spawn(move || SetWindowDisplayAffinity(id as HWND, 0x11)).join().unwrap();
        let mut now = 0;
        GetWindowDisplayAffinity(w, &mut now);
        DestroyWindow(w);
        assert!(ok != 0 && now == 0x11, "{ok} {now:#x}");
    }
}

/// A panel is a new window each time it opens: the pictures of the closed ones must not pile up.
#[test]
fn closed_windows_leave_no_pictures() {
    let _guard = GPU_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut px = vec![0u32; 8 * 4];
    for id in [0x7771usize, 0x7772, 0x7773] {
        // no such windows; a label needs no GPU
        unsafe { base(id as HWND, px.as_mut_ptr(), 8, 4, 0, Mat::Label, false) };
    }
    assert_eq!(CACHE.with_borrow(|c| c.keys().copied().collect::<Vec<_>>()), [0x7773]);
    stop();
    assert!(CACHE.with_borrow(|c| c.is_empty()));
}

/// Multiple windows (docks and shelves) can be excluded from glass captures at once without losing earlier entries,
/// and a surface never excludes itself.
#[test]
fn aside_set_tracks_multiple_windows_and_omits_capture_owner() {
    let mut set = AsideSet::new();
    assert!(!set.set(0, true), "null HWND is ignored");
    assert!(!set.set(0, false));
    assert_eq!(set.len(), 0);

    assert!(set.set(0x1001, true));
    assert!(set.set(0x1002, true));
    assert!(set.set(0x1003, true));
    assert!(!set.set(0x1002, true), "duplicate insert is a no-op");
    assert_eq!(set.len(), 3);
    assert!(set.contains(0x1001) && set.contains(0x1002) && set.contains(0x1003));

    assert_eq!(set.for_capture(0x1001), [0x1002, 0x1003]);
    assert_eq!(set.for_capture(0x1002), [0x1001, 0x1003]);
    assert_eq!(set.for_capture(0x9999), [0x1001, 0x1002, 0x1003]);

    assert!(set.set(0x1002, false));
    assert!(!set.set(0x1002, false), "removing an absent entry returns false");
    assert_eq!(set.for_capture(0x1001), [0x1003]);
    assert!(set.set(0x1001, false));
    assert!(set.set(0x1003, false));
    assert_eq!(set.len(), 0);
    assert!(set.for_capture(0x1001).is_empty());
}

/// Global `aside` / `forget` keeps multiple windows registered independently and cleans up on `forget`.
#[test]
fn forget_removes_window_from_aside_and_tilt_without_touching_others() {
    let (a, b) = (0x8801usize as HWND, 0x8802usize as HWND);
    aside(a, true);
    aside(b, true);
    unsafe {
        tilt(a, 0.5);
        tilt(b, 0.25);
    }
    assert!(tilted(a) && tilted(b));
    assert_eq!(ASIDE.lock().unwrap().for_capture(a as isize).into_iter().filter(|&x| x == b as isize).count(), 1);
    assert_eq!(ASIDE.lock().unwrap().for_capture(b as isize).into_iter().filter(|&x| x == a as isize).count(), 1);

    forget(a);
    assert!(!tilted(a) && tilted(b), "forgetting one dock leaves the other's tilt intact");
    assert!(!ASIDE.lock().unwrap().contains(a as isize));
    assert!(ASIDE.lock().unwrap().contains(b as isize));

    forget(b);
    assert!(!tilted(b));
    assert!(!ASIDE.lock().unwrap().contains(b as isize));
    assert!(TILT.with_borrow(|m| !m.contains_key(&(a as isize)) && !m.contains_key(&(b as isize))));
}

#[test]
fn gpu_miss_policy_prevents_wm_paint_storms_and_pauses_wedged_worker() {
    use super::gpu::{GpuMiss, miss_action};
    // Queue full or bad/empty pixels (e.g. lost device or wedged worker): never trigger tight WM_PAINT retry, pause quickly.
    let mut fails = 0;
    for step in 0..4 {
        let (next, pause, retry) = miss_action(GpuMiss::QueueFull, fails, true, true);
        assert!(!retry, "queue-full must never immediately re-invalidate inside WM_PAINT");
        assert_eq!(pause, step == 3);
        fails = next;
    }
    assert_eq!(fails, 0);

    let (next, pause, retry) = miss_action(GpuMiss::BadReply, 750, true, true);
    assert_eq!((next, pause, retry), (0, true, false));

    // Pending job: wait for worker's own InvalidateRect; pause once hung.
    assert_eq!(miss_action(GpuMiss::Pending { hung: false, waited_ms: 150 }, 0, true, true), (151, false, false));
    assert_eq!(miss_action(GpuMiss::Pending { hung: true, waited_ms: 0 }, 0, true, true), (0, true, false));

    // Superseded job: retries once only when worker is healthy, visible, and not paused.
    assert_eq!(miss_action(GpuMiss::Superseded, 0, true, true), (1, false, true));
    assert_eq!(miss_action(GpuMiss::Superseded, 0, true, false), (1, false, false));
    assert_eq!(miss_action(GpuMiss::Superseded, 0, false, true), (1, false, false));
    assert_eq!(miss_action(GpuMiss::Superseded, 999, true, true), (0, true, false));

    // Disconnected/unavailable worker pauses immediately without retrying.
    assert_eq!(miss_action(GpuMiss::Unavailable, 0, true, true), (0, true, false));
}

#[test]
fn needs_gpu_requires_both_glass_style_and_liquid_flag() {
    assert!(needs_gpu(true, true));
    assert!(!needs_gpu(true, false));
    assert!(!needs_gpu(false, true));
    assert!(!needs_gpu(false, false));
}

/// Switching Oxid -> Normal -> Oxid drops the GPU channel, surface caches, and tilt frame, then re-enters cleanly.
#[test]
fn oxid_teardown_releases_gpu_cache_and_tilt_and_reenters_cleanly() {
    let _guard = GPU_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Seed active GPU worker state, surface cache, and tilt frame buffer.
    let (tx1, rx1) = sync_channel(1);
    *TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx1);
    STATE.store(2, Relaxed);
    READY.store(true, Relaxed);
    FAILS.store(400, Relaxed);
    PAUSED.store(999_999, Relaxed);
    let mut px = vec![0xFF11_2233u32; 8 * 4];
    let id = 0x7788usize as HWND;
    unsafe { base(id, px.as_mut_ptr(), 8, 4, 0, Mat::Label, false) };
    TILT.with_borrow_mut(|m| m.insert(id as isize, Tilt { k: 0.5, frame: vec![0xFF44_5566; 32], w: 8, h: 4 }));

    // Disabling liquid glass while staying in glass style drops only the GPU worker, keeping surface caches.
    stop_worker();
    assert!(matches!(rx1.try_recv(), Err(TryRecvError::Disconnected)), "stop_worker must drop the GPU channel sender");
    assert_eq!(STATE.load(Relaxed), 0);
    assert!(!READY.load(Relaxed));
    assert_eq!(FAILS.load(Relaxed), 0);
    assert_eq!(PAUSED.load(Relaxed), 0);
    assert!(!CACHE.with_borrow(|c| c.is_empty()), "stop_worker keeps surface caches for non-liquid glass");

    // Re-seed GPU worker and perform full Oxid -> Normal teardown via stop().
    let (tx2, rx2) = sync_channel(1);
    *TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx2);
    STATE.store(2, Relaxed);
    READY.store(true, Relaxed);
    stop();
    assert!(matches!(rx2.try_recv(), Err(TryRecvError::Disconnected)), "stop must drop the GPU channel sender");
    assert_eq!(STATE.load(Relaxed), 0);
    assert!(!READY.load(Relaxed));
    assert!(CACHE.with_borrow(|c| c.is_empty()), "stop must clear cached glass surfaces");
    assert!(TILT.with_borrow(|m| m.is_empty()), "stop must free the tilt frame buffer");

    // Re-entering Oxid cleanly rebuilds surface cache without panicking.
    unsafe { base(id, px.as_mut_ptr(), 8, 4, 0, Mat::Label, false) };
    assert!(CACHE.with_borrow(|c| c.contains_key(&(id as isize))));
    stop();
    assert!(CACHE.with_borrow(|c| c.is_empty()));
}

/// Needs a graphics adapter: `cargo test -p topbar --bin topbar gpu_ -- --ignored`
#[test]
#[ignore]
fn gpu_can_be_let_go_and_started_again() {
    let wait = || {
        let t0 = std::time::Instant::now();
        while !ready() {
            assert!(t0.elapsed() < Duration::from_secs(60), "no GPU");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    warm();
    wait();
    stop();
    assert!(!ready());
    warm();
    wait();
    stop();
}

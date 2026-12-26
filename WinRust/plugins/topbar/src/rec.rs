//! Screen recording: a region of the screen into an MP4 file. `start` opens a frame around the region and a small window
//! with the time, Pause and Stop, both left out of the picture; a second thread copies the screen and hands it to `mp4`.
//! Nothing here touches the bar's thread: it only gets SNIP 7 when the file is there (`rec_notice`).
use super::*;
use std::{path::Path, sync::atomic::AtomicI64, time::{Duration, Instant}};
use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext};

mod gpu;
mod mp4;
pub(crate) mod plan;
mod sound;
use plan::Rt;

/// A finished recording: its file, why it ended when nobody stopped it, and whether it had to do without the microphone.
pub(crate) type Film = (String, Option<String>, bool);

/// How the last recording ended (taken by `rec_notice`).
pub(crate) static DONE: Mutex<Option<Result<Film, String>>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static TIME: AtomicI64 = AtomicI64::new(0); // length so far, 100 ns
static NO_MIC: AtomicBool = AtomicBool::new(false); // the microphone was wanted and never opened
const OVER: u32 = WM_APP + 1; // to the small window: the file is written


mod capture;
mod pill;

pub(crate) use capture::{running, stop, finish, start};
pub(crate) use pill::{stop_text};
pub(crate) use sound::Sound;
#[cfg(test)]
use capture::capture;
#[cfg(test)]
use pill::{windows};

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) static ON_GPU: AtomicBool = AtomicBool::new(false); // which way the last recording went
    pub(super) static MIC_REFUSED: AtomicBool = AtomicBool::new(false); // as when there is none, or Windows blocks it
    const COMPUTER: Sound = Sound { computer: true, mic: false };
    pub(super) static CARD_FAILS_AT: AtomicI64 = AtomicI64::new(i64::MAX); // the picture from which the graphics card's encoder fails

    /// Records a window of its own for `secs` and reads the file back. The window has a red, a green, a blue and a white
    /// quarter and a black bar that moves; the small window with the time lies over it and must not be in the picture.
    /// Needs a desktop and shows something on it, so it is not part of the check:
    /// `cargo test -p topbar --bin topbar recording_ -- --ignored --test-threads 1`
    unsafe fn record_a_window(name: &str, gpu: bool, secs: f32) {
        let path = std::env::temp_dir().join(format!("winrust-{name}.mp4"));
        SetThreadDpiAwarenessContext(-4isize as _);
        let (x, y, w, h) = (80, 80, 643, 361); // odd on purpose
        let hw = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(), WS_POPUP | WS_VISIBLE, x, y, w, h, null_mut(), null_mut(), null_mut(), null());
        let begin = Instant::now();
        let draw = || {
            let mut m: MSG = zeroed();
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&m);
            }
            let dc = GetDC(hw);
            let at = (begin.elapsed().as_millis() as i32 / 10) % w;
            for (i, c) in [rgb(255, 0, 0), rgb(0, 255, 0), rgb(0, 0, 255), rgb(255, 255, 255)].into_iter().enumerate() {
                let (l, t) = (i as i32 % 2 * w / 2, i as i32 / 2 * h / 2);
                let br = CreateSolidBrush(c);
                FillRect(dc, &RECT { left: l, top: t, right: l + w / 2 + 1, bottom: t + h / 2 + 1 }, br);
                DeleteObject(br);
            }
            FillRect(dc, &RECT { left: at, top: 0, right: at + 8, bottom: h }, GetStockObject(BLACK_BRUSH));
            ReleaseDC(hw, dc);
            thread::sleep(Duration::from_millis(15));
        };
        for _ in 0..10 {
            draw();
        }
        let (ring, pill) = windows((x, y, x + w, y + h));
        SetWindowPos(pill, HWND_TOPMOST, x + 350, y + 200, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        TIME.store(0, Relaxed);
        let until: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let file = path.clone();
        let asked = Instant::now();
        let worker = thread::spawn(move || capture((x, y, x + w, y + h), COMPUTER, &file, until, gpu));
        while TIME.load(Relaxed) == 0 && asked.elapsed() < Duration::from_secs(20) && !worker.is_finished() {
            draw();
        }
        let opened = asked.elapsed();
        while (TIME.load(Relaxed) as f32) < secs * 1e7 && !worker.is_finished() {
            draw();
        }
        until.store(true, Relaxed);
        let result = worker.join().unwrap();
        for w in [pill, ring, hw] {
            DestroyWindow(w);
        }
        // put back before anything here fails: the next test runs in the same process
        let gpu = gpu && CARD_FAILS_AT.swap(i64::MAX, Relaxed) == i64::MAX;
        capture::CARD_REFUSED.store(false, Relaxed);
        assert_eq!(result, Ok(None));
        assert_eq!(ON_GPU.load(Relaxed), gpu, "the other way was taken (is the computer locked?)");

        let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let mf = mp4::Mf::load().unwrap();
        let film = mp4::play(&mf, &path, (secs * 0.5e7) as i64).unwrap();
        println!("{name}: opened in {opened:?}, {} pictures, ends at {} ms, {} sound frames, {} bytes", film.frames, film.end / 10_000, film.sound, std::fs::metadata(&path).unwrap().len());
        assert_eq!(film.size, (642, 360));
        assert!((film.end as f32 / 1e7 - secs).abs() < 0.2, "as long as it was recorded");
        assert!(film.frames as f32 > secs * 27.0, "{} pictures in {secs} s", film.frames);
        assert!((film.sound as f32 / 48_000.0 - secs).abs() < 0.3, "sound as long as the picture");
        // of 9 points in each quarter most have its colour (the moving bar and the real pointer may cover some)
        for (q, want) in QUARTERS.into_iter().enumerate() {
            let good = (0..9).filter(|i| {
                let (px, py) = (q % 2 * 321 + 60 + i % 3 * 90, q / 2 * 180 + 40 + i / 3 * 50);
                let at = (py * 642 + px) * 4;
                (0..3).all(|c| (film.px[at + c] as i32 - want[c]).abs() < 24)
            });
            let good = good.count();
            assert!(good >= 5, "{name}: quarter {q}: {good} of 9 points have the colour {want:?}");
        }
        let _ = std::fs::remove_file(&path);
    }

    const QUARTERS: [[i32; 3]; 4] = [[0, 0, 255], [0, 255, 0], [255, 0, 0], [255, 255, 255]]; // BGR

    /// Pictures made in memory keep their colours and their way up, on both ways into the encoder. Nothing is shown, but
    /// it needs Windows' encoders, which a build server may lack.
    #[test]
    #[ignore]
    fn recording_keeps_the_colours() {
        unsafe {
            SetThreadDpiAwarenessContext(-4isize as _);
            let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            let mf = mp4::Mf::load().unwrap();
            for (w, h, on_gpu) in [(642usize, 360usize, false), (642, 360, true), (1282, 720, false), (1282, 720, true)] {
                let px: Vec<u8> = (0..w * h).flat_map(|i| { let q = QUARTERS[i / w * 2 / h * 2 + i % w * 2 / w]; [q[0] as u8, q[1] as u8, q[2] as u8, 255] }).collect();
                let path = std::env::temp_dir().join(format!("winrust-colours-{h}-{on_gpu}.mp4"));
                let gpu = on_gpu.then(|| gpu::Gpu::prepare(&mf, (0, 0, w as i32, h as i32), (w as i32, h as i32)).expect("Direct3D 11"));
                let out = mp4::Mp4::create(&mf, &path, w as i32, h as i32, false, gpu.as_ref().map(|g| &g.manager)).unwrap();
                for n in 0..30 {
                    match &gpu {
                        Some(g) => out.frame_on_gpu(&g.upload(&px).unwrap(), n).unwrap(),
                        None => out.frame(&px, n).unwrap(),
                    }
                }
                out.finish().unwrap();
                let film = mp4::play(&mf, &path, 5_000_000).unwrap();
                let file = std::fs::read(&path).unwrap();
                let _ = std::fs::remove_file(&path);
                let header = file.windows(4).rposition(|b| b == b"avcC").unwrap() + 4;
                assert_eq!(file[header + 1], 77, "the encoder must take the Main profile (#2391)");
                assert_eq!((film.size, film.frames), ((w, h), 30));
                // everywhere but close to the borders between the colours: rows read at a wrong width would come out slanted
                for (x, y) in (0..h).step_by(7).flat_map(|y| (0..w).step_by(7).map(move |x| (x, y))) {
                    if x.abs_diff(w / 2) < 8 || y.abs_diff(h / 2) < 8 {
                        continue;
                    }
                    let (want, got) = (QUARTERS[y * 2 / h * 2 + x * 2 / w], &film.px[(y * w + x) * 4..][..3]);
                    assert!((0..3).all(|c| (got[c] as i32 - want[c]).abs() < 24), "{w}x{h} gpu={on_gpu} at {x},{y}: {got:?} for {want:?}");
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn recording_on_the_graphics_card() {
        unsafe { record_a_window("gpu", true, 3.0) }
    }

    #[test]
    #[ignore]
    fn recording_through_gdi() {
        unsafe { record_a_window("gdi", false, 3.0) }
    }

    /// The graphics card's encoder takes three pictures and fails then: the recording is there all the same.
    #[test]
    #[ignore]
    fn recording_goes_on_without_the_graphics_card() {
        CARD_FAILS_AT.store(3, Relaxed);
        unsafe { record_a_window("card-fails", true, 3.0) }
    }

    /// Records a corner of the screen with the microphone, alone and together with the computer's sound, and checks that
    /// the sound is as long as the picture. Returns the loudest of each. Only the sound counts: a locked computer will do.
    unsafe fn listen(name: &str) -> [u16; 2] {
        [false, true].map(|computer| {
            let path = std::env::temp_dir().join(format!("winrust-{name}-{computer}.mp4"));
            TIME.store(0, Relaxed);
            let until: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
            let (file, asked) = (path.clone(), Instant::now());
            let worker = thread::spawn(move || capture((80, 80, 400, 300), Sound { computer, mic: true }, &file, until, false));
            while TIME.load(Relaxed) < 20_000_000 && !worker.is_finished() && asked.elapsed() < Duration::from_secs(20) {
                thread::sleep(Duration::from_millis(10));
            }
            until.store(true, Relaxed);
            let result = worker.join().unwrap();
            let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            let film = mp4::play(&mp4::Mf::load().unwrap(), &path, 0).unwrap();
            println!("{name}, computer {computer}: {} ms, {} sound frames up to {}", film.end / 10_000, film.sound, film.peak);
            let _ = std::fs::remove_file(&path);
            assert_eq!(result, Ok(None));
            assert!((film.sound as f32 / 48_000.0 - film.end as f32 / 1e7).abs() < 0.3, "sound as long as the picture");
            film.peak
        })
    }

    /// Needs a microphone that is not muted, and opens it.
    #[test]
    #[ignore]
    fn recording_with_the_microphone() {
        let peaks = unsafe { listen("mic") };
        assert!(!NO_MIC.load(Relaxed), "no microphone, or Windows blocks it");
        assert!(peaks.iter().all(|p| *p > 0), "the microphone was open and nothing of it is in the file");
    }

    /// Windows blocks the microphone, or there is none: the recording is there all the same, and it says so.
    #[test]
    #[ignore]
    fn recording_goes_on_without_the_microphone() {
        MIC_REFUSED.store(true, Relaxed);
        let peaks = thread::spawn(|| unsafe { listen("no-mic") }).join();
        MIC_REFUSED.store(false, Relaxed);
        assert_eq!(peaks.unwrap()[0], 0);
        assert!(NO_MIC.load(Relaxed));
    }

    /// A click on Pause stops the time, another one lets it go on; what was in between is in neither picture nor sound.
    #[test]
    #[ignore]
    fn recording_leaves_a_pause_out() {
        unsafe {
            SetThreadDpiAwarenessContext(-4isize as _);
            let path = std::env::temp_dir().join("winrust-pause.mp4");
            let r = (80, 80, 480, 380);
            let (ring, pill) = windows(r);
            for flag in [&PAUSED, &STOP] {
                flag.store(false, Relaxed);
            }
            TIME.store(0, Relaxed);
            pill::click_pause(pill);
            assert!(!PAUSED.load(Relaxed), "nothing to pause before the first picture");
            let (file, asked) = (path.clone(), Instant::now());
            let worker = thread::spawn(move || capture(r, COMPUTER, &file, &STOP, true));
            let wait = |until: &dyn Fn() -> bool| {
                while !until() && !worker.is_finished() && asked.elapsed() < Duration::from_secs(20) {
                    thread::sleep(Duration::from_millis(5));
                }
            };
            wait(&|| TIME.load(Relaxed) >= 10_000_000);
            pill::click_pause(pill);
            thread::sleep(Duration::from_millis(60)); // the round in progress
            let (held, since) = (TIME.load(Relaxed), Instant::now());
            wait(&|| since.elapsed() >= Duration::from_millis(1500));
            assert_eq!(TIME.load(Relaxed), held, "the time goes on during the pause");
            pill::click_pause(pill);
            wait(&|| TIME.load(Relaxed) >= 20_000_000);
            pill::click_pause(pill);
            thread::sleep(Duration::from_millis(300));
            assert!(PAUSED.load(Relaxed) && !worker.is_finished());
            stop(); // during a pause
            let result = worker.join().unwrap();
            PAUSED.store(false, Relaxed); // the other tests record without `start`
            for w in [pill, ring] {
                DestroyWindow(w);
            }
            let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            let film = mp4::play(&mp4::Mf::load().unwrap(), &path, 0).unwrap();
            println!("paused at {} ms: {} pictures, ends at {} ms, {} sound frames", held / 10_000, film.frames, film.end / 10_000, film.sound);
            let _ = std::fs::remove_file(&path);
            assert_eq!(result, Ok(None));
            assert!((film.end as f32 / 1e7 - 2.0).abs() < 0.2, "two seconds without the pause");
            assert!((film.sound as f32 / 48_000.0 - 2.0).abs() < 0.3, "sound as long as the picture");
        }
    }

    /// The whole main screen: how many pictures a second this computer manages.
    #[test]
    #[ignore]
    fn recording_the_whole_screen_keeps_up() {
        unsafe {
            SetThreadDpiAwarenessContext(-4isize as _);
            let path = std::env::temp_dir().join("winrust-screen.mp4");
            let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            TIME.store(0, Relaxed);
            static UNTIL: AtomicBool = AtomicBool::new(false);
            let (file, asked) = (path.clone(), Instant::now());
            let worker = thread::spawn(move || capture((0, 0, w, h), COMPUTER, &file, &UNTIL, true));
            while TIME.load(Relaxed) < 40_000_000 && !worker.is_finished() && asked.elapsed() < Duration::from_secs(30) {
                thread::sleep(Duration::from_millis(20));
            }
            UNTIL.store(true, Relaxed);
            let result = worker.join().unwrap();
            let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            let film = mp4::play(&mp4::Mf::load().unwrap(), &path, 0).unwrap();
            println!("screen {w}x{h}: {} pictures in {} ms, on the graphics card: {}, {result:?}", film.frames, film.end / 10_000, ON_GPU.load(Relaxed));
            let _ = std::fs::remove_file(&path);
            assert!(ON_GPU.load(Relaxed), "GDI was used (is the computer locked?)");
            assert!(film.frames >= 108, "{} pictures in 4 s", film.frames);
        }
    }
}

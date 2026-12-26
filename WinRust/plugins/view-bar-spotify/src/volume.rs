//! Volume so do player atual: a mesma barra dele no Mixer de volume do Windows.
use windows::{Win32::{Foundation::CloseHandle, Media::Audio::*, System::{Com::*, Diagnostics::ToolHelp::*}}, core::*};

pub fn pids(name: &str) -> Vec<u32> {
    let mut all = vec![];
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut p).is_ok();
        while ok {
            let n = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            if String::from_utf16_lossy(&p.szExeFile[..n]).to_lowercase().strip_suffix(".exe") == Some(&name.to_lowercase()) { all.push(p.th32ProcessID) }
            ok = Process32NextW(snap, &mut p).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    all
}

/// Soma o passo ao volume atual e devolve o novo (0 a 1), ou None se o player nao tem som aberto.
pub fn change(app: &str, step: f32) -> Option<f32> {
    let pids = pids(app);
    if pids.is_empty() { return None }
    let mut result = None;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok()?;
        for d in 0..list.GetCount().ok()? {
            let Ok(sessions) = list.Item(d).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)).and_then(|m| m.GetSessionEnumerator()) else { continue };
            for i in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(s) = sessions.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
                if !s.GetProcessId().is_ok_and(|p| pids.contains(&p)) { continue }
                let Ok(v) = s.cast::<ISimpleAudioVolume>() else { continue };
                let now = v.GetMasterVolume().unwrap_or(0.0);
                let to = *result.get_or_insert(((now + step) * 100.0).round().clamp(0.0, 100.0) / 100.0);
                let _ = v.SetMasterVolume(to, std::ptr::null());
            }
        }
    }
    result
}

/// Volume do som do player neste instante, para o brilho acompanhar a musica. So le o medidor: nao grava nem guarda som.
#[derive(Default)]
pub struct Pulse { shared: std::sync::Arc<Shared>, slow: f64, level: f64 }
#[derive(Default)]
struct Shared { now: std::sync::atomic::AtomicU32, on: std::sync::atomic::AtomicBool, alive: std::sync::atomic::AtomicBool }

impl Pulse {
    pub fn run(&self, on: bool) {
        use std::sync::atomic::Ordering::Relaxed;
        self.shared.on.store(on, Relaxed);
        if !on || self.shared.alive.swap(true, Relaxed) { return }
        let s = self.shared.clone();
        std::thread::spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let mut all = vec![];
            for i in 0.. {
                if !s.on.load(Relaxed) { break }
                if i % 90 == 0 { all = crate::media::snap().process().and_then(|p| meters(&p)).unwrap_or_default() }
                let top = all.iter().filter_map(|m| unsafe { m.GetPeakValue().ok() }).fold(0f32, f32::max);
                s.now.store(top.to_bits(), Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(33));
            }
            s.now.store(0, Relaxed);
            s.alive.store(false, Relaxed);
        });
    }

    /// 0 a 1: quanto o som esta acima da media recente. Sobe rapido e desce devagar, sem piscar.
    pub fn step(&mut self, dt: f64) -> f64 {
        let v = f32::from_bits(self.shared.now.load(std::sync::atomic::Ordering::Relaxed)) as f64;
        self.slow += (v - self.slow) * (1.0 - (-dt * 0.9).exp());
        let to = if self.slow < 0.004 { 0.0 } else { ((v / self.slow - 0.75) * 0.9).clamp(0.0, 1.0) };
        self.level += (to - self.level) * (1.0 - (-dt * if to > self.level { 14.0 } else { 4.0 }).exp());
        if self.level < 0.002 { self.level = 0.0 }
        self.level
    }
}

fn meters(app: &str) -> Option<Vec<Endpoints::IAudioMeterInformation>> {
    let pids = pids(app);
    let mut all = vec![];
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok()?;
        for d in 0..list.GetCount().ok()? {
            let Ok(sessions) = list.Item(d).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)).and_then(|m| m.GetSessionEnumerator()) else { continue };
            for i in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(s) = sessions.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
                if s.GetProcessId().is_ok_and(|p| pids.contains(&p)) && let Ok(m) = s.cast() { all.push(m) }
            }
        }
    }
    Some(all)
}

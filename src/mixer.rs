use windows::core::Interface;
use windows::Win32::{Media::Audio::*, System::Com::*};

/// Every app that has a sound session: (process id, level, control).
pub fn sessions() -> Vec<(u32, f32, ISimpleAudioVolume)> {
    read().unwrap_or_default()
}

fn read() -> Option<Vec<(u32, f32, ISimpleAudioVolume)>> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = all.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).ok()?;
        let list = manager.GetSessionEnumerator().ok()?;
        let mut out: Vec<(u32, f32, ISimpleAudioVolume)> = Vec::new();
        for i in 0..list.GetCount().ok()? {
            let Ok(control) = list.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            let Ok(id) = control.GetProcessId() else { continue };
            let Ok(volume) = control.cast::<ISimpleAudioVolume>() else { continue };
            let level = volume.GetMasterVolume().unwrap_or(0.0);
            if !out.iter().any(|s| s.0 == id) {
                out.push((id, level, volume));
            }
        }
        Some(out)
    }
}

pub fn set(volume: &ISimpleAudioVolume, level: f32) {
    unsafe { let _ = volume.SetMasterVolume(level, std::ptr::null()); }
}

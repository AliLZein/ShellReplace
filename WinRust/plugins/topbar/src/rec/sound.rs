//! Screen recording: what the computer plays (WASAPI loopback of the default output) and, only when the user turned it
//! on, the default microphone. Neither is open before a recording starts or after it ends.
use super::plan::{HZ, silence};
use super::NO_MIC;
use std::{sync::atomic::Ordering::Relaxed, time::{Duration, Instant}};
use windows::Win32::{
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient,
        IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eCapture, eConsole, eRender,
    },
    System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
};

/// What a recording listens to.
#[derive(Clone, Copy)]
pub(crate) struct Sound {
    pub(crate) computer: bool,
    pub(crate) mic: bool,
}

impl Sound {
    pub(super) fn any(self) -> bool {
        self.computer || self.mic
    }

    /// Opens what is wanted, right before the recording begins.
    pub(super) unsafe fn open(self) -> Vec<Track> {
        NO_MIC.store(self.mic, Relaxed); // until it is open
        let wanted = [(self.computer, false), (self.mic, true)].into_iter().filter(|w| w.0);
        let mut tracks: Vec<Track> = wanted.map(|(_, mic)| Track { mic, device: Device::open(mic), tried: Instant::now(), pcm: Vec::new() }).collect();
        // a microphone can take a while to open: what the computer played meanwhile is from before the recording
        for t in &mut tracks {
            t.skip();
        }
        tracks
    }
}

/// The computer's sound or the microphone's, for as long as the recording runs.
pub(super) struct Track {
    mic: bool,
    device: Option<Device>,
    tried: Instant,
    pub(super) pcm: Vec<u8>, // heard and not yet in the file
}

impl Track {
    unsafe fn read(&mut self) {
        if self.device.as_ref().is_some_and(|d| !d.read(&mut self.pcm)) {
            self.device = None;
        }
    }

    /// Leaves out what came in until now.
    pub(super) unsafe fn skip(&mut self) {
        self.read();
        self.pcm.clear();
    }

    /// Takes what came in until `now` (100 ns), with silence for what is missing. `written`: the sound frames in the file.
    pub(super) unsafe fn fill(&mut self, now: i64, written: i64) {
        self.read();
        if self.tried.elapsed() > Duration::from_secs(1) {
            self.tried = Instant::now();
            // another default output now (the old one still answers, #2257), or the device is gone: open that one
            if self.device.as_ref().is_none_or(|d| !self.mic && d.left()) {
                self.device = Device::open(self.mic);
            }
        }
        let hole = silence(now, written + self.pcm.len() as i64 / 4);
        self.pcm.resize(self.pcm.len() + hole as usize * 4, 0);
    }
}

struct Device {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    id: Option<String>,
}

unsafe fn default_output() -> Option<IMMDevice> {
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
    devices.GetDefaultAudioEndpoint(eRender, eConsole).ok()
}

unsafe fn id_of(device: &IMMDevice) -> Option<String> {
    let p = device.GetId().ok()?;
    let id = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as *const _));
    id
}

impl Device {
    /// None without such a device, or when Windows' privacy settings keep the microphone closed. Windows converts to
    /// 16-bit stereo at HZ, whatever the device runs at.
    unsafe fn open(mic: bool) -> Option<Device> {
        #[cfg(test)]
        if mic && super::tests::MIC_REFUSED.load(Relaxed) {
            return None;
        }
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let (flow, loopback) = if mic { (eCapture, 0) } else { (eRender, AUDCLNT_STREAMFLAGS_LOOPBACK) };
        let device = devices.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
        let format = WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: HZ as u32, nAvgBytesPerSec: HZ as u32 * 4, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
        let flags = loopback | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 10_000_000, 0, &format, None).ok()?; // one second of room
        let capture = client.GetService().ok()?;
        client.Start().ok()?;
        if mic {
            NO_MIC.store(false, Relaxed);
        }
        Some(Device { client, capture, id: id_of(&device) })
    }

    /// Is another output the default now? This one still answers then, but nothing plays on it any more.
    unsafe fn left(&self) -> bool {
        default_output().and_then(|d| id_of(&d)).is_some_and(|id| self.id.as_ref() != Some(&id))
    }

    /// Appends what came in since the last call. False when the device is gone (headphones unplugged).
    unsafe fn read(&self, out: &mut Vec<u8>) -> bool {
        loop {
            let Ok(waiting) = self.capture.GetNextPacketSize() else { return false };
            if waiting == 0 {
                return true;
            }
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
            if self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() {
                return false;
            }
            let bytes = frames as usize * 4;
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                out.resize(out.len() + bytes, 0);
            } else {
                out.extend_from_slice(std::slice::from_raw_parts(data, bytes));
            }
            if self.capture.ReleaseBuffer(frames).is_err() {
                return false;
            }
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

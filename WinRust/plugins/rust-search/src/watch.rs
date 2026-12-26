//! A client that connects and says nothing, or does not read its answer, must not keep a pipe instance for ever: eight of
//! them ended the search for everybody. Each answering thread has one of these; when a step takes too long its read,
//! write or flush is broken off.
use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{IO::CancelSynchronousIo, Threading::{GetCurrentThreadId, OpenThread, THREAD_TERMINATE}},
};

pub(crate) const REQUEST_TIME: Duration = Duration::from_secs(2);
pub(crate) const REPLY_TIME: Duration = Duration::from_secs(10);

fn lock(m: &Mutex<Option<Instant>>) -> MutexGuard<'_, Option<Instant>> { m.lock().unwrap_or_else(|e| e.into_inner()) }

pub(crate) struct Watch(Arc<(Mutex<Option<Instant>>, Condvar)>);

impl Watch {
    /// Watches the calling thread, which lives as long as the program.
    pub(crate) fn new() -> Self {
        let state = Arc::new((Mutex::new(None::<Instant>), Condvar::new()));
        let me = unsafe { OpenThread(THREAD_TERMINATE, 0, GetCurrentThreadId()) } as usize; // the right CancelSynchronousIo asks for
        let s = state.clone();
        thread::spawn(move || {
            let mut end = lock(&s.0);
            loop {
                end = match end.map(|e| e.saturating_duration_since(Instant::now())) {
                    None => s.1.wait(end).unwrap_or_else(|e| e.into_inner()),
                    Some(left) if !left.is_zero() => s.1.wait_timeout(end, left).unwrap_or_else(|e| e.into_inner()).0,
                    Some(_) => {
                        // under the lock: a step that has just ended in time is not hit. Again soon: the thread may be between two calls
                        unsafe { CancelSynchronousIo(me as HANDLE) };
                        s.1.wait_timeout(end, Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0
                    }
                };
            }
        });
        Self(state)
    }

    /// Runs `step`; what it still reads or writes after `time` fails.
    pub(crate) fn within<T>(&self, time: Duration, step: impl FnOnce() -> T) -> T {
        *lock(&self.0.0) = Some(Instant::now() + time);
        self.0.1.notify_one();
        let r = step();
        *lock(&self.0.0) = None;
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::{File, OpenOptions}, io::{Read, Write}, os::windows::io::FromRawHandle};
    use windows_sys::Win32::{Storage::FileSystem::PIPE_ACCESS_DUPLEX, System::Pipes::{ConnectNamedPipe, CreateNamedPipeW}};

    #[test]
    fn a_silent_client_does_not_hold_the_pipe() {
        let name = format!(r"\\.\pipe\rs-search-test-{}", std::process::id());
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let pipe = unsafe { CreateNamedPipeW(wide.as_ptr(), PIPE_ACCESS_DUPLEX, 0, 1, 4096, 4096, 0, std::ptr::null()) };
        let mut client = OpenOptions::new().read(true).write(true).open(&name).unwrap();
        unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) };
        let mut f = unsafe { File::from_raw_handle(pipe as _) };
        let watch = Watch::new();
        let short = Duration::from_millis(100);
        let t = Instant::now();
        assert!(watch.within(short, || f.read(&mut [0; 16])).is_err(), "it says nothing");
        assert!(watch.within(short, || f.write_all(&[7; 1 << 20])).is_err(), "it does not read a long answer");
        f.write_all(b"end").unwrap();
        assert!(watch.within(short, || f.sync_all()).is_err(), "nor its end");
        assert!(t.elapsed() < Duration::from_secs(5));
        // one that talks is served as before, also after others were broken off
        client.write_all(b"note").unwrap();
        let mut buf = [0; 16];
        assert_eq!(watch.within(Duration::from_secs(5), || f.read(&mut buf)).unwrap(), 4);
        std::thread::sleep(short * 3);
        assert_eq!(&buf[..4], b"note");
    }
}

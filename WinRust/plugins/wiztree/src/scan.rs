use crate::layout::{Tree, build};
use std::sync::{Mutex, MutexGuard};
use winrust_common::mft::{ScanIssue, scan_detailed};

pub(crate) type ScanResult = Result<(Tree, Vec<ScanIssue>), String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScanReq {
    pub(crate) id: usize,
    pub(crate) hwnd: isize,
    pub(crate) drive: char,
}

#[derive(Default)]
pub(crate) struct ScanQueue {
    active: bool,
    pending: Option<ScanReq>,
}

impl ScanQueue {
    pub(crate) const fn new() -> Self {
        Self { active: false, pending: None }
    }

    #[cfg(test)]
    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    /// Enqueues `req`. Returns `true` if no worker is running and the caller should start one;
    /// otherwise replaces any queued pending request with `req` and returns `false`.
    pub(crate) fn enqueue(&mut self, req: ScanReq) -> bool {
        if self.active {
            self.pending = Some(req);
            false
        } else {
            self.active = true;
            true
        }
    }

    /// Pops any newer pending request without marking the worker idle.
    pub(crate) fn take_pending(&mut self) -> Option<ScanReq> {
        self.pending.take()
    }

    /// Completes the active scan: returns the pending request to run next, or marks the queue idle.
    pub(crate) fn finish(&mut self) -> Option<ScanReq> {
        if let Some(req) = self.pending.take() {
            Some(req)
        } else {
            self.active = false;
            None
        }
    }
}

static QUEUE: Mutex<ScanQueue> = Mutex::new(ScanQueue::new());

fn lock(queue: &Mutex<ScanQueue>) -> MutexGuard<'_, ScanQueue> {
    queue.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn run_loop<R>(
    queue: &Mutex<ScanQueue>,
    mut req: ScanReq,
    mut run: impl FnMut(ScanReq) -> R,
    mut deliver: impl FnMut(ScanReq, R),
) {
    loop {
        let res = run(req);
        if let Some(next) = lock(queue).take_pending() {
            drop(res);
            req = next;
            continue;
        }
        deliver(req, res);
        let Some(next) = lock(queue).finish() else {
            break;
        };
        req = next;
    }
}

pub(crate) fn start(req: ScanReq, deliver: fn(ScanReq, ScanResult)) {
    if !lock(&QUEUE).enqueue(req) {
        return;
    }
    std::thread::spawn(move || {
        run_loop(
            &QUEUE,
            req,
            |r| scan_detailed(r.drive).map(|o| (build(o.recs), o.issues)),
            deliver,
        );
    });
}

/// Boxes `payload` and passes its raw pointer to `post`, reclaiming it if `post` fails (`false`).
pub(crate) fn post_or_drop<T>(payload: T, post: impl FnOnce(*mut T) -> bool) -> bool {
    let ptr = Box::into_raw(Box::new(payload));
    if post(ptr) {
        true
    } else {
        drop(unsafe { Box::from_raw(ptr) });
        false
    }
}

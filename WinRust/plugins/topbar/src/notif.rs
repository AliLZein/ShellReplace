//! The notifications under the calendar (#126): Windows keeps them, UserNotificationListener reads and dismisses them.
//! The calls wait, so they run in a thread; the flyout paints the last answer.
use std::collections::{HashSet, VecDeque};
use std::sync::{Mutex, atomic::{AtomicUsize, Ordering::{Acquire, Relaxed, Release}}};
use std::time::{Duration, Instant, SystemTime};
use windows::UI::Notifications::{KnownNotificationBindings, Management::UserNotificationListener, Management::UserNotificationListenerAccessStatus, NotificationKinds, UserNotification};

#[derive(Clone, PartialEq)]
pub struct Note {
    pub id: u32,
    pub aumid: String,
    pub app: String,
    pub text: String,
}

/// How many the panel shows.
pub const ROWS: usize = 3;

/// None: not read yet or Windows does not let us.
pub static LIST: Mutex<Option<Vec<Note>>> = Mutex::new(None);

/// How many notification jobs are in flight. Timer ticks start only when it is 0; forced actions (`opened`, `dismiss`,
/// `clear`) always add one, so a tick never runs beside a forced read and the last job to finish clears busy.
struct Busy(AtomicUsize);

/// Releases one in-flight slot when the job ends or is dropped because the thread could not start.
struct BusyGuard(&'static AtomicUsize);

impl Busy {
    const fn new() -> Self { Self(AtomicUsize::new(0)) }

    /// For a timer tick: `None` while any job is in flight, without changing the count.
    fn try_enter(&'static self) -> Option<BusyGuard> {
        self.0.compare_exchange(0, 1, Acquire, Relaxed).ok()?;
        Some(BusyGuard(&self.0))
    }

    /// For a forced read, even while another job is still running.
    fn enter(&'static self) -> BusyGuard {
        self.0.fetch_add(1, Acquire);
        BusyGuard(&self.0)
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) { self.0.fetch_sub(1, Release); }
}

static BUSY: Busy = Busy::new();

/// One line out of a toast's text elements.
fn one_line(parts: &[String]) -> String {
    parts.iter().flat_map(|p| p.split_whitespace()).collect::<Vec<_>>().join(" ")
}

fn note(n: &UserNotification) -> windows::core::Result<Note> {
    let texts = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?.GetTextElements()?;
    let parts: Vec<String> = texts.into_iter().filter_map(|t| t.Text().ok().map(|s| s.to_string())).collect();
    let app = n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|s| s.to_string()).unwrap_or_default();
    let aumid = n.AppInfo().and_then(|a| a.AppUserModelId()).map(|s| s.to_string()).unwrap_or_default();
    Ok(Note { id: n.Id()?, aumid, app, text: one_line(&parts) })
}

fn read() -> windows::core::Result<Option<Vec<Note>>> {
    let l = UserNotificationListener::Current()?;
    if l.GetAccessStatus()? != UserNotificationListenerAccessStatus::Allowed {
        return Ok(None);
    }
    let all = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    let mut v: Vec<Note> = all.into_iter().filter_map(|n| note(&n).ok()).collect();
    v.reverse(); // newest first
    Ok(Some(v))
}

// GetNotificationsAsync can make WpnUserService rewrite hundreds of MiB even
// when no toast changed. Use timestamps and sizes as hints only, never read the DB.
type Stamp = [Option<(SystemTime, u64)>; 2];

fn stamp() -> Stamp {
    let Some(root) = std::env::var_os("LOCALAPPDATA") else { return [None; 2] };
    let dir = std::path::PathBuf::from(root).join(r"Microsoft\Windows\Notifications");
    ["wpndatabase.db", "wpndatabase.db-wal"].map(|name| {
        let file = dir.join(name).metadata().ok()?;
        Some((file.modified().ok()?, file.len()))
    })
}

struct Snapshot {
    files: Stamp,
    at: Instant,
    delay: Duration,
}

impl Snapshot {
    fn due(&self, files: Stamp, age: Duration) -> bool {
        age >= Duration::from_secs(600) || (files != self.files && age >= self.delay)
    }

    fn next_delay(last: Option<&Self>, unchanged: bool) -> Duration {
        match last {
            Some(s) if unchanged => (s.delay * 2).min(Duration::from_secs(30)),
            _ => Duration::from_secs(4),
        }
    }
}

static LAST_SNAP: Mutex<Option<Snapshot>> = Mutex::new(None);

fn poll_due() -> bool { LAST_SNAP.lock().unwrap().as_ref().is_none_or(|s| s.due(stamp(), s.at.elapsed())) }

fn refresh_list(force: bool) {
    let mut last = LAST_SNAP.lock().unwrap();
    if !force && last.as_ref().is_some_and(|s| !s.due(stamp(), s.at.elapsed())) { return; }
    let next = read().ok().flatten();
    let mut list = LIST.lock().unwrap();
    let delay = Snapshot::next_delay(last.as_ref(), *list == next); // back off unrelated writes; sample after enumeration
    *list = next;
    *last = Some(Snapshot { files: stamp(), at: Instant::now(), delay });
}

/// Timer ticks share a cache. Opening the calendar and user actions force a read.
fn run(f: Option<Box<dyn FnOnce(&UserNotificationListener) + Send>>, force: bool) {
    let Some(guard) = (if force { Some(BUSY.enter()) } else { BUSY.try_enter() }) else { return };
    crate::shared::spawn(move || {
        let _busy = guard;
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        if let Some(f) = f && let Ok(l) = UserNotificationListener::Current() { f(&l); }
        refresh_list(force);
        remember_list();
    });
}

pub fn refresh() { run(None, false); }

pub fn opened() {
    remember_list();
    run(None, true);
}

const MAX_SEEN: usize = 1024;

#[derive(Default)]
struct Seen {
    live: HashSet<u32>,
    recent: VecDeque<u32>,
    recent_set: HashSet<u32>,
}

impl Seen {
    fn remember_recent(&mut self, id: u32) {
        if self.live.contains(&id) || !self.recent_set.insert(id) {
            return;
        }
        self.recent.push_back(id);
        while self.recent.len() > MAX_SEEN {
            if let Some(old) = self.recent.pop_front() {
                self.recent_set.remove(&old);
            }
        }
    }

    fn take_recent(&mut self, id: u32) {
        if self.recent_set.remove(&id) {
            self.recent.retain(|&x| x != id);
        }
    }
}

/// Notifications that came since the last look, for the bar's pop-up.
pub static FRESH: Mutex<Vec<Note>> = Mutex::new(Vec::new());
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn record_seen(seen: &mut Option<Seen>, ids: &[u32]) {
    if let Some(s) = seen.as_mut() {
        for &id in ids {
            s.remember_recent(id);
        }
    }
}

/// Records every notification currently listed in Calendar as seen so a later poll does not re-pop them.
fn remember_listed(seen: &mut Option<Seen>, now: &[Note]) { let _ = fresh(seen, now); }

fn remember_list() {
    if let Some(v) = LIST.lock().unwrap().as_ref() { remember_listed(&mut SEEN.lock().unwrap(), v); }
}

/// Records an opened notification as seen immediately, initializing from the listed panel items if needed.
fn mark_seen_in(seen: &mut Option<Seen>, listed: Option<&[Note]>, id: u32) {
    if seen.is_none() && let Some(now) = listed { remember_listed(seen, now); }
    seen.get_or_insert_with(Seen::default).remember_recent(id);
}

pub fn mark_seen(id: u32) {
    let list = LIST.lock().unwrap();
    mark_seen_in(&mut SEEN.lock().unwrap(), list.as_deref(), id);
}

/// What is new in `now`; the first look only remembers.
/// Live IDs stay tracked in full, and vanished IDs stay remembered up to `MAX_SEEN`
/// (in last-seen order) so transient gaps or disappear/reappear cycles do not re-toast.
fn fresh(seen: &mut Option<Seen>, now: &[Note]) -> Vec<Note> {
    let new_live: HashSet<u32> = now.iter().map(|n| n.id).collect();
    match seen.as_mut() {
        None => {
            *seen = Some(Seen { live: new_live, ..Seen::default() });
            Vec::new()
        }
        Some(s) => {
            let new: Vec<Note> = now.iter().filter(|n| !s.live.contains(&n.id) && !s.recent_set.contains(&n.id)).cloned().collect();
            for n in now {
                s.take_recent(n.id);
            }
            let old_live = std::mem::replace(&mut s.live, new_live);
            for id in old_live {
                if !s.live.contains(&id) {
                    s.remember_recent(id);
                }
            }
            new
        }
    }
}

/// Whether a pop-up may show now: not over a game, a presentation, in quiet hours or under "Do not disturb".
pub fn welcome() -> bool {
    let mut quns = 0;
    !crate::quiet::on() && unsafe { windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut quns) < 0 || quns == 5 } // QUNS_ACCEPTS_NOTIFICATIONS
}

/// Looks for new notifications and, with `pop`, tells the bar; nothing pops up over a game, a presentation, in quiet hours
/// or with "Do not disturb" on: the list has it all the same.
// shortcut: asked every 4 s; Windows gives its own event only to packaged apps
pub fn poll(pop: bool) {
    if !poll_due() { return; } // skip spawning a COM worker thread when wpndatabase.db has not changed
    let Some(guard) = BUSY.try_enter() else { return };
    crate::shared::spawn(move || {
        let _busy = guard;
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        refresh_list(false);
        let new = LIST.lock().unwrap().as_ref().map(|v| fresh(&mut SEEN.lock().unwrap(), v)); // also without `pop`: what came meanwhile is no news later
        if let Some(new) = new {
            if pop && !new.is_empty() && welcome() {
                FRESH.lock().unwrap().extend(new.into_iter().take(ROWS));
                unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(super::BAR.load(Relaxed) as _, super::TOAST, 0, 0) };
            }
        }
    });
}

// UserNotificationListener exposes the source app ID, not a toast activation callback.
// Only a confirmed match to an existing taskbar window may take focus.
fn same_app(source: &str, window: &str) -> bool {
    !source.is_empty() && source.eq_ignore_ascii_case(window)
}

pub fn activate(id: u32) -> bool {
    let source = LIST.lock().unwrap().iter().flatten().find(|n| n.id == id).map(|n| n.aumid.clone());
    let Some(source) = source.filter(|s| !s.is_empty()) else { return false };
    let wins: Vec<_> = crate::BTNS.with_borrow(|b| b.iter().flat_map(|b| b.wins.iter().copied()).collect());
    for w in wins {
        unsafe {
            if windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(w) != 0
                && same_app(&source, &crate::buttons::win_meta(w).0) {
                winrust_common::fg::force_restore(w);
                return windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() == w;
            }
        }
    }
    false
}

pub fn dismiss(id: u32) {
    if let Some(v) = LIST.lock().unwrap().as_mut() {
        v.retain(|n| n.id != id); // the row goes at once; the read after corrects it
    }
    record_seen(&mut SEEN.lock().unwrap(), &[id]);
    run(Some(Box::new(move |l| _ = l.RemoveNotification(id))), true);
}

pub fn clear() {
    let ids: Vec<u32> = LIST.lock().unwrap().as_mut().map(|v| v.drain(..).map(|n| n.id).collect()).unwrap_or_default();
    record_seen(&mut SEEN.lock().unwrap(), &ids);
    run(Some(Box::new(move |l| {
        let _ = l.ClearNotifications(); // fails for an unpackaged app like this one: they came back on the next look (#315)
        for id in ids {
            let _ = l.RemoveNotification(id);
        }
    })), true);
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_an_exact_nonempty_app_id_can_route_a_toast() {
        assert!(super::same_app("Mail!App", "mail!app"));
        assert!(!super::same_app("", ""));
        assert!(!super::same_app("Mail", "Mail!App"));
    }

    #[test]
    fn only_what_came_since_the_last_look_is_fresh() {
        let n = |id| super::Note { id, aumid: String::new(), app: String::new(), text: String::new() };
        let ids = |v: Vec<super::Note>| v.iter().map(|n| n.id).collect::<Vec<_>>();
        let mut seen = None;
        assert!(super::fresh(&mut seen, &[n(1), n(2)]).is_empty()); // the bar just started
        assert_eq!(ids(super::fresh(&mut seen, &[n(3), n(2)])), [3]);
        assert!(super::fresh(&mut seen, &[n(2)]).is_empty());
    }

    #[test]
    fn transient_empty_poll_and_reappearance_do_not_retoast() {
        let n = |id| super::Note { id, aumid: String::new(), app: String::new(), text: String::new() };
        let ids = |v: Vec<super::Note>| v.iter().map(|n| n.id).collect::<Vec<_>>();
        let mut seen = None;
        assert!(super::fresh(&mut seen, &[n(1), n(2)]).is_empty());
        assert!(super::fresh(&mut seen, &[]).is_empty());
        assert!(super::fresh(&mut seen, &[n(1), n(2)]).is_empty());
        assert!(super::fresh(&mut seen, &[n(2)]).is_empty());
        assert_eq!(ids(super::fresh(&mut seen, &[n(1), n(3)])), [3]);
    }

    #[test]
    fn dismiss_and_clear_record_ids_only_after_initial_poll() {
        let n = |id| super::Note { id, aumid: String::new(), app: String::new(), text: String::new() };
        let mut seen = None;
        super::record_seen(&mut seen, &[10]);
        assert!(seen.is_none());
        assert!(super::fresh(&mut seen, &[n(1)]).is_empty());
        super::record_seen(&mut seen, &[10, 11]);
        assert!(super::fresh(&mut seen, &[n(1), n(10), n(11)]).is_empty());
    }

    #[test]
    fn seen_history_is_bounded_and_preserves_live_ids() {
        let n = |id| super::Note { id, aumid: String::new(), app: String::new(), text: String::new() };
        let mut seen = None;
        assert!(super::fresh(&mut seen, &[n(1)]).is_empty());
        // Long-lived id 1 stays live across > MAX_SEEN vanished notifications and a 1-poll gap.
        for id in 2..=super::MAX_SEEN as u32 + 50 {
            let _ = super::fresh(&mut seen, &[n(1), n(id)]);
        }
        let _ = super::fresh(&mut seen, &[n(9999)]);
        assert!(super::fresh(&mut seen, &[n(1)]).is_empty());
        // Dismissing at capacity never evicts a live id.
        super::record_seen(&mut seen, &[5000]);
        assert!(super::fresh(&mut seen, &[n(1), n(5000)]).is_empty());
        // Vanished history stays strictly bounded and coherent.
        let state = seen.as_ref().unwrap();
        assert!(state.recent.len() <= super::MAX_SEEN);
        assert_eq!(state.recent.len(), state.recent_set.len());
        assert!(state.recent.iter().all(|id| state.recent_set.contains(id) && !state.live.contains(id)));
        // More than MAX_SEEN simultaneous live IDs never evict each other or re-toast.
        let big: Vec<_> = (20_000..20_000 + super::MAX_SEEN as u32 + 20).map(n).collect();
        let _ = super::fresh(&mut seen, &big);
        assert!(super::fresh(&mut seen, &big).is_empty());
    }

    #[test]
    fn idle_ticks_skip_enumeration_but_changes_and_reconciliation_refresh() {
        use super::*;
        let files = [Some((SystemTime::UNIX_EPOCH, 1)), None];
        let s = Snapshot { files, at: Instant::now(), delay: Duration::from_secs(4) };
        assert!(!s.due(files, Duration::from_secs(300)));
        assert!(!s.due([None; 2], Duration::from_secs(1)));
        assert!(s.due([None; 2], Duration::from_secs(4)));
        assert!(s.due(files, Duration::from_secs(600)));
    }

    #[test]
    fn toast_lines_become_one() {
        assert_eq!(super::one_line(&["Title".into(), "two\r\n lines".into(), String::new()]), "Title two lines");
    }

    #[test]
    fn timer_ticks_skip_while_any_job_is_in_flight() {
        static BUSY: super::Busy = super::Busy::new();
        let tick = BUSY.try_enter().unwrap();
        assert!(BUSY.try_enter().is_none()); // a second tick does not start another read
        let forced = BUSY.enter(); // opening or dismissing runs anyway
        assert!(BUSY.try_enter().is_none());
        drop(tick);
        assert!(BUSY.try_enter().is_none()); // the forced job is still in flight
        drop(forced);
        assert!(BUSY.try_enter().is_some()); // all finished: ticks run again
    }

    #[test]
    fn busy_clears_only_when_the_last_forced_job_finishes() {
        static BUSY: super::Busy = super::Busy::new();
        let first = BUSY.enter();
        let second = BUSY.enter();
        drop(first);
        assert!(BUSY.try_enter().is_none());
        drop(second);
        assert!(BUSY.try_enter().is_some());
    }

    #[test]
    fn a_worker_closed_before_it_starts_releases_busy() {
        static BUSY: super::Busy = super::Busy::new();
        let guard = BUSY.try_enter().unwrap();
        // shared::spawn drops the closure when Windows refuses the thread, and the guard with it.
        let worker = move || { let _busy = guard; };
        drop(worker);
        assert!(BUSY.try_enter().is_some());
    }

    #[test]
    fn calendar_viewed_notifications_do_not_repop_after_closing() {
        let n = |id| super::Note { id, aumid: String::new(), app: String::new(), text: String::new() };
        let ids = |v: Vec<super::Note>| v.iter().map(|n| n.id).collect::<Vec<_>>();
        // When SEEN is already initialized (normal poll happened before Calendar opened).
        let mut seen = None;
        assert!(super::fresh(&mut seen, &[n(1)]).is_empty());
        // A new notification arrives and is viewed in Calendar via opened()/refresh().
        super::remember_listed(&mut seen, &[n(2), n(1)]);
        // Poll after Calendar closes must not re-pop id 2, while a newer id 3 still pops.
        assert!(super::fresh(&mut seen, &[n(2), n(1)]).is_empty());
        assert_eq!(ids(super::fresh(&mut seen, &[n(3), n(2), n(1)])), [3]);

        // When SEEN was still None (Calendar opened before the first poll).
        let mut seen = None;
        super::remember_listed(&mut seen, &[n(10), n(11)]);
        assert!(super::fresh(&mut seen, &[n(10), n(11)]).is_empty());
        assert_eq!(ids(super::fresh(&mut seen, &[n(12), n(10), n(11)])), [12]);
    }

    #[test]
    fn opened_notification_marked_seen_does_not_repop() {
        let n = |id| super::Note { id, aumid: String::new(), app: String::new(), text: String::new() };
        let ids = |v: Vec<super::Note>| v.iter().map(|n| n.id).collect::<Vec<_>>();
        // When SEEN is initialized and a clicked notification was not in SEEN yet.
        let mut seen = None;
        assert!(super::fresh(&mut seen, &[n(1)]).is_empty());
        super::mark_seen_in(&mut seen, Some(&[n(2), n(1)]), 2);
        assert!(super::fresh(&mut seen, &[n(2), n(1)]).is_empty());
        assert_eq!(ids(super::fresh(&mut seen, &[n(3), n(2), n(1)])), [3]);

        // When SEEN is None and the user clicks a listed notification before the first poll.
        let mut seen = None;
        super::mark_seen_in(&mut seen, Some(&[n(5), n(4)]), 5);
        assert!(super::fresh(&mut seen, &[n(5), n(4)]).is_empty());
        assert_eq!(ids(super::fresh(&mut seen, &[n(6), n(5), n(4)])), [6]);

        // When SEEN is None and LIST is None, the clicked id itself is still suppressed.
        let mut seen = None;
        super::mark_seen_in(&mut seen, None, 7);
        assert!(super::fresh(&mut seen, &[n(7)]).is_empty());
        assert_eq!(ids(super::fresh(&mut seen, &[n(8), n(7)])), [8]);
    }

    #[test]
    fn snapshot_backoff_is_bounded_and_resets_on_change() {
        use super::*;
        let mut snap = Snapshot { files: [None; 2], at: Instant::now(), delay: Duration::from_secs(4) };
        let mut delays = Vec::new();
        for _ in 0..5 {
            snap.delay = Snapshot::next_delay(Some(&snap), true);
            delays.push(snap.delay);
        }
        assert_eq!(
            delays,
            [Duration::from_secs(8), Duration::from_secs(16), Duration::from_secs(30), Duration::from_secs(30), Duration::from_secs(30)]
        );
        assert_eq!(Snapshot::next_delay(Some(&snap), false), Duration::from_secs(4));
        assert_eq!(Snapshot::next_delay(None, true), Duration::from_secs(4));
    }
}

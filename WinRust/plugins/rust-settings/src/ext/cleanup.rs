//! Temporary files and Recycle Bin measurement and cleanup.

use winrust_common::files::{TEMP_AGE, clean_dir, dir_bytes};
use std::{
    ptr::null,
    sync::{Mutex, atomic::{AtomicU64, Ordering::Relaxed}},
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::*;

static TEMP_BYTES: AtomicU64 = AtomicU64::new(u64::MAX);

pub(super) const BIN_UNSET: u64 = u64::MAX;
pub(super) const BIN_BUSY: u64 = u64::MAX - 1;
/// BIN_UNSET: not measured yet; BIN_BUSY: query in flight off the UI thread (#720).
pub static BIN_BYTES: AtomicU64 = AtomicU64::new(BIN_UNSET);

fn temp_dir() -> std::path::PathBuf {
    std::env::temp_dir()
}

const TEMP_EVERY: Duration = Duration::from_secs(600);
static TEMP_AT: Mutex<Option<Instant>> = Mutex::new(None);

fn temp_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.duration_since(t) >= TEMP_EVERY)
}

/// Measures the temp folder in a thread; `done` runs afterwards. Not again for 10 minutes: tens of thousands of files take
/// seconds of a core.
pub fn measure_temp(done: impl FnOnce() + Send + 'static) {
    {
        let Ok(mut at) = TEMP_AT.lock() else { return };
        if !temp_due(*at, Instant::now()) {
            return;
        }
        *at = Some(Instant::now());
    }
    std::thread::spawn(move || {
        TEMP_BYTES.store(dir_bytes(&temp_dir(), TEMP_AGE), Relaxed);
        done();
    });
}

/// Deletes the user's temp files older than a day, in a thread; `done` gets the message to show.
pub fn clean_temp(done: impl FnOnce(String) + Send + 'static) {
    std::thread::spawn(move || {
        let (b, n) = clean_dir(&temp_dir(), TEMP_AGE);
        TEMP_BYTES.store(dir_bytes(&temp_dir(), TEMP_AGE), Relaxed);
        done(tf!("Удалено файлов: {} ({})", "Files deleted: {} ({})", ar: "الملفات المحذوفة: {} ({})", ja: "削除したファイル: {} ({})", pt: "Arquivos excluídos: {} ({})", zh: "已删除文件：{}（{}）", es: "Archivos eliminados: {} ({})", de: "Gelöschte Dateien: {} ({})", fr: "Fichiers supprimés : {} ({})", tr: "Silinen dosyalar: {} ({})", tw: "已刪除檔案：{}（{}）", uk: "Видалено файлів: {} ({})", n, crate::power::size(b)));
    });
}

fn measuring_text() -> String {
    t!("считаю…", "measuring…", ar: "جارٍ القياس…", ja: "測定中…", pt: "medindo…", zh: "正在计算…", es: "midiendo…", de: "wird gemessen …", fr: "mesure…", tr: "ölçülüyor…", tw: "正在計算…", uk: "обчислюю…").into()
}

pub fn temp_text() -> String {
    match TEMP_BYTES.load(Relaxed) {
        u64::MAX => measuring_text(),
        b => crate::power::size(b),
    }
}

/// Size of the recycle bin (all drives).
pub fn bin_bytes() -> u64 {
    use windows_sys::Win32::UI::Shell::*;
    let mut i: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    i.cbSize = size_of::<SHQUERYRBINFO>() as u32;
    if unsafe { SHQueryRecycleBinW(null(), &mut i) } == 0 { i.i64Size.max(0) as u64 } else { 0 }
}

pub(super) fn begin_bin(slot: &AtomicU64) -> bool {
    slot.swap(BIN_BUSY, Relaxed) != BIN_BUSY
}

pub(super) fn finish_bin(slot: &AtomicU64, bytes: u64) -> bool {
    slot.compare_exchange(BIN_BUSY, bytes.min(BIN_BUSY - 1), Relaxed, Relaxed).is_ok()
}

/// Measures the recycle bin in a thread: SHQueryRecycleBinW walks every drive and can stall on an empty card reader (#720).
/// Every visit of the page counts again, one query at a time; a stale result is dropped if `empty_bin` cleared the bin meanwhile.
pub fn measure_bin(done: impl FnOnce() + Send + 'static) {
    if !begin_bin(&BIN_BYTES) {
        return;
    }
    std::thread::spawn(move || {
        if finish_bin(&BIN_BYTES, bin_bytes()) {
            done();
        }
    });
}

pub(super) fn format_bin(raw: u64) -> String {
    match raw {
        BIN_UNSET | BIN_BUSY => measuring_text(),
        0 => t!("пуста", "empty", ar: "فارغ", ja: "空", pt: "vazia", zh: "空", es: "vacía", de: "leer", fr: "vide", tr: "boş", tw: "空白", uk: "порожня").into(),
        b => crate::power::size(b),
    }
}

pub fn bin_text() -> String {
    format_bin(BIN_BYTES.load(Relaxed))
}

/// Empties the recycle bin; Windows asks for the confirmation itself. Returns false when it was refused or cancelled.
pub fn empty_bin(hwnd: HWND) -> bool {
    use windows_sys::Win32::UI::Shell::*;
    let ok = unsafe { SHEmptyRecycleBinW(hwnd, null(), SHERB_NOSOUND) == 0 };
    if ok {
        BIN_BYTES.store(0, Relaxed);
    }
    ok
}

// ---- night light ----
// Windows' own night light is an undocumented per-build registry blob, so this is a colour-temperature filter of its own:
// a gamma ramp on every display, kept by a small background process of this exe (`--nightlight`) that follows the setting.


#[cfg(test)]
mod temp_tests {
    use super::*;

    #[test]
    fn temp_is_measured_again_only_after_ten_minutes() {
        let t = Instant::now();
        assert!(temp_due(None, t));
        assert!(!temp_due(Some(t), t + TEMP_EVERY - Duration::from_secs(1)));
        assert!(temp_due(Some(t), t + TEMP_EVERY));
    }
}

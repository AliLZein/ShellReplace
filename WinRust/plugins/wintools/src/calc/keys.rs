//! What the calculator's buttons do to the text in the field.
use super::{eval::{FUNCS, calc}, num::Num, ui::{FIELD, STORED, equals, item, put, store}};
use crate::gui::*;

/// The selected part of the field `f`, or the caret twice.
fn selection(f: HWND) -> (usize, usize) {
    let (mut from, mut to) = (0u32, 0u32);
    send(f, EM_GETSEL, &mut from as *mut u32 as usize, &mut to as *mut u32 as isize);
    (from as usize, to as usize)
}

/// Types `s` at the caret of the field `f`, in place of what is selected.
fn insert(f: HWND, s: &str) {
    send(f, EM_REPLACESEL, 1, w(s).as_ptr() as isize);
}

/// `s` with the other sign: "-(…)" around it, or taken off when that bracket closes at the very end.
pub(super) fn negated(s: &str) -> String {
    let whole = |r: &&str| {
        let mut depth = 0;
        r.chars().all(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth >= 0
        })
    };
    s.strip_prefix("-(").and_then(|r| r.strip_suffix(')')).filter(whole).map_or_else(|| format!("-({s})"), str::to_string)
}

/// Update memory with `M+` / `M−`, keeping the previous value if the result overflows `f64`.
pub(super) fn memory_step(stored: Num, v: Num, add: bool) -> Num {
    let next = if add { stored.add(v) } else { stored.sub(v) };
    if next.v.is_finite() { next } else { stored }
}

pub(super) fn press(h: HWND, key: &str) {
    let f = item(FIELD);
    let s = text(f);
    match key {
        "C" => put(""),
        "=" => equals(h),
        "⌫" => {
            let (from, to) = selection(f);
            if from == to {
                send(f, EM_SETSEL, from.saturating_sub(1), to as isize);
            }
            insert(f, "");
        }
        "±" => put(&negated(&s)),
        "MC" => store(Num::default()),
        "MR" => insert(f, &STORED.get().show()),
        "M+" | "M−" => {
            if let Some(v) = calc(&s) {
                store(memory_step(STORED.get(), v, key == "M+"));
            }
        }
        k if FUNCS.contains(&k) || k == "exp" => insert(f, &format!("{k}(")),
        "A" | "B" | "C " | "D" | "E" | "F" => {
            // the digits before the caret may turn into a 0x literal
            let (from, to) = selection(f);
            let units: Vec<u16> = s.encode_utf16().collect();
            let head = with_hex_digit(&String::from_utf16_lossy(&units[..from.min(units.len())]), &key.trim().to_lowercase());
            send(f, EM_SETSEL, 0, to as isize);
            insert(f, &head);
        }
        k => insert(f, k),
    }
}

/// `s` with a hex digit typed after it: it continues the open 0x literal, or makes one of the digits before it (1, F = 0x1f).
pub(super) fn with_hex_digit(s: &str, digit: &str) -> String {
    if s.rfind("0x").is_some_and(|i| s[i + 2..].chars().all(|c| c.is_ascii_hexdigit())) { return format!("{s}{digit}"); }
    let head = s.trim_end_matches(|c: char| c.is_ascii_digit());
    format!("{head}0x{}{digit}", &s[head.len()..])
}

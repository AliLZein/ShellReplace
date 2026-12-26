//! The values of the rows on screen, kept between frames, and how rows group into cards.

use super::*;
use std::{collections::HashMap, rc::Rc};

/// A row's value as it was last read.
#[derive(Clone)]
pub(super) enum Value {
    Text(Rc<str>),
    Switch(Option<bool>),
    Level(Option<f32>),
}

thread_local! {
    /// The values of the rows on screen by row: a frame of a hover or a scroll must not ask the audio service, the display
    /// driver and the registry again.
    static VALUES: RefCell<HashMap<usize, Value>> = RefCell::new(HashMap::new());
}

/// Something may have changed: the next paint reads the rows' values again.
pub(crate) fn stale() {
    super::paint::forget_frame();
    VALUES.with_borrow_mut(HashMap::clear);
    security::stale();
    audio::forget();
}

pub(super) fn value(i: usize, read: impl FnOnce() -> Value) -> Value {
    if let Some(v) = VALUES.with_borrow(|m| m.get(&i).cloned()) {
        return v;
    }
    let v = read(); // outside the borrow: a COM call can run the window procedure
    VALUES.with_borrow_mut(|m| m.insert(i, v.clone()));
    v
}

pub(super) fn value_text(i: usize, read: impl FnOnce() -> String) -> Rc<str> {
    match value(i, || Value::Text(read().into())) {
        Value::Text(s) => s,
        _ => "".into(),
    }
}

pub(super) fn value_switch(i: usize, read: impl FnOnce() -> Option<bool>) -> Option<bool> {
    match value(i, || Value::Switch(read())) {
        Value::Switch(v) => v,
        _ => None,
    }
}

/// The groups of a page's rows as (first, end): each starts at a header (the first one may have none).
pub(super) fn groups(heads: &[bool]) -> Vec<(usize, usize)> {
    let starts: Vec<usize> = (0..heads.len()).filter(|&i| i == 0 || heads[i]).collect();
    starts.iter().enumerate().map(|(k, &s)| (s, starts.get(k + 1).copied().unwrap_or(heads.len()))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_in_one_group_that_starts_at_its_header() {
        assert_eq!(groups(&[true, false, false, true, false]), [(0, 3), (3, 5)]);
        assert_eq!(groups(&[false, false, true]), [(0, 2), (2, 3)]);
        assert!(groups(&[]).is_empty());
    }
}

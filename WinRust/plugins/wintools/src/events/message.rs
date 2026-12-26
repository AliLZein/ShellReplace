//! The text of an event, as its publisher words it.
use super::Evt;
use crate::gui::{from_w, w};
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::EventLog::*;

/// The publishers asked so far: opening one for every event is slow.
#[derive(Default)]
pub(super) struct Publishers(HashMap<String, EVT_HANDLE>);

impl Drop for Publishers {
    fn drop(&mut self) {
        for &meta in self.0.values().filter(|&&m| m != 0) {
            unsafe { EvtClose(meta) };
        }
    }
}

/// The publisher's text for the event, empty when it has none.
pub(super) fn said<'a>(e: &'a Evt, publishers: &mut Publishers) -> &'a str {
    e.said.get_or_init(|| unsafe {
        let meta = *publishers.0.entry(e.provider.clone()).or_insert_with(|| EvtOpenPublisherMetadata(0, w(&e.provider).as_ptr(), null(), 0, 0));
        if meta == 0 {
            return String::new();
        }
        let mut used = 0;
        EvtFormatMessage(meta, e.h, 0, 0, null(), EvtFormatMessageEvent, 0, null_mut(), &mut used);
        let mut b = vec![0u16; used as usize + 1];
        let ok = used > 0 && EvtFormatMessage(meta, e.h, 0, 0, null(), EvtFormatMessageEvent, b.len() as u32, b.as_mut_ptr(), &mut used) != 0;
        if ok { from_w(&b) } else { String::new() }
    })
}

/// What the lower box shows: the text and the raw XML; only the XML when there is no text.
pub(super) fn message(e: &Evt) -> String {
    match said(e, &mut Publishers::default()) {
        "" => e.xml.clone(),
        text => format!("{text}\n\n{}", e.xml),
    }
}

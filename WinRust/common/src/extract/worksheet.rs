//! Only the text of inline worksheet cells, not formula text or shared-string indices.
use quick_xml::{Reader, events::Event};

pub(super) fn inline_text(xml: &str, out: &mut String) -> Option<()> {
    let mut reader = Reader::from_str(xml);
    let mut depth = 0usize;
    let (mut cell, mut inline, mut rich, mut text) = (None, None, None, None);
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                depth += 1;
                match e.local_name().as_ref() {
                    b"c" if cell.is_none() => {
                        let inline_cell = e.try_get_attribute("t").ok()?.is_some_and(|a| a.value.as_ref() == b"inlineStr");
                        if inline_cell {
                            cell = Some(depth);
                        }
                    }
                    b"is" if cell == Some(depth - 1) => inline = Some(depth),
                    b"r" if inline == Some(depth - 1) => rich = Some(depth),
                    b"t" if inline == Some(depth - 1) || rich == Some(depth - 1) => text = Some(depth),
                    _ => {}
                }
            }
            Event::End(_) => {
                if text == Some(depth) {
                    text = None;
                }
                if rich == Some(depth) {
                    rich = None;
                }
                if inline == Some(depth) {
                    // Rich text runs in a cell may split a word. Separate cells, not runs.
                    out.push('\n');
                    inline = None;
                }
                if cell == Some(depth) {
                    cell = None;
                }
                depth = depth.checked_sub(1)?;
            }
            Event::Text(e) if text.is_some() => out.push_str(&e.xml10_content().ok()?),
            Event::CData(e) if text.is_some() => out.push_str(&e.decode().ok()?),
            Event::GeneralRef(e) if text.is_some() => {
                if let Some(c) = e.resolve_char_ref().ok()? {
                    out.push(c);
                } else {
                    out.push_str(quick_xml::escape::resolve_xml_entity(&e.decode().ok()?)?);
                }
            }
            Event::Eof => return (depth == 0).then_some(()),
            _ => {}
        }
    }
}

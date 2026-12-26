//! Screenshot toolbar preferences. A snip takes one snapshot for both drawing and hit testing.
use super::{SelAction, Tool, sel_item_meta};
use std::sync::{LazyLock, Mutex};

pub(super) const BUTTONS: &[(&str, SelAction)] = &[
    ("pen", SelAction::Tool(Tool::Pen)),
    ("box", SelAction::Tool(Tool::Rect)),
    ("ellipse", SelAction::Tool(Tool::Ellipse)),
    ("arrow", SelAction::Tool(Tool::Arrow)),
    ("type", SelAction::Tool(Tool::Text)),
    ("blur", SelAction::Tool(Tool::Blur)),
    ("redact", SelAction::Tool(Tool::Redact)),
    ("scroll", SelAction::Scroll),
    ("pin", SelAction::Pin),
    ("edit", SelAction::Edit),
    ("save", SelAction::Save),
    ("ocr", SelAction::Ocr),
    ("copy", SelAction::Copy),
];

type Order = Vec<(SelAction, bool)>;

fn path() -> std::path::PathBuf {
    crate::appdata_file("topbar-snip-buttons.txt")
}

fn tools(act: SelAction) -> bool {
    matches!(act, SelAction::Tool(_))
}

fn parse(text: &str) -> Order {
    let mut order = Order::new();
    for token in text.split_whitespace() {
        let key = match token.trim_start_matches('-') {
            // Preserve saved visibility/order from before OCR was renamed from "text".
            "text" => "ocr",
            other => other,
        };
        let Some(&(_, act)) = BUTTONS.iter().find(|p| p.0 == key) else { continue };
        if !order.iter().any(|p| p.0 == act) {
            order.push((act, !token.starts_with('-')));
        }
    }
    for &(_, act) in BUTTONS {
        if !order.iter().any(|p| p.0 == act) {
            order.push((act, true));
        }
    }
    order.sort_by_key(|p| !tools(p.0));
    order
}

fn encode(order: &[(SelAction, bool)]) -> String {
    order.iter().map(|&(act, visible)| {
        let key = BUTTONS.iter().find(|p| p.1 == act).unwrap().0;
        if visible { key.to_string() } else { format!("-{key}") }
    }).collect::<Vec<_>>().join(" ")
}

static ORDER: LazyLock<Mutex<Order>> = LazyLock::new(|| {
    Mutex::new(parse(&std::fs::read_to_string(path()).unwrap_or_default()))
});

pub(super) fn current() -> Order {
    ORDER.lock().unwrap().clone()
}

pub(crate) fn buttons() -> Vec<(&'static str, bool, bool)> {
    current().iter().map(|&(act, visible)| (sel_item_meta(act).1, tools(act), visible)).collect()
}

pub(crate) fn change(index: usize, op: usize) {
    let mut order = current();
    if op == 2 {
        order[index].1 = !order[index].1;
    } else {
        let target = if op == 0 { index.saturating_sub(1) } else { index + 1 };
        if target >= order.len() || tools(order[index].0) != tools(order[target].0) {
            return;
        }
        order.swap(index, target);
    }
    if std::fs::write(path(), encode(&order)).is_ok() {
        *ORDER.lock().unwrap() = order;
    }
}

pub(crate) fn reset() {
    let _ = std::fs::remove_file(path());
    *ORDER.lock().unwrap() = parse("");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_round_trips_hidden_actions_and_keeps_groups_separate() {
        let order = parse("copy -box pen -pin -text");
        assert_eq!(order[0], (SelAction::Tool(Tool::Rect), false));
        assert_eq!(order[1], (SelAction::Tool(Tool::Pen), true));
        assert_eq!(order.iter().find(|p| !tools(p.0)), Some(&(SelAction::Copy, true)));
        assert!(order.contains(&(SelAction::Ocr, false)));
        assert!(order.contains(&(SelAction::Tool(Tool::Text), true)));
        assert_eq!(order.len(), BUTTONS.len());
        assert_eq!(parse(&encode(&order)), order);
    }
}

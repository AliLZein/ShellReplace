//! What may be disabled or uninstalled here.

/// Disabling one of these can leave no screen, disk or input to undo it with.
pub(super) const PROTECTED: [&str; 12] = ["usb", "system", "computer", "diskdrive", "display", "keyboard", "mouse", "hidclass", "hdc", "scsiadapter", "volume", "processor"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Guard {
    Free,
    Warn,
    Refuse,
}

/// How hard it is to uninstall a device here. A graphics card may go, after a second warning: Windows' own driver takes
/// the screen over, and the card is back after a restart.
pub(super) fn removal(class: &str, absent: bool) -> Guard {
    let class = class.to_lowercase();
    match class.as_str() {
        _ if absent => Guard::Free,
        "display" => Guard::Warn,
        c if PROTECTED.contains(&c) => Guard::Refuse,
        _ => Guard::Free,
    }
}

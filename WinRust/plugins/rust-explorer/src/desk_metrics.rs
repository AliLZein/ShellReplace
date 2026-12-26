//! Desktop icon metrics: the icon size, the grid cell and the label font, in DIP.
//!
//! Kept apart from the shell code so the numbers can be reasoned about (and tested) without Windows.

/// (icon, cell width, cell height) in DIP for the desktop size preset `scale` (percent).
///
/// Modelled on the Windows 11 presets: the default is Medium (48 DIP), not the 32 DIP Small, and
/// the cell only grows with the icon plus the label it has to fit, not linearly with the preset.
pub(crate) fn desktop_metrics(scale: u32) -> (i32, i32, i32) {
    match scale {
        75 => (32, 76, 78),   // Small
        85 => (40, 76, 88),   // Compact-Medium (kept for the old preset)
        125 => (64, 92, 114), // Large
        _ => (48, 78, 98),    // 100: Medium, the Windows 11 default
    }
}

/// Label font size in px from the system icon font height `base_h`.
///
/// `base_h` is the shell's own icon title LOGFONT height (e.g. 12 at 100% DPI, 15 at 125%), so it
/// is used as-is: the same character height the system desktop draws its labels with.
///
/// `scale` is accepted for the callers, but deliberately ignored: Windows keeps the icon title
/// font (`SPI_GETICONTITLELOGFONT`) whatever the icon preset, so a bigger icon does not mean a
/// bigger label.
pub(crate) fn label_font_px(base_h: i32, scale: u32) -> f32 {
    let _ = scale;
    (base_h as f32).clamp(10.5, 22.0)
}

/// A label font height at the label size `label` (percent), the user's own choice next to the icon size (#1112).
pub(crate) fn scaled_label_px(px: i32, label: u32) -> i32 {
    (px * label as i32 + 50) / 100
}

/// What a bigger label adds to the cell height, in DIP: the cell is made for two 16 DIP lines at 100%.
pub(crate) fn label_cell_extra(label: u32) -> i32 {
    (32 * (label as i32 - 100) / 100).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_11_sizes() {
        // Medium, the Windows 11 default: 48 DIP icons in a 78x98 cell
        assert_eq!(desktop_metrics(100), (48, 78, 98));
        // Small, Compact-Medium, Large
        assert_eq!(desktop_metrics(75), (32, 76, 78));
        assert_eq!(desktop_metrics(85), (40, 76, 88));
        assert_eq!(desktop_metrics(125), (64, 92, 114));
        // an unknown value falls back to the default instead of a tiny icon
        assert_eq!(desktop_metrics(37), (48, 78, 98));
    }

    #[test]
    fn cell_grows_with_the_icon_not_faster() {
        // the cell follows the icon: at 125% the icon is half again as wide, the gap must not double
        let (i100, cx100, cy100) = desktop_metrics(100);
        let (i125, cx125, cy125) = desktop_metrics(125);
        assert!(i125 > i100);
        assert!(
            cx125 - i125 <= cx100 - i100,
            "cell padding grew with the icon size"
        );
        assert!(
            cy125 - i125 <= cy100 - i100,
            "cell padding grew with the icon size"
        );
    }

    #[test]
    fn label_font_does_not_grow_with_the_icon_size() {
        // the label keeps the system icon font size: only the icons get bigger
        assert_eq!(label_font_px(12, 100), label_font_px(12, 125));
        assert_eq!(label_font_px(12, 75), label_font_px(12, 100));
    }

    #[test]
    fn label_size_is_the_users_choice() {
        // Small, Normal, Large at 100% and 150% scaling
        assert_eq!([85, 100, 125].map(|l| scaled_label_px(12, l)), [10, 12, 15]);
        assert_eq!([85, 100, 125].map(|l| scaled_label_px(18, l)), [15, 18, 23]);
        // two larger lines still fit in the cell, and a smaller label leaves the grid as it is
        assert_eq!([85, 100, 125].map(label_cell_extra), [0, 0, 8]);
    }
}

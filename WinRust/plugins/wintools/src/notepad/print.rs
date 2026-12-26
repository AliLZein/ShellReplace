use super::state::*;
use crate::{gui::*, richedit::*};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage},
    UI::Controls::Dialogs::*,
};

pub(super) fn print() {
    let e = edit();
    let mut pd: PRINTDLGW = unsafe { std::mem::zeroed() };
    pd.lStructSize = size_of::<PRINTDLGW>() as u32;
    pd.hwndOwner = main_h();
    pd.Flags = PD_RETURNDC | PD_NOSELECTION | PD_NOPAGENUMS;
    if unsafe { PrintDlgW(&mut pd) } == 0 {
        return;
    }
    let title = w(&name(&doc()));
    unsafe {
        let dc = pd.hDC;
        let mut di: DOCINFOW = std::mem::zeroed();
        di.cbSize = size_of::<DOCINFOW>() as i32;
        di.lpszDocName = title.as_ptr();
        // rich edit measures pages in twips (1/1440 inch)
        let twips = |index, dpi_index| GetDeviceCaps(dc, index as i32) * 1440 / GetDeviceCaps(dc, dpi_index as i32).max(1);
        let (width, height, margin) = (twips(HORZRES, LOGPIXELSX), twips(VERTRES, LOGPIXELSY), 1134);
        let area = RECT { left: margin, top: margin, right: width - margin, bottom: height - margin };
        if StartDocW(dc, &di) > 0 {
            // without PD_USEDEVMODECOPIES Windows leaves the copies to the program
            for _ in 0..pd.nCopies.max(1) {
                print_pages(e, dc, area);
            }
            EndDoc(dc);
        }
        DeleteDC(dc);
    }
}

/// Paper is white whatever the style on the screen, so the text is black while the pages are made. Redraw is off meanwhile: no flash.
fn print_pages(e: HWND, dc: HDC, area: RECT) {
    let mut scroll = POINT { x: 0, y: 0 };
    send(e, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
    let line = send(e, EM_GETFIRSTVISIBLELINE, 0, 0);
    let visible = unsafe { IsWindowVisible(e) } != 0; // turning redraw on again would show a hidden edit
    if visible {
        send(e, WM_SETREDRAW, 0, 0);
    }
    crate::theme::text_colour(e, 0);
    unsafe {
        let mut len_q: GETTEXTLENGTHEX = std::mem::zeroed();
        len_q.flags = GTL_NUMCHARS | GTL_PRECISE;
        len_q.codepage = 1200;
        let len = send(e, EM_GETTEXTLENGTHEX, &len_q as *const _ as usize, 0) as i32;
        let mut at = 0;
        while at < len {
            StartPage(dc);
            let mut f: FORMATRANGE = std::mem::zeroed();
            (f.hdc, f.hdcTarget, f.rc, f.rcPage) = (dc, dc, area, area);
            f.chrg = CHARRANGE { cpMin: at, cpMax: -1 };
            let next = send(e, EM_FORMATRANGE, 1, &f as *const _ as isize) as i32;
            EndPage(dc);
            if next <= at {
                break;
            }
            at = next;
        }
        send(e, EM_FORMATRANGE, 0, 0);
        crate::theme::colour(e);
        // the new colour scrolled to the caret; the text must be laid out down to the old line before it can scroll back there
        send(e, EM_LINEINDEX, line as usize, 0);
        send(e, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
        if visible {
            send(e, WM_SETREDRAW, 1, 0);
            InvalidateRect(e, std::ptr::null(), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

    /// "Prints" onto a white picture in memory: no printer, and the edit belongs to no visible window.
    #[test]
    fn a_dark_style_prints_dark_text_on_white_paper() {
        const LIGHT: u32 = 0x00E8_E6E6;
        const SIDE: i32 = 200;
        unsafe {
            LoadLibraryW(w("Msftedit.dll").as_ptr());
            let e = ctl(HWND_MESSAGE, "RICHEDIT50W", "", ES_MULTILINE as u32, 0, 1);
            assert!(!e.is_null());
            send(e, EM_SETTEXTMODE, TM_PLAINTEXT as usize, 0);
            // big letters have solid black inside whatever the machine's font smoothing: thin ones at the default size need not
            let mut big: CHARFORMATW = std::mem::zeroed();
            (big.cbSize, big.dwMask, big.yHeight) = (size_of::<CHARFORMATW>() as u32, 0x8000_0000 /* CFM_SIZE */, 24 * 20);
            send(e, EM_SETCHARFORMAT, SCF_DEFAULT as usize, &big as *const _ as isize);
            set_text(e, "MMMM MMMM");
            send(e, EM_SETBKGNDCOLOR, 0, 0x00FF_FFFF); // behind the text rich edit paints white on a printer, but this colour on a picture
            crate::theme::text_colour(e, LIGHT);

            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: SIDE, biHeight: -SIDE, biPlanes: 1, biBitCount: 32, ..bi.bmiHeader };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            let old = SelectObject(dc, bmp);
            let paper = std::slice::from_raw_parts_mut(bits as *mut u32, (SIDE * SIDE) as usize);
            paper.fill(0x00FF_FFFF);
            let twips = SIDE * 1440 / GetDeviceCaps(dc, LOGPIXELSX as i32);
            print_pages(e, dc, RECT { left: 0, top: 0, right: twips, bottom: twips });
            GdiFlush();

            assert_eq!(paper[paper.len() - 1] & 0xFF_FFFF, 0xFF_FFFF, "the paper stays white");
            let dark = paper.iter().filter(|&&p| p.to_le_bytes()[..3].iter().all(|&c| c < 0x80)).count();
            // white here: nothing was drawn; grey: drawn, but not black
            let darkest = paper.iter().map(|&p| p & 0xFF_FFFF).min_by_key(|p| p.to_le_bytes().iter().map(|&c| c as u32).sum::<u32>());
            assert!(dark > 0, "no dark pixel on the page, darkest {darkest:06X?}");
            // on the screen everything is as before
            let mut f: CHARFORMATW = std::mem::zeroed();
            f.cbSize = size_of::<CHARFORMATW>() as u32;
            send(e, 0x43A /* EM_GETCHARFORMAT */, SCF_DEFAULT as usize, &mut f as *mut _ as isize);
            assert_eq!(f.crTextColor, winrust_common::style::pal().text);
            assert_eq!((send(e, EM_GETMODIFY, 0, 0), send(e, EM_CANUNDO, 0, 0)), (0, 0));

            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            DestroyWindow(e);
        }
    }

    #[test]
    fn printing_keeps_the_scroll_position_and_a_hidden_edit_hidden() {
        unsafe {
            LoadLibraryW(w("Msftedit.dll").as_ptr());
            let e = ctl(HWND_MESSAGE, "RICHEDIT50W", "", WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32, 0, 1);
            assert!(!e.is_null());
            place(e, 0, 0, 400, 300);
            send(e, EM_SETTEXTMODE, TM_PLAINTEXT as usize, 0);
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let visible = || GetWindowLongW(e, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            for lines in [400, 20_000] {
                set_text(e, &"line\r\n".repeat(lines));
                let pos = || {
                    let mut p = POINT { x: 0, y: 0 };
                    send(e, EM_GETSCROLLPOS, 0, &mut p as *mut _ as isize);
                    (send(e, EM_GETFIRSTVISIBLELINE, 0, 0), p.y)
                };
                // the caret stays at the start, far out of view, and the first line shown is cut off
                send(e, EM_GETLINECOUNT, 0, 0); // lays out the whole text: until then it scrolls only a little way
                send(e, EM_LINESCROLL, 0, lines as isize * 3 / 4 - pos().0);
                send(e, EM_SETSCROLLPOS, 0, &POINT { x: 0, y: pos().1 + 3 } as *const _ as isize);
                let before = pos();
                assert_eq!(before.0, lines as isize * 3 / 4);
                print_pages(e, dc, RECT { left: 0, top: 0, right: 9000, bottom: 13000 });
                assert_eq!(pos(), before, "scroll position with {lines} lines");
            }
            assert!(visible());
            ShowWindow(e, SW_HIDE); // another tab came to the front while the print dialog was open
            print_pages(e, dc, RECT { left: 0, top: 0, right: 9000, bottom: 13000 });
            assert!(!visible(), "the hidden edit is shown");
            DeleteDC(dc);
            DestroyWindow(e);
        }
    }
}

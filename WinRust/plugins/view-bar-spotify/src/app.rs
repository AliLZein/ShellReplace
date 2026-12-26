//! Liga tudo: janelas, avisos do Windows, atalhos e o que cada item do menu faz.
use crate::{backdrop, bars, cover, customize, design::*, gfx::*, hotkeys, media::{self, Snap}, settings, theme::{self, Rgb, Theme}, volume, widget::*};
use std::{cell::RefCell, process::{Child, Command}, sync::{Arc, atomic::{AtomicIsize, Ordering::Relaxed}}, time::{Duration, Instant}};
use windows::{Win32::{Foundation::*, Graphics::{Direct2D::*, Gdi::*}, System::{LibraryLoader::GetModuleHandleW, Threading::*}, UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, Shell::ShellExecuteW, WindowsAndMessaging::*}}, core::*};

const WM_MEDIA: u32 = WM_APP + 1;
const WM_VOLUME: u32 = WM_APP + 2;
const WM_KEEP: u32 = WM_APP + 3;
const WM_PICK: u32 = WM_APP + 4;
const FRAME: usize = 1;
const SLOW: usize = 2;

pub struct Icons { pub prev: ID2D1PathGeometry, pub next: ID2D1PathGeometry, pub play: ID2D1PathGeometry, pub pause: ID2D1PathGeometry, pub arrow: ID2D1PathGeometry, pub note: ID2D1PathGeometry, pub logo: [ID2D1PathGeometry; 3], pub shuffle: Option<Text>, pub repeat: Option<Text>, pub once: Option<Text> }

pub struct App {
    pub gfx: Gfx, pub m: Arc<Snap>, pub theme: Theme, pub accent: Rgb, pub glass: bool, pub font: String, pub icons: Icons, pub ring: Option<ID2D1Bitmap>,
    pub started: Instant, pub hidden: bool, main: HWND, wheel: i32,
    // janelas emprestadas para fora durante o uso delas
    card: RefCell<Card>, menu: RefCell<Menu>, menu_on: bool, back: Back,
}

/// O processo do fundo 3D.
#[derive(Default)]
struct Back { child: Option<Child>, opened: Option<Instant>, next: Option<Instant>, quick: u32, looked: Option<Instant> }

static MAIN: AtomicIsize = AtomicIsize::new(0);
fn tell(msg: u32) { unsafe { let _ = PostMessageW(Some(HWND(MAIN.load(Relaxed) as _)), msg, WPARAM(0), LPARAM(0)); } }
/// O movimento do fundo mudou: abre agora, se for o caso.
pub fn keep() { tell(WM_KEEP) }
/// Abre a escolha de imagem, fora de qualquer outra tarefa da janela.
pub fn pick() { tell(WM_PICK) }
pub fn ask_name(pid: u32) -> String { format!("ViewBarSpotify.rust.personalizar.{pid}") }

thread_local!(static ALL: RefCell<Option<(App, Vec<Widget>)>> = const { RefCell::new(None) });

pub fn post_close(h: HWND) { unsafe { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); } }

fn window(class: PCWSTR, title: PCWSTR, active: bool) -> Result<HWND> {
    let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | if active { WINDOW_EX_STYLE(0) } else { WS_EX_NOACTIVATE };
    unsafe { CreateWindowExW(ex, class, title, WS_POPUP, 0, 0, 1, 1, None, None, Some(GetModuleHandleW(None)?.into()), None) }
}

impl App {
    fn new(main: HWND, card: HWND, menu: HWND, sub: HWND) -> Result<App> {
        let g = Gfx::new()?;
        let p = |s| g.path(s);
        let fluent = g.font(&["Segoe Fluent Icons".into(), "Segoe MDL2 Assets".into()]);
        let sign = |s| g.text(s, &fluent, 13.0, false, None, 50.0, 1.0);
        let icons = Icons {
            prev: p("M0,0 H1.6 V9 H0 Z M9,0 V9 L2.4,4.5 Z")?, next: p("M0,0 V9 L6.6,4.5 Z M7.4,0 H9 V9 H7.4 Z")?,
            play: p("M0,0 V11 L9.5,5.5 Z")?, pause: p("M0,0 H3 V11 H0 Z M6,0 H9 V11 H6 Z")?, arrow: p("M0,0 L3.5,3.5 L0,7")?,
            note: p("M7,2 L17,0.5 V13.5 A3,2.6 0 1 1 15,11 V5 L9,6 V16 A3,2.6 0 1 1 7,13.5 Z")?,
            logo: [p("M4.2,7.2 Q10.5,5.2 16,8.2")?, p("M4.9,10.6 Q10.2,9 14.9,11.5")?, p("M5.5,13.8 Q10,12.5 13.8,14.6")?],
            shuffle: sign("\u{E8B1}"), repeat: sign("\u{E8EE}"), once: sign("\u{E8ED}"),
        };
        let mut a = App { gfx: g, m: Default::default(), theme: Theme::default(), accent: Rgb(0, 0, 0), glass: false, font: String::new(), icons, ring: None, started: Instant::now(), hidden: false, main, wheel: 0, card: Card::new(card).into(), menu: Menu::new(menu, sub).into(), menu_on: false, back: Back::default() };
        a.look();
        Ok(a)
    }

    /// Le o estilo escolhido e as cores da barra; true quando algo mudou.
    fn look(&mut self) -> bool {
        let (t, glass) = (theme::load(), settings::glass());
        let accent = if settings::cover_color() { self.m.color.map(|c| cover::readable(c, t.bg)) } else { None }.unwrap_or(t.accent);
        if t == self.theme && glass == self.glass && accent == self.accent { return false }
        self.font = self.gfx.font(&t.fonts);
        (self.theme, self.glass, self.accent) = (t, glass, accent);
        self.ring = if glass { self.gfx.bitmap(&cover::ring(160)) } else { None };
        true
    }

    /// Abre o fundo 3D quando ligado, e de novo se a area de trabalho reiniciar. Ele fecha sozinho ao ser desligado.
    fn keep_backdrop(&mut self, now: bool) {
        let b = &mut self.back;
        if !now && b.looked.is_some_and(|l| l.elapsed() < Duration::from_secs(9)) { return }
        b.looked = Some(Instant::now());
        if Motion::load() == Motion::Off { return }
        if let Some(c) = &mut b.child {
            if matches!(c.try_wait(), Ok(None)) { return }
            // fechou logo depois de abrir: tenta em 10 s, 20 s, 40 s... ate 5 min
            b.quick = if b.opened.is_some_and(|o| o.elapsed() < Duration::from_secs(30)) { b.quick + 1 } else { 0 };
            b.next = (b.quick > 0).then(|| Instant::now() + Duration::from_secs((5u64 << b.quick.min(6)).min(300)));
            if b.quick == 3 { crate::log("backdrop closes right after opening") }
            b.child = None;
        }
        if now { (b.quick, b.next) = (0, None) }
        if b.next.is_some_and(|n| n > Instant::now()) || backdrop::desktop().is_none() { return }
        b.opened = Some(Instant::now());
        b.child = std::env::current_exe().and_then(|e| Command::new(e).args(["--fundo", &std::process::id().to_string()]).spawn()).inspect_err(|_| crate::log("backdrop: start")).ok();
    }

    pub fn menu_open(&self) -> bool { self.menu_on }
    pub fn card_of(&self, w: usize) -> bool { self.card.borrow().owner == Some(w) }
    pub fn card_hover(&self) -> bool { self.card.borrow().hover }
    pub fn close_card(&self, w: usize) { let mut c = self.card.borrow_mut(); if c.owner == Some(w) { c.close() } }
    pub fn open_card(&mut self, w: usize) { self.card.borrow_mut().owner.replace(w); }

    pub fn open_player(&self) {
        if self.m.spotify() { link(w!("spotify:")) } else if let Some(p) = self.m.process() { bars::focus(&p) }
    }

    fn change_volume(&self, step: f32) {
        let (Some(app), main) = (self.m.process(), self.main.0 as isize) else { return };
        std::thread::spawn(move || {
            let v = volume::change(&app, step).map_or(-1, |v| (v * 1000.0) as isize);
            unsafe { let _ = PostMessageW(Some(HWND(main as _)), WM_VOLUME, WPARAM(0), LPARAM(v)); }
        });
    }
}

fn link(to: PCWSTR) { unsafe { ShellExecuteW(None, w!("open"), to, None, None, SW_SHOWNORMAL); } }

fn screen(h: HWND) -> RECT {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi); }
    mi.rcMonitor
}

/// Desenha o que precisa e marca o proximo quadro; parado e escondido, nada fica marcado.
fn frame(a: &mut App, all: &mut [Widget]) {
    let mut next = all.iter_mut().map(|w| w.frame(a)).min().unwrap_or(u32::MAX);
    let mut c = a.card.borrow_mut();
    if let Some(w) = c.owner {
        // o cartao abre no quadro seguinte ao pedido, ja com o lugar da pilula
        c.place(w, all[w].pill_rect());
        c.draw(a);
        next = next.min(if c.moving() { 15 } else { 500 });
    }
    drop(c);
    unsafe { if next == u32::MAX { let _ = KillTimer(Some(a.main), FRAME); } else { SetTimer(Some(a.main), FRAME, next.max(10), None); } }
}

fn make_bars(a: &mut App, all: &mut Vec<Widget>) {
    while all.len() < (1 + bars::others().len()).min(4) {
        let Ok(h) = window(w!("ViewBarSpotify"), w!("View Bar Spotify"), false) else { return };
        let mut w = Widget::new(all.len(), h);
        w.on_media(a); // uma barra criada depois ja encontra a musica tocando
        all.push(w);
    }
}

fn act(a: &mut App, all: &mut [Widget], owner: usize, what: Act) {
    match what {
        Act::Bar => settings::set_glass(false),
        Act::Glass => settings::set_glass(true),
        Act::Color => settings::set_cover_color(!settings::cover_color()),
        Act::Preview => settings::set_preview(!settings::preview()),
        Act::Compact => settings::set_compact(!settings::compact()),
        Act::Others => { settings::set_others(!settings::others()); media::send(media::Do::Again) }
        Act::Keys => { settings::set_hotkeys(!settings::hotkeys()); hotkeys::start(a.main) }
        Act::Hide(v) => settings::set("sumir", Some(&v.to_string())),
        Act::On(w) => settings::set_place(w),
        Act::Motion(m) => { m.save(); a.keep_backdrop(true) }
        Act::Scenery(s) => customize::set_scenery(s),
        Act::Title(t) => t.save(),
        Act::Clip(on) => settings::set("clipe", if on { None } else { Some("nao") }),
        Act::Custom => customize::open(),
        Act::Reset => all[owner].set_offset(None),
        Act::Quit => unsafe { PostQuitMessage(0) },
        Act::Credits => link(w!("https://github.com/jefimdev")),
    }
    relook(a, all);
    for w in all { w.fit_width(a); w.place(a) }
}

fn relook(a: &mut App, all: &mut [Widget]) { if a.look() { for w in all { w.restyle(a) } } }

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_PICK { customize::pick_image(); return LRESULT(0) }
    // uma chamada nossa ao Windows pode voltar aqui no meio: essas ficam com o tratamento normal
    let done = ALL.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.as_mut().and_then(|(a, all)| handle(a, all, h, msg, wp, lp))));
    done.unwrap_or_else(|| unsafe { DefWindowProcW(h, msg, wp, lp) })
}

fn handle(a: &mut App, all: &mut Vec<Widget>, h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let ok = Some(LRESULT(0));
    let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
    let track = || unsafe { let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }); };
    if h == a.main {
        match msg {
            WM_MEDIA => { a.m = media::snap(); relook(a, all); for w in all.iter_mut() { w.on_media(a) } }
            WM_VOLUME => { let v = (lp.0 >= 0).then_some(lp.0 as f32 / 1000.0); for w in all.iter_mut() { w.show_volume(a, v) } }
            WM_KEEP => a.keep_backdrop(true),
            WM_TIMER if wp.0 == SLOW => {
                a.keep_backdrop(false);
                make_bars(a, all);
                if !all.iter().any(|w| w.shown) { return ok }
                relook(a, all);
            }
            WM_TIMER => {}
            WM_HOTKEY => match wp.0 {
                1 => { a.hidden = !a.hidden; for w in all.iter_mut() { w.place(a) } }
                n => a.change_volume(if n == 2 { 0.05 } else { -0.05 }),
            },
            _ => return None,
        }
        frame(a, all);
        return ok;
    }
    if let Some(i) = all.iter().position(|w| w.hwnd == h) {
        let w = &mut all[i];
        match msg {
            WM_MOUSEMOVE => { track(); w.mouse_move(a, x, y) }
            WM_MOUSELEAVE if wp.0 == 0 && media::testing() => {} // nos testes o mouse de verdade nao esta aqui
            WM_MOUSELEAVE => w.mouse_leave(a),
            WM_LBUTTONDOWN => { w.mouse_down(a, x, y); unsafe { SetCapture(h); } }
            WM_LBUTTONUP => { w.mouse_up(a, x, y); unsafe { let _ = ReleaseCapture(); } track() }
            WM_CAPTURECHANGED => w.mouse_up(a, i32::MIN / 4, 0),
            WM_MOUSEWHEEL => {
                // 5% por clique; touchpad e roda fina mandam pedacos, que somam ate dar 1%
                a.wheel += (wp.0 >> 16) as i16 as i32;
                let n = a.wheel / 24;
                a.wheel -= n * 24;
                if n != 0 { a.change_volume(n as f32 * 0.01) }
            }
            WM_RBUTTONUP => {
                a.close_card(i);
                let pill = w.pill_rect();
                a.menu_on = true;
                a.menu.borrow_mut().open(a, i, pill, screen(h));
            }
            WM_SETCURSOR => return Some(LRESULT(1)),
            _ => return None,
        }
        frame(a, all);
        return ok;
    }
    let card = a.card.borrow().hwnd == h;
    if card {
        let mut c = a.card.borrow_mut();
        let owner = c.owner;
        match msg {
            WM_MOUSEMOVE => { track(); c.hot = c.hit(x, y); if std::mem::replace(&mut c.hover, true) { drop(c); frame(a, all); return ok } }
            WM_MOUSELEAVE if wp.0 == 0 && media::testing() => {}
            WM_MOUSELEAVE => { c.hover = false; c.hot = Hit::None }
            WM_LBUTTONDOWN => { c.mouse_down(x, y); return ok }
            WM_LBUTTONUP => { c.mouse_up(x, y); return ok }
            _ => return None,
        }
        let on = c.hover;
        drop(c);
        if let Some(i) = owner { all[i].set_over(a, on) }
        frame(a, all);
        return ok;
    }
    let (root, sub, owner) = { let m = a.menu.borrow(); (m.root.hwnd == h, m.sub.hwnd == h, m.owner) };
    if !root && !sub { return None }
    let mut close = false;
    let picked = {
        let mut m = a.menu.borrow_mut();
        match msg {
            WM_MOUSEMOVE => { m.mouse_move(a, sub, y, screen(h)); None }
            WM_LBUTTONDOWN => { m.mouse_down(); None }
            WM_LBUTTONUP => m.click(sub, y),
            WM_KEYDOWN => m.key(a, wp.0 as u32, screen(h)),
            WM_CLOSE => { close = true; None }
            WM_ACTIVATE if root && wp.0 as u16 == 0 => { close = true; None }
            _ => return None,
        }
    };
    if picked.is_some() || close { a.menu.borrow_mut().close(); a.menu_on = false }
    if let (Some(p), Some(o)) = (picked, owner) { act(a, all, o, p); frame(a, all) }
    ok
}

pub fn run() -> Result<()> {
    unsafe {
        let class = w!("ViewBarSpotify");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(None)?.into(), lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        let close = CreateEventW(None, false, false, w!("ViewBarSpotify.rust.close"))?; // antes de tudo, para nenhum "off" se perder
        let main = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("View Bar Spotify main"), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)?;
        MAIN.store(main.0 as isize, Relaxed);
        let ask = CreateEventW(None, false, false, &HSTRING::from(ask_name(std::process::id())))?; // o botao direito no painel do fundo 3D pede a janela Personalizar
        let mut a = App::new(main, window(class, w!("View Bar Spotify card"), false)?, window(class, w!("View Bar Spotify menu"), true)?, window(class, w!("View Bar Spotify submenu"), false)?)?;
        let mut all = vec![];
        make_bars(&mut a, &mut all);
        a.keep_backdrop(true);
        if Motion::load() == Motion::Off { std::thread::spawn(crate::mirror::rescue); }
        ALL.set(Some((a, all)));
        hotkeys::start(main);
        let to = main.0 as isize;
        media::start(192, move |_| { let _ = PostMessageW(Some(HWND(to as _)), WM_MEDIA, WPARAM(0), LPARAM(0)); });
        SetTimer(Some(main), SLOW, 2000, None);
        let mut msg = MSG::default();
        loop {
            match MsgWaitForMultipleObjects(Some(&[close, ask]), false, INFINITE, QS_ALLINPUT).0 { 0 => break, 1 => customize::open(), _ => {} }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT { finish() }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        finish()
    }
}

/// Solta as janelas e o desenho enquanto o Windows ainda esta inteiro, e sai sem esperar a tarefa da musica.
fn finish() -> ! {
    let all = ALL.with(|c| c.borrow_mut().take());
    drop(all);
    std::process::exit(0)
}

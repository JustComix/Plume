//! Plume Files: a small, fast file explorer in a window and process of its own. Nothing of it runs until it is opened.
use crate::anim::approach;
use crate::canvas::*;
use crate::fmodel::*;
use crate::fshell::{self, DropHost, IconCache, IconKey, Icons, Job, Msg, Port, Take, Undo, Watch, WORKING};
use crate::menus::{self, bold, font, item, sep, Cmd, Menu};
use crate::settings::{hold, Cfg, K};
use crate::win::*;
use crate::wins;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Everything a menu or a button can ask for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    Open, OpenTab, OpenSide, OpenWith, Cut, Copy, Paste, Duplicate, CopyPath, Rename, Recycle, Erase, NewFolder, NewFile, Undo, All, Invert, Reload,
    Properties, Windows, Terminal, Explorer, PinIt, PinHere, Unpin(usize), PinUp(usize), PinDown(usize), Side(usize, bool), SideProps(usize), Hidden, Grid, Split, Swap, Sidebar, Extract, ExtractTo,
    Settings, NewTab, CloseTab(usize), OtherTabs(usize), CloneTab(usize), Reopen, NewWindow, SortBy(u8),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Tab(usize), TabX(usize), NewTab, Min, Max, Shut, Back, Fwd, Up, Reload, Crumb(usize), Address, Search, SearchX, Split, View, More, Side(usize), SideEdge,
    Head(usize, By), Edge(usize, usize), Row(usize, usize), Blank(usize), Scroll(usize), Undo, NoteX, Fallback(usize), Stop, Take(usize, bool),
}
/// Something Windows runs with a loop of its own. It starts only after the current event is done with.
enum Modal { Drag(Vec<String>) }
#[derive(Clone, PartialEq, Debug)]
enum Field { Address, Search, Rename(usize, String) }

struct Pane {
    v: View,
    live: Arc<AtomicBool>,
    watch: Option<Watch>,
    space: Option<(u64, u64)>,
    /// When to read the folder again after it changed.
    due: Option<Instant>,
    asked: Instant,
    took: Duration,
    busy: bool,
    scanned: usize,
    loaded: bool,
    // Where it was drawn last.
    area: R,
    head: f32,
}
impl Pane {
    fn new(v: View) -> Pane { Pane { v, live: Arc::new(AtomicBool::new(true)), watch: None, space: None, due: None, asked: Instant::now(), took: Duration::ZERO, busy: false, scanned: 0, loaded: false, area: R::default(), head: 0. } }
    fn stop(&mut self) { self.live.store(false, SeqCst); self.live = Arc::new(AtomicBool::new(true)); self.busy = false }
}
impl Drop for Pane { fn drop(&mut self) { self.live.store(false, SeqCst) } }
struct Tab { panes: Vec<Pane>, at: usize }
impl Tab { fn name(&self) -> String { self.panes.iter().map(|p| leaf(&p.v.path)).collect::<Vec<_>>().join("  |  ") } }

#[derive(Clone, Copy)]
struct Pal { bg: u32, side: u32, text: u32, dim: u32, accent: u32, line: u32, hover: u32, field: u32, on_accent: u32, dark: bool }
fn lum(c: u32) -> f32 { ((c >> 16 & 255) as f32 * 0.3 + (c >> 8 & 255) as f32 * 0.59 + (c & 255) as f32 * 0.11) / 255. }
fn pal(c: &Cfg) -> Pal {
    let solid = |k: K| c.color(k) | 0xff000000;
    let (bg, side, text, accent) = if c.get(K::FilesLook) == 0 {
        let b = solid(K::MenuBg);
        (b, mix(b, if lum(b) < 0.5 { 0xff000000 } else { 0xff808890 }, 0.2), solid(K::MenuText), solid(K::MenuAccent))
    } else { (solid(K::FilesBg), solid(K::FilesSideBg), solid(K::FilesText), solid(K::FilesAccent)) };
    Pal { bg, side, text, dim: mix(bg, text, 0.62), accent, line: with_alpha(text, 0.1), hover: with_alpha(text, 0.075), field: mix(bg, text, 0.09), on_accent: if lum(accent) > 0.5 { 0xff101218 } else { 0xffffffff }, dark: lum(bg) < 0.5 }
}

struct Files {
    h: H, cv: Canvas, cfg: Cfg, pal: Pal, s: f32,
    tabs: Vec<Tab>, tab: usize, closed: Vec<Vec<String>>, gen: u64,
    port: Port, rx: Receiver<Msg>, icons: Icons, cache: IconCache, types: HashMap<String, String>, asked: Vec<(IconKey, i32)>,
    zones: Vec<(R, Act)>, crumbs: Vec<String>, side: Vec<(String, String, bool)>, drives: Vec<Entry>, homes: Vec<String>,
    st: Saved, primary: bool, pins: Vec<String>,
    mouse: (f32, f32), press: Option<(Act, (f32, f32), bool)>, last: Option<(Act, Instant, (f32, f32))>, band: Option<(usize, (f32, f32), Vec<bool>)>,
    edit: Option<(Field, Edit)>, edit_at: (R, f32), menu: Option<Menu>, modal: Option<Modal>,
    drop: Option<(Act, String)>, spring: Option<(Act, Instant)>, typed: (String, Option<Instant>), high: u16,
    running: Vec<(Arc<AtomicBool>, String)>, undo: Vec<Undo>, note: Option<(String, Instant, bool)>, dirty: bool, leaving: bool, active: bool, max: bool, timer: bool, hint: &'static str, drawn: u32, slowest: f32,
}

thread_local! {
    static APP: RefCell<Option<Files>> = const { RefCell::new(None) };
    /// Paths handed over by other copies of the program.
    static INBOX: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
    /// When that last happened.
    static ASKED: Cell<u32> = const { Cell::new(0) };
    /// Windows is running its own loop: moving, resizing or dragging.
    static NESTED: Cell<bool> = const { Cell::new(false) };
    /// Height of the tab strip, the maximize button, and the parts of the strip that are not for moving the window.
    static FRAME: RefCell<(f32, R, Vec<R>)> = const { RefCell::new((0., R { x: 0., y: 0., w: 0., h: 0. }, vec![])) };
    static POINTER: Cell<*const u16> = const { Cell::new(IDC_ARROW) };
}
fn with<T>(f: impl FnOnce(&mut Files) -> T) -> Option<T> { APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f))) }
/// Handles what is waiting while Windows runs a loop of its own.
fn catch_up() {
    if !NESTED.get() { return }
    while let Some(e) = next() { if with(|a| a.event(e)).is_none() { break } }
    with(|a| if a.dirty { a.draw(); a.blit() });
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ev = Ev { h: h as H, msg: m, wp: w, lp: l };
    match m {
        WM_NCCALCSIZE if w != 0 => {
            // The tabs sit where the title bar would be. The other three edges stay as Windows makes them.
            let r = &mut (*(l as *mut NCCALCSIZE_PARAMS)).rgrc[0];
            let top = r.top;
            DefWindowProcW(h, m, w, l);
            let edge = if IsZoomed(h) != 0 { let d = GetDpiForWindow(h); GetSystemMetricsForDpi(SM_CYSIZEFRAME, d) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d) } else { 0 };
            (*(l as *mut NCCALCSIZE_PARAMS)).rgrc[0].top = top + edge;
            return 0;
        }
        WM_NCHITTEST => {
            let r = DefWindowProcW(h, m, w, l);
            if r != HTCLIENT as isize { return r }
            let mut p = POINT { x: (l & 0xffff) as i16 as i32, y: ((l >> 16) & 0xffff) as i16 as i32 };
            ScreenToClient(h, &mut p);
            let (x, y) = (p.x as f32, p.y as f32);
            return FRAME.with(|f| {
                let f = f.borrow();
                if IsZoomed(h) == 0 && y < f.0 * 0.14 { HTTOP as isize }
                // Saying so is what brings up the Windows 11 layout choices.
                else if f.1.has(x, y) { HTMAXBUTTON as isize }
                else if y < f.0 && !f.2.iter().any(|r| r.has(x, y)) { HTCAPTION as isize }
                else { HTCLIENT as isize }
            });
        }
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE => {
            let at = if m == WM_NCMOUSEMOVE && w == HTMAXBUTTON as usize { FRAME.with(|f| { let r = f.borrow().1; ((r.y + r.h / 2.) as isize) << 16 | (r.x + r.w / 2.) as isize }) } else { 0xffff_ffff };
            push(Ev { msg: WM_MOUSEMOVE, lp: at, wp: 0, ..ev });
        }
        WM_NCLBUTTONDOWN if w == HTMAXBUTTON as usize => return 0,
        WM_NCLBUTTONUP if w == HTMAXBUTTON as usize => { ShowWindow(h, if IsZoomed(h) != 0 { SW_RESTORE } else { SW_MAXIMIZE }); return 0 }
        WM_ENTERSIZEMOVE => NESTED.set(true),
        WM_EXITSIZEMOVE => NESTED.set(false),
        WM_DPICHANGED => {
            let r = &*(l as *const RECT);
            SetWindowPos(h, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        WM_SYSKEYDOWN if matches!(w as u16, VK_LEFT | VK_RIGHT | VK_UP | VK_RETURN | 0x44) => { push(Ev { msg: WM_KEYDOWN, ..ev }); return 0 }
        WM_SYSCHAR if matches!(w, 13 | 0x44 | 0x64) => return 0,
        WM_XBUTTONDOWN => { push(ev); return 1 }
        WM_SETCURSOR if l & 0xffff == HTCLIENT as isize => { SetCursor(LoadCursorW(std::ptr::null_mut(), POINTER.get())); return 1 }
        // Windows hands over a request to open something before a close that already waits in line. The later wish counts.
        WM_CLOSE if InSendMessage() == 0 && windows_sys::Win32::System::SystemInformation::GetTickCount().wrapping_sub(ASKED.get()) < 3000 && (ASKED.get().wrapping_sub(GetMessageTime() as u32) as i32) >= 0 => return 0,
        WM_COPYDATA => {
            let c = &*(l as *const windows_sys::Win32::System::DataExchange::COPYDATASTRUCT);
            if c.dwData != 0x504C || c.cbData > 131_072 { return 0 }
            let s = if c.lpData.is_null() || c.cbData < 2 { String::new() } else { let mut v = vec![0u16; c.cbData as usize / 2]; std::ptr::copy_nonoverlapping(c.lpData as *const u8, v.as_mut_ptr() as *mut u8, v.len() * 2); unwide(&v) };
            INBOX.with(|b| b.borrow_mut().push(s));
            ASKED.set(windows_sys::Win32::System::SystemInformation::GetTickCount());
            push(Ev { wp: 0, lp: 0, ..ev });
            return 1;
        }
        WM_DEVICECHANGE => { push(ev); return 1 }
        _ => {}
    }
    let r = wndproc(h, m, w, l);
    if NESTED.get() && matches!(m, WM_SIZE | WM_PAINT | WM_TIMER | M_FILES) { catch_up() }
    r
}

/// Opens a folder in the window that is already there, or starts one. Used by the bar.
pub fn open(path: &str) {
    if window() == 0 { return start(&[], path) }
    // On a thread of its own, because a window that hangs would hold up the bar.
    let p = path.to_string();
    std::thread::spawn(move || if !hand_over(&p) { start(&[], &p) });
}
/// Opens the folder something is in and selects it there. The sign in front cannot be part of a real path.
pub fn show(path: &str) { open(&format!("|{path}")) }
fn asked(p: &str) -> String { if p.starts_with('|') { p.into() } else { clean(p) } }
/// Opens one more window.
pub fn another() { start(&["--new"], "") }
fn start(how: &[&str], path: &str) {
    if let Ok(e) = std::env::current_exe() { let mut c = std::process::Command::new(e); c.arg("--files").args(how); if !path.is_empty() { c.arg(path); } let _ = c.spawn(); }
}
pub fn window() -> H { unsafe { FindWindowW(wide(FILES).as_ptr(), std::ptr::null()) as H } }
/// All explorer windows, also hidden ones that still finish a copy.
pub fn windows() -> Vec<H> {
    let (mut v, mut h) = (vec![], std::ptr::null_mut());
    loop { h = unsafe { FindWindowExW(std::ptr::null_mut(), h, wide(FILES).as_ptr(), std::ptr::null()) }; if h.is_null() || v.len() > 60 { return v } v.push(h as H) }
}
/// Tells them that the settings changed.
pub fn reload() { for h in windows() { unsafe { PostMessageW(h as _, M_RELOAD, 0, 0); } } }
fn hand_over(path: &str) -> bool {
    let h = window();
    if h == 0 { return false }
    unsafe {
        let w = wide(path);
        let c = windows_sys::Win32::System::DataExchange::COPYDATASTRUCT { dwData: 0x504C, cbData: if path.is_empty() { 0 } else { w.len() as u32 * 2 }, lpData: w.as_ptr() as _ };
        let mut r = 0usize;
        AllowSetForegroundWindow(wins::pid(h));
        // A window that does not answer is stuck. A new one is more use than waiting for it.
        SendMessageTimeoutW(h as _, WM_COPYDATA, 0, &c as *const _ as _, SMTO_ABORTIFHUNG, 2000, &mut r) != 0 && r == 1 && { wins::activate(h); true }
    }
}

pub fn run_files() {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let fresh = args.first().is_some_and(|a| a == "--new");
    let path = args.iter().find(|a| *a != "--new").map(|p| asked(p)).unwrap_or_default();
    if !fresh && hand_over(&path) { return }
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        // Its own place among running programs, apart from the bar.
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(wide("JustComix.Plume.Files").as_ptr());
    }
    text_room(3000, 12_000_000);
    register("PlumePopup", Some(wndproc));
    register(FILES, Some(proc));
    let cfg = Cfg::load();
    crate::fonts::choose(cfg.get(K::Font), cfg.get(K::MenuFont));
    let st = Saved::load();
    let (_, work, s) = work_area(0);
    let (mut w, mut h) = (((1080. * s) as i32).min(work.right - work.left - 40), ((700. * s) as i32).min(work.bottom - work.top - 40));
    let (mut x, mut y) = ((work.left + work.right - w) / 2, (work.top + work.bottom - h) / 2);
    let mut zoomed = false;
    if let Some([px, py, pw, ph, z]) = st.place {
        // Only when that spot is still on a screen.
        let shown = monitors().iter().any(|m| { let r = unsafe { mon_info(*m).1 }; px + pw / 2 > r.left && px + pw / 2 < r.right && py >= r.top - 8 && py < r.bottom - 60 });
        if shown && pw > 200 && ph > 150 { (x, y, w, h, zoomed) = (px, py, pw, ph, z != 0) }
        if fresh { x += (28. * s) as i32; y += (28. * s) as i32 }
    }
    set_min_size((560. * s) as i32, (340. * s) as i32);
    let hw = create(FILES, "Plume Files", 0, WS_OVERLAPPEDWINDOW, [x, y, w, h]);
    if hw == 0 { return }
    unsafe {
        // Same icon as the button on the bar, so the two are easy to connect.
        for (t, n) in [(ICON_SMALL, 16), (ICON_BIG, 48)] { let i = folder_icon((n as f32 * s) as i32); if !i.is_null() { SendMessageW(hw as _, WM_SETICON, t as usize, i as isize); } }
        let m = windows_sys::Win32::UI::Controls::MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
        DwmExtendFrameIntoClientArea(hw as _, &m);
        SetWindowPos(hw as _, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let port = Port { tx, h: hw };
    std::thread::spawn(|| crate::zipdir::sweep(Duration::from_secs(2 * 86_400)));
    let homes = fshell::home_folders();
    let pins = st.pins.clone().unwrap_or_else(|| homes.clone());
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hw as _, &mut r); }
    let mut f = Files {
        h: hw, cv: Canvas::new(r.right.max(1), r.bottom.max(1)), pal: pal(&cfg), s: unsafe { GetDpiForWindow(hw as _) } as f32 / 96., tabs: vec![], tab: 0, closed: vec![], gen: 0,
        icons: Icons::new(port.clone()), port: port.clone(), rx, cache: IconCache::default(), types: HashMap::new(), asked: vec![], zones: vec![], crumbs: vec![], side: vec![], drives: vec![], homes,
        primary: !fresh, pins, mouse: (-1., -1.), press: None, last: None, band: None, edit: None, edit_at: (R::default(), 0.), menu: None, modal: None, drop: None, spring: None, typed: (String::new(), None), high: 0,
        running: vec![], undo: vec![], note: None, dirty: true, leaving: false, active: true, max: zoomed, timer: false, hint: "", drawn: 0, slowest: 0., cfg, st,
    };
    fshell::dark_menus(f.pal.dark);
    f.frame_color();
    fshell::drives(port);
    if f.primary && f.cfg.on(K::FilesTabs) {
        for t in f.st.tabs.clone() { let t = f.make_tab(&t); f.tabs.push(t) }
        f.tab = f.st.active.min(f.tabs.len().saturating_sub(1));
    }
    if !path.is_empty() || f.tabs.is_empty() { f.bring(&path) } else { f.show_tab() }
    f.draw();
    let hw = f.h;
    APP.with(|a| *a.borrow_mut() = Some(f));
    fshell::accept_drops(hw, Box::new(Host));
    unsafe {
        let quiet = cfg!(feature = "test-input") && std::env::var_os("PLUME_NOFOCUS").is_some();
        ShowWindow(hw as _, if quiet { SW_SHOWNOACTIVATE } else if zoomed { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
        if !quiet { wins::take_focus(hw); }
    }
    with(|a| a.blit());
    run(&mut Shim);
}
fn folder_icon(size: i32) -> HICON {
    unsafe {
        let mut i: windows_sys::Win32::UI::Shell::SHSTOCKICONINFO = std::mem::zeroed();
        i.cbSize = std::mem::size_of_val(&i) as u32;
        use windows_sys::Win32::UI::Shell::*;
        if SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICON | if size > 20 { SHGSI_LARGEICON } else { SHGSI_SMALLICON }, &mut i) == 0 { i.hIcon } else { std::ptr::null_mut() }
    }
}

struct Shim;
impl Handler for Shim {
    fn event(&mut self, e: Ev) {
        let m = with(|a| { a.event(e); a.modal.take() }).flatten();
        // The window state is free again here, so drops onto this same window can use it.
        if let Some(Modal::Drag(v)) = m {
            NESTED.set(true);
            let r = fshell::drag(e.h, &v);
            NESTED.set(false);
            with(|a| { a.press = None; a.drop = None; a.dirty = true; if let Err(e) = r { a.say(e) } });
        }
    }
    fn busy(&self) -> bool { with(|a| a.moving()).unwrap_or(false) }
    fn frame(&mut self, dt: f32) { with(|a| a.frame(dt)); }
    fn fps(&self) -> f32 { with(|a| [60., 120., 144., 240.][a.cfg.get(K::Fps).clamp(0, 3) as usize]).unwrap_or(60.) }
}
struct Host;
impl DropHost for Host {
    fn over(&self, at: Option<(i32, i32)>, files: &[String], keys: u32) -> Option<(String, u32)> { let r = with(|a| a.drag_over(at, files, keys)).flatten(); let n = NESTED.replace(true); catch_up(); NESTED.set(n); r }
    fn dropped(&self, files: Vec<String>, to: String, effect: u32) -> Option<Arc<AtomicBool>> { with(|a| a.job(if effect == fshell::MOVE { Job::Move(files, to) } else { Job::Copy(files, to) })) }
    fn wait(&self, done: &AtomicBool) { let n = NESTED.replace(true); fshell::pump(|| done.load(SeqCst)); NESTED.set(n) }
    fn say(&self, s: String) { with(|a| a.say(s)); }
}

fn key(vk: u16) -> bool { unsafe { GetKeyState(vk as i32) < 0 } }
fn volume(p: &str) -> String { if p.starts_with("\\\\") { p.trim_start_matches('\\').split('\\').take(2).collect::<Vec<_>>().join("\\").to_lowercase() } else { p.get(..2).unwrap_or("").to_lowercase() } }

impl Files {
    // ---- tabs and folders ----
    fn pane(&mut self) -> &mut Pane { let t = &mut self.tabs[self.tab]; let i = t.at.min(t.panes.len() - 1); &mut t.panes[i] }
    fn here(&self) -> &Pane { let t = &self.tabs[self.tab]; &t.panes[t.at.min(t.panes.len() - 1)] }
    fn sort(&self) -> Sort {
        let (b, d) = self.st.sort.unwrap_or((0, false));
        Sort { by: [By::Name, By::Time, By::Type, By::Size][b], desc: d, dirs: self.cfg.on(K::FilesDirs) }
    }
    fn view(&self, path: &str) -> Pane { Pane::new(View::new(path, self.sort(), self.cfg.get(K::FilesView) == 1, self.cfg.on(K::FilesHidden))) }
    fn make_tab(&self, paths: &[String]) -> Tab { let mut panes: Vec<Pane> = paths.iter().take(2).map(|p| self.view(p)).collect(); if panes.is_empty() { panes.push(self.view("")) } Tab { panes, at: 0 } }
    /// Shows a folder that came from outside. One that is already open in a tab is not opened twice.
    fn bring(&mut self, path: &str) {
        if let Some(f) = path.strip_prefix('|') {
            self.bring(&parent(f));
            let v = &mut self.pane().v;
            v.filter.clear();
            v.want = vec![leaf(f)];
            return;
        }
        match self.tabs.iter().position(|t| t.panes.len() == 1 && !t.panes[0].v.deep && same(&t.panes[0].v.path, path)) {
            Some(i) => { self.stop_edit(true); self.tab = i; self.show_tab() }
            None if !self.tabs.is_empty() && self.here().v.path.is_empty() && self.here().loaded => self.go(path),
            None => self.add_tab(path),
        }
    }
    fn add_tab(&mut self, path: &str) {
        let t = self.make_tab(&[path.to_string()]);
        let at = if self.tabs.is_empty() { 0 } else { self.tab + 1 };
        self.tabs.insert(at, t);
        self.tab = at;
        self.show_tab();
    }
    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() { return }
        self.stop_edit(false);
        let t = self.tabs.remove(i);
        self.closed.push(t.panes.iter().map(|p| p.v.path.clone()).collect());
        if self.closed.len() > 20 { self.closed.remove(0); }
        if self.tabs.is_empty() { self.shut(); if !self.leaving { return } let t = self.make_tab(&[]); self.tabs.push(t) }
        if self.tab > i || self.tab >= self.tabs.len() { self.tab = self.tab.saturating_sub(1) }
        self.show_tab();
    }
    fn pick_tab(&mut self, i: usize) { if i < self.tabs.len() && i != self.tab { self.stop_edit(true); self.tab = i; self.show_tab() } }
    /// Only the folders on screen are watched. Coming back to a tab shows what it had at once and checks it again.
    fn show_tab(&mut self) {
        let now = self.tab;
        for (i, t) in self.tabs.iter_mut().enumerate() { if i != now { for p in &mut t.panes { p.watch = None; p.due = None } } }
        for i in 0..self.tabs[now].panes.len() { self.load(i, true) }
        self.title();
        (self.band, self.press, self.dirty) = (None, None, true);
    }
    fn title(&self) { let t = format!("{} - Plume Files", self.tabs[self.tab].name()); if wins::title(self.h) != t { unsafe { SetWindowTextW(self.h as _, wide(&t).as_ptr()); } } }
    /// Reads a folder in the background. What is on screen stays until the answer comes.
    fn load(&mut self, i: usize, watch: bool) {
        self.gen += 1;
        let (gen, port) = (self.gen, self.port.clone());
        if self.tabs[self.tab].panes[i].v.path.is_empty() { fshell::drives(port.clone()); }
        let home = self.home_items();
        let p = &mut self.tabs[self.tab].panes[i];
        if p.v.deep { return }
        p.stop();
        p.v.gen = gen;
        p.due = None;
        p.v.stale = false;
        (p.asked, p.busy, p.loaded) = (Instant::now(), true, true);
        if p.v.path.is_empty() {
            p.watch = None;
            p.busy = false;
            p.v.state = State::Ready;
            p.v.fill(home);
        } else {
            fshell::list(port.clone(), gen, p.v.path.clone(), p.v.sort, p.live.clone());
            if watch { p.watch = Some(Watch::new(port, p.v.path.clone())) }
        }
        self.dirty = true;
    }
    fn home_items(&self) -> Vec<Entry> {
        let f = self.homes.iter().map(|p| Entry { name: leaf(p), attr: windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY, full: Some(p.clone()), ..Default::default() });
        f.chain(self.drives.iter().cloned()).collect()
    }
    fn go(&mut self, path: &str) { let i = self.tabs[self.tab].at; self.go_in(i, path) }
    fn go_in(&mut self, i: usize, path: &str) {
        self.stop_edit(false);
        let p = &mut self.tabs[self.tab].panes[i];
        if same(&p.v.path, path) && !p.v.deep { return self.load(i, true) }
        p.stop();
        p.space = None;
        p.v.go(path, true);
        self.load(i, true);
        self.title();
    }
    fn step(&mut self, back: bool) {
        self.stop_edit(false);
        let i = self.tabs[self.tab].at;
        let p = self.pane();
        if p.v.deep { p.stop(); p.v.filter.clear(); p.v.deep = false; p.v.items.clear(); p.v.sel.clear(); p.v.order.clear(); return self.load(i, true) }
        if p.v.step(back) { p.stop(); p.space = None; self.load(i, true); self.title() }
    }
    fn up(&mut self) { let v = &self.here().v; if v.path.is_empty() { return } let p = parent(&v.path); self.go(&p) }
    /// Goes to a typed address: a folder, or a file to open.
    fn visit(&mut self, typed: &str) {
        let p = clean(typed);
        let base = self.here().v.path.clone();
        let p = if p.is_empty() || p.contains(':') || p.starts_with("\\\\") { p } else if p == ".." { parent(&base) } else { join(&base, &p) };
        // Settings pages, web addresses and the like belong to Windows.
        if p.contains(':') && p.as_bytes().get(1) != Some(&b':') { return fshell::open(self.port.clone(), vec![typed.trim().into()], "") }
        self.go(&p);
    }
    fn deep(&mut self) {
        self.gen += 1;
        let (gen, port, hidden) = (self.gen, self.port.clone(), self.cfg.on(K::FilesHidden));
        let p = self.pane();
        if p.v.filter.trim().is_empty() || p.v.path.is_empty() { return }
        p.stop();
        p.watch = None;
        p.v.gen = gen;
        p.v.deep = true;
        p.v.items.clear(); p.v.sel.clear(); p.v.order.clear();
        (p.v.focus, p.v.anchor, p.v.scroll, p.v.scroll_to, p.scanned, p.busy) = (0, 0, 0., 0., 0, true);
        p.v.state = State::Loading;
        fshell::search(port, gen, p.v.path.clone(), p.v.filter.clone(), hidden, p.live.clone());
        self.dirty = true;
    }

    fn message(&mut self, m: Msg) {
        match m {
            Msg::List { gen, items, done, err, zip } => for p in self.tabs.iter_mut().flat_map(|t| &mut t.panes).filter(|p| p.v.gen == gen && !p.v.deep) {
                // A refresh keeps the old list until the new one is complete, so nothing jumps.
                if !done && p.v.state == State::Ready { continue }
                if done { p.busy = false; p.took = p.asked.elapsed() }
                p.v.zip = zip;
                p.v.state = match err { Some(ref e) => State::Failed(e.clone()), None if done => State::Ready, None => State::Loading };
                p.v.fill(if err.is_some() { vec![] } else { items });
                if done { if let Some(s) = p.v.restore.take() { (p.v.scroll, p.v.scroll_to, p.v.reveal) = (s, s, false) } }
                if done && std::mem::take(&mut p.v.stale) { p.due = Some(Instant::now() + p.took * 3 + Duration::from_millis(250)) }
                break;
            },
            Msg::Found { gen, mut items, done, scanned } => for p in self.tabs.iter_mut().flat_map(|t| &mut t.panes).filter(|p| p.v.gen == gen && p.v.deep) {
                p.scanned = scanned;
                if !items.is_empty() { let mut all = std::mem::take(&mut p.v.items); let old = std::mem::take(&mut p.v.sel); let n = items.len(); all.append(&mut items); p.v.items = all; p.v.sel = old; p.v.sel.resize(p.v.sel.len() + n, false); let s = p.v.sort; p.v.resort(s); p.v.reveal = false }
                if done { p.busy = false; p.v.state = State::Ready }
                break;
            },
            Msg::Icon { key, size, image } => { self.asked.retain(|a| a.0 != key || a.1 != size); self.cache.put((key, size), image, 48 << 20) }
            Msg::TypeName { ext, name } => { self.types.insert(ext, name); }
            Msg::Drives(d) => {
                if self.drives.len() == d.len() && self.drives.iter().zip(&d).all(|(a, b)| a.name == b.name && a.size == b.size && a.free == b.free) { return }
                // The quick first answer has no names yet. Keep the ones already known.
                let old = std::mem::replace(&mut self.drives, d);
                for n in &mut self.drives { if n.size == 0 { if let Some(o) = old.iter().find(|o| o.full == n.full) { *n = o.clone() } } }
                let home = self.home_items();
                for p in self.tabs.iter_mut().flat_map(|t| &mut t.panes).filter(|p| p.v.path.is_empty() && p.loaded) { p.v.fill(home.clone()) }
            }
            Msg::Space { path, free, total } => for p in self.tabs.iter_mut().flat_map(|t| &mut t.panes) { if p.v.path == path { p.space = Some((free, total)) } },
            Msg::Changed(path) => for p in &mut self.tabs[self.tab].panes {
                if p.v.path != path { continue }
                if p.busy { p.v.stale = true } else if p.due.is_none() { p.due = Some(Instant::now() + (p.took * 3).clamp(Duration::from_millis(60), Duration::from_secs(8))) }
            },
            Msg::Done(o) => {
                if let Some(d) = o.made.first().map(|m| parent(m)) {
                    let names: Vec<String> = o.made.iter().map(|m| leaf(m)).collect();
                    for p in &mut self.tabs[self.tab].panes { if same(&p.v.path, &d) { p.v.want = names.clone() } }
                }
                self.refresh();
                let undid = o.undid;
                if let Some(u) = o.undo {
                    if o.err.is_none() && !undid && !matches!(u.job, Job::Rename(..)) { self.note = Some((match u.what.strip_prefix("deleting ") {
                        Some(n) if u.left > 0 => format!("Moved {n} to the Recycle Bin. The rest is gone for good."),
                        _ if u.left > 0 => format!("Finished. Undo covers {}. The rest replaced or joined something.", u.what),
                        Some(n) => format!("Moved {n} to the Recycle Bin."), None => format!("Finished {}.", u.what) }, Instant::now(), true)) }
                    self.undo.push(u);
                } else if o.left > 0 && !undid {
                    // Keeps its place in the list, so that undo does not quietly take back the action before it.
                    if o.err.is_none() { self.say("Finished. This cannot be undone.".into()) }
                    self.undo.push(Undo { what: String::new(), job: Job::Recycle(vec![]), left: o.left });
                }
                if self.undo.len() > 30 { self.undo.remove(0); }
                if let Some(e) = o.err { self.say(e) }
                else if undid { self.say(if o.stopped { "Stopped. Undo again for the rest.".into() } else if o.left > 0 { format!("Undone, except for {} that replaced or joined something.", if o.left == 1 { "1 item".into() } else { format!("{} items", o.left) }) } else { "Undone.".into() }) }
            }
            Msg::Go { path, tab } => if tab { self.add_tab(&path) } else { self.go(&path) },
            // The selection may have changed since that menu opened, so only what came with the message counts.
            Msg::Verb { verb, dir, paths, fixed } => match verb.as_str() {
                "paste" if !dir.is_empty() => fshell::paste(self.port.clone(), dir),
                _ if paths.is_empty() => {}
                _ if fixed => self.say("Drives and these folders stay where they are.".into()),
                "delete" => { self.job(Job::Recycle(paths)); }
                "cut" | "copy" => self.copy_out(&paths, verb == "cut"),
                "rename" => if !self.rename(&paths[0]) { self.say("That item is not on screen any more.".into()) },
                _ => {}
            },
            Msg::Made { dir, folder, name } => match name {
                Err(e) => self.say(e),
                Ok(n) => if same(&self.here().v.path, &dir) && !self.here().v.deep && self.edit.is_none() {
                    let i = self.tabs[self.tab].at;
                    self.pane().v.want = vec![n.clone()];
                    self.load(i, false);
                    self.name_it(i, join(&dir, &n), &n, folder);
                },
            },
            Msg::Gone { gen, paths } => for p in self.tabs.iter_mut().flat_map(|t| &mut t.panes).filter(|p| p.v.gen == gen && p.v.deep) {
                let keep: Vec<Entry> = p.v.items.iter().filter(|e| !paths.contains(&p.v.full(e))).cloned().collect();
                p.v.fill(keep);
            },
            Msg::Note(n) => self.say(n),
            Msg::Busy { stop, text } => {
                let at = self.running.iter().position(|r| Arc::ptr_eq(&r.0, &stop));
                match (at, text) { (Some(i), Some(t)) => self.running[i].1 = t, (Some(i), None) => { self.running.remove(i); } (None, Some(t)) => { self.note = None; self.running.push((stop, t)) } _ => {} }
            }
            Msg::Out { zip, made } => if let (true, Some(m)) = (within(&self.here().v.path, &zip), made.first()) {
                if made.len() == 1 && std::path::Path::new(m).is_dir() { self.go(m) } else { self.go(&parent(m)); self.pane().v.want = made.iter().map(|m| leaf(m)).collect() }
            },
            Msg::Copied { paths, turn } => if fshell::clip_turn() == turn { self.copy_out(&paths, false) } else { self.say("Something else was copied in the meantime. Copy again.".into()) },
        }
        self.dirty = true;
    }
    fn say(&mut self, s: String) { self.note = Some((s, Instant::now(), false)); self.dirty = true }
    /// Reads every folder on screen again.
    fn refresh(&mut self) {
        for i in 0..self.tabs[self.tab].panes.len() {
            let p = &mut self.tabs[self.tab].panes[i];
            if p.v.deep && p.v.zip { continue }
            if p.v.deep {
                // Search results are not watched, so drop what is gone.
                fshell::gone(self.port.clone(), p.v.gen, p.v.items.iter().map(|e| p.v.full(e)).collect());
            } else { self.load(i, false) }
        }
    }

    // ---- actions ----
    fn job(&mut self, j: Job) -> Arc<AtomicBool> { fshell::start(self.port.clone(), j) }
    fn opened(&mut self, tab: bool) {
        let v = &self.here().v;
        let (dirs, files): (Vec<&Entry>, Vec<&Entry>) = v.picked().into_iter().partition(|e| v.enters(e));
        let (dirs, files): (Vec<String>, Vec<String>) = (dirs.iter().map(|e| v.full(e)).collect(), files.iter().map(|e| v.full(e)).collect());
        if files.len() > 15 || dirs.len() > 15 { return self.say("That is a lot at once. Select up to 15 items to open.".into()) }
        if !files.is_empty() { if v.zip { fshell::unzip(self.port.clone(), files, Take::Open(tab || !dirs.is_empty())) } else { fshell::open(self.port.clone(), files, "") } }
        if dirs.len() == 1 && !tab { self.go(&dirs[0]) } else { for d in dirs { self.add_tab(&d) } }
    }
    fn copy_out(&mut self, v: &[String], cut: bool) {
        match fshell::clip(self.h, v, cut) {
            Ok(_) => self.say(format!("{} {}. Paste where you want {}.", if v.len() == 1 { leaf(&v[0]) } else { format!("{} items", v.len()) }, if cut { "ready to move" } else { "copied" }, if v.len() == 1 { "it" } else { "them" })),
            Err(e) => self.say(e),
        }
    }
    /// Starts typing a new name for an item in the focused view. False when it is not there.
    fn rename(&mut self, full: &str) -> bool {
        let i = self.tabs[self.tab].at;
        let v = &mut self.pane().v;
        let Some(k) = (0..v.order.len()).find(|k| v.at(*k).is_some_and(|e| v.full(e) == full)) else { return false };
        let (name, dir) = v.at(k).map(|e| (e.name.clone(), e.is_dir())).unwrap_or_default();
        v.only(k);
        v.reveal = true;
        self.name_it(i, full.into(), &name, dir);
        true
    }
    fn name_it(&mut self, pane: usize, full: String, name: &str, dir: bool) {
        let mut e = Edit::new(name);
        // The part before the ending is selected, so typing keeps the kind of file.
        let x = ext_of(name).chars().count();
        if !dir && x > 0 { e.caret -= x + 1 }
        self.edit = Some((Field::Rename(pane, full), e));
        self.dirty = true;
    }
    pub fn act(&mut self, d: Do) {
        let i = self.tabs[self.tab].at;
        let (path, deep, zip) = { let v = &self.here().v; (v.path.clone(), v.deep, v.zip) };
        let picked = self.here().v.paths();
        let real = !path.is_empty() && !deep && !zip;
        // Files stay as they are inside a zip.
        if zip && matches!(d, Do::Cut | Do::Paste | Do::Duplicate | Do::Rename | Do::Recycle | Do::Erase | Do::NewFolder | Do::NewFile | Do::Terminal | Do::OpenWith | Do::Windows) { return self.say("Nothing can be changed inside a zip file. Extract it first.".into()) }
        // Home folders and drives can be opened, not moved or thrown away.
        let fixed = path.is_empty() && !deep;
        self.dirty = true;
        match d {
            Do::Open => self.opened(false),
            Do::OpenTab => self.opened(true),
            Do::OpenSide => if let Some(p) = picked.first().cloned() { if self.tabs[self.tab].panes.len() < 2 { self.act(Do::Split) } self.go_in(1 - i.min(1), &p) },
            Do::OpenWith => fshell::open(self.port.clone(), picked.into_iter().take(1).collect(), "openas"),
            Do::Copy if zip => if !picked.is_empty() { fshell::unzip(self.port.clone(), picked, Take::Copy) },
            Do::Extract | Do::ExtractTo => {
                let v = if zip && !picked.is_empty() { picked } else if zip { crate::zipdir::locate(&path).map(|z| vec![z.0]).unwrap_or_default() } else { picked.into_iter().take(1).collect() };
                if !v.is_empty() { fshell::unzip(self.port.clone(), v, if d == Do::ExtractTo { Take::Ask } else { Take::Beside }) }
            }
            Do::Cut | Do::Copy => if !picked.is_empty() && !fixed {
                self.copy_out(&picked, d == Do::Cut);
            },
            Do::Paste => {
                if !real { return self.say("Open a folder first, then paste.".into()) }
                fshell::paste(self.port.clone(), path);
            }
            Do::Duplicate => if real && !picked.is_empty() { self.job(Job::Copy(picked, path)); },
            Do::CopyPath => { let v = if picked.is_empty() { vec![path] } else { picked }; let r = fshell::text_set(self.h, &v.join("\r\n")); self.say(if let Err(e) = r { e } else if v.len() == 1 { "Path copied.".into() } else { format!("{} paths copied.", v.len()) }) }
            Do::Rename => if !fixed {
                let v = &self.here().v;
                let e = v.at(v.focus).filter(|_| v.is_sel(v.focus)).or_else(|| v.picked().first().copied()).map(|e| v.full(e));
                if let Some(full) = e { self.rename(&full); }
            },
            Do::Recycle | Do::Erase => if !picked.is_empty() {
                if fixed { return self.say("Drives and these folders cannot be deleted from here.".into()) }
                self.job(if d == Do::Erase { Job::Erase(picked) } else { Job::Recycle(picked) });
            },
            Do::NewFolder => if real { fshell::make(self.port.clone(), path, true) },
            Do::NewFile => if real { fshell::make(self.port.clone(), path, false) },
            Do::Undo => match self.undo.pop() {
                Some(u) if u.what.is_empty() => self.say("The last action cannot be undone. Undo again for the one before it.".into()),
                Some(u) => {
                    self.note = None;
                    // Do not stay in a folder that is about to go.
                    if let Job::Recycle(v) = &u.job { let at = self.here().v.path.clone(); if let Some(m) = v.iter().find(|m| within(&at, m)) { self.go(&parent(m)) } }
                    fshell::start_back(self.port.clone(), u);
                } None => self.say("Nothing to undo here.".into()) },
            Do::All => self.pane().v.all(),
            Do::Invert => self.pane().v.invert(),
            Do::Reload => { self.cache.clear(); self.asked.clear(); if deep { self.deep() } else { self.refresh() } fshell::drives(self.port.clone()) }
            Do::Properties | Do::Explorer if zip => if let Some((z, _)) = crate::zipdir::locate(&path) { if d == Do::Properties { fshell::properties(self.port.clone(), vec![z]) } else { shell_in(&explorer(), &format!("/select,\"{z}\""), ""); } },
            Do::Properties => if !picked.is_empty() { fshell::properties(self.port.clone(), picked) } else if real { fshell::properties(self.port.clone(), vec![path]) },
            Do::Windows => {
                let v = &self.here().v;
                let at = if v.count() > 0 { v.focus } else { usize::MAX };
                let r = if at == usize::MAX { None } else { Some(self.cell(i, at)) };
                let (mut x, mut y) = self.mouse;
                if x < 0. { (x, y) = r.map_or((200., 200.), |r| (r.x + 40., r.y + r.h)) }
                let mut p = POINT { x: x as i32, y: y as i32 };
                unsafe { ClientToScreen(self.h as _, &mut p); }
                if real || !picked.is_empty() { fshell::windows_menu(self.port.clone(), if real { path } else { picked.first().map(|p| parent(p)).unwrap_or_default() }, picked, fixed, (p.x, p.y), key(VK_SHIFT)) }
            }
            Do::Terminal => if real { if !shell_in("wt.exe", &format!("-d \"{}\"", path.trim_end_matches('\\').to_string() + if is_root(&path) { "\\\\" } else { "" }), &path) { shell_in("powershell.exe", "", &path); } },
            Do::Explorer => { let e = explorer(); if path.is_empty() { shell_in(&e, "", "") } else if let Some(f) = picked.first() { shell_in(&e, &format!("/select,\"{f}\""), "") } else { shell_in(&e, &format!("\"{path}\""), "") }; }
            Do::PinIt => { for p in picked { if !self.pins.iter().any(|q| same(q, &p)) { self.pins.push(p) } } self.save_pins() }
            Do::PinHere => { if (real || zip) && !self.pins.iter().any(|q| same(q, &path)) { self.pins.push(path) } self.save_pins() }
            Do::Unpin(n) => if n < self.pins.len() { self.pins.remove(n); self.save_pins() },
            Do::PinUp(n) => if n > 0 && n < self.pins.len() { self.pins.swap(n, n - 1); self.save_pins() },
            Do::PinDown(n) => if n + 1 < self.pins.len() { self.pins.swap(n, n + 1); self.save_pins() },
            Do::Side(n, tab) => if let Some(p) = self.side.get(n).map(|s| s.1.clone()) { if tab { self.add_tab(&p) } else { self.go(&p) } },
            Do::SideProps(n) => if let Some(p) = self.side.get(n).map(|s| s.1.clone()) { fshell::properties(self.port.clone(), vec![p]) },
            Do::Hidden | Do::Sidebar => {
                let k = if d == Do::Hidden { K::FilesHidden } else { K::FilesSide };
                self.set(k, !self.cfg.on(k) as i32);
            }
            Do::Grid => { let v = &mut self.pane().v; v.grid = !v.grid; v.reveal = true; (v.scroll, v.scroll_to) = (0., 0.) }
            Do::Split => {
                self.stop_edit(true);
                let t = &mut self.tabs[self.tab];
                if t.panes.len() > 1 { let o = 1 - t.at.min(1); t.panes.remove(o); t.at = 0; self.title() }
                else { let p = self.view(&path); let t = &mut self.tabs[self.tab]; t.panes.push(p); t.at = 1; self.load(1, true); self.title() }
            }
            Do::Swap => { let t = &mut self.tabs[self.tab]; if t.panes.len() > 1 { t.at = 1 - t.at.min(1) } }
            Do::Settings => crate::app::open_settings_at(crate::ui::FILES_TAB),
            Do::NewTab => self.add_tab(""),
            Do::CloseTab(n) => self.close_tab(n),
            Do::OtherTabs(n) => { for k in (0..self.tabs.len()).rev() { if k != n { self.close_tab(k) } } }
            Do::CloneTab(n) => { let v: Vec<String> = self.tabs[n].panes.iter().map(|p| p.v.path.clone()).collect(); let t = self.make_tab(&v); self.tabs.insert(n + 1, t); self.tab = n + 1; self.show_tab() }
            Do::Reopen => if let Some(v) = self.closed.pop() { let t = self.make_tab(&v); self.tabs.push(t); self.tab = self.tabs.len() - 1; self.show_tab() },
            Do::NewWindow => start(&["--new"], if real || zip && !deep { &path } else { "" }),
            Do::SortBy(b) => { let by = [By::Name, By::Time, By::Type, By::Size][b as usize & 3]; self.sort_by(i, by) }
        }
    }
    fn sort_by(&mut self, i: usize, by: By) {
        let v = &mut self.tabs[self.tab].panes[i].v;
        // Newest and largest first is what people look for.
        let s = Sort { by, desc: if v.sort.by == by { !v.sort.desc } else { matches!(by, By::Time | By::Size) }, dirs: v.sort.dirs };
        v.resort(s);
        self.st.sort = Some((match by { By::Name => 0, By::Time => 1, By::Type => 2, By::Size => 3 }, s.desc));
        self.dirty = true;
    }
    /// Changes one option for good, without losing changes made elsewhere in the meantime.
    fn set(&mut self, k: K, v: i32) {
        {
            let _held = hold();
            let mut c = Cfg::load();
            c.set(k, v);
            c.save();
        }
        self.look();
        unsafe { for (n, light) in [(BAR, 1), (SETTINGS, 0)] { let h = FindWindowW(wide(n).as_ptr(), std::ptr::null()); if !h.is_null() { PostMessageW(h, M_RELOAD, light, 0); } } }
        for h in windows() { if h != self.h { unsafe { PostMessageW(h as _, M_RELOAD, 0, 0); } } }
    }
    fn look(&mut self) {
        self.cfg.reload();
        crate::fonts::choose(self.cfg.get(K::Font), self.cfg.get(K::MenuFont));
        let was = self.pal.dark;
        self.pal = pal(&self.cfg);
        if was != self.pal.dark { fshell::dark_menus(self.pal.dark) }
        let (h, d) = (self.cfg.on(K::FilesHidden), self.cfg.on(K::FilesDirs));
        for p in self.tabs.iter_mut().flat_map(|t| &mut t.panes) { if p.v.hidden != h || p.v.sort.dirs != d { p.v.hidden = h; let s = Sort { dirs: d, ..p.v.sort }; p.v.resort(s) } }
        self.frame_color();
        self.dirty = true;
    }
    fn frame_color(&self) {
        let c = self.pal.side;
        wins::attr(self.h, DWMWA_USE_IMMERSIVE_DARK_MODE, self.pal.dark as u32);
        wins::attr(self.h, DWMWA_CAPTION_COLOR, (c & 0xff) << 16 | (c & 0xff00) | (c >> 16 & 0xff));
    }
    fn save_pins(&mut self) { let mut d = Saved::load(); d.pins = Some(self.pins.clone()); d.save(); self.st.pins = d.pins }
    fn save(&mut self) {
        let mut d = Saved::load();
        d.sort = self.st.sort;
        d.side = self.st.side;
        d.cols = self.st.cols.clone();
        if self.primary {
            d.tabs = self.tabs.iter().map(|t| t.panes.iter().map(|p| p.v.path.clone()).collect()).collect();
            d.active = self.tab;
            unsafe {
                let mut p: WINDOWPLACEMENT = std::mem::zeroed();
                p.length = std::mem::size_of_val(&p) as u32;
                if GetWindowPlacement(self.h as _, &mut p) != 0 {
                    // These are relative to the work area, which starts lower with a bar at the top.
                    let (m, w, _) = work_area(self.h);
                    let (r, dx, dy) = (p.rcNormalPosition, w.left - m.left, w.top - m.top);
                    d.place = Some([r.left + dx, r.top + dy, r.right - r.left, r.bottom - r.top, (p.showCmd == SW_SHOWMAXIMIZED as u32) as i32]);
                }
            }
        }
        d.save();
        self.st = d;
    }
    /// Closes the window. A copy that is still running goes on, and the program ends after it.
    fn shut(&mut self) {
        if !self.tabs.is_empty() { self.stop_edit(true) }
        self.menu = None;
        if !self.tabs.is_empty() { self.save() }
        if WORKING.load(SeqCst) == 0 { return self.end() }
        self.leaving = true;
        unsafe { ShowWindow(self.h as _, SW_HIDE); }
        self.tick_on();
    }

    // ---- where things are ----
    fn home(p: &Pane) -> bool { p.v.path.is_empty() && !p.v.deep }
    fn row_h(&self) -> f32 { (self.cfg.f(K::FilesRow) * self.s).round() }
    fn grid_cell(&self, home: bool) -> (f32, f32) {
        let s = self.s;
        if home { return (250. * s, 68. * s) }
        let i = self.cfg.f(K::FilesIcon) * s;
        ((i + 34. * s).max(104. * s), i + 24. * s + 2. * (self.cfg.f(K::FilesFont) + 5.) * s)
    }
    fn cols(&self, i: usize) -> usize {
        let p = &self.tabs[self.tab].panes[i];
        if !p.v.grid && !Self::home(p) { return 1 }
        (((p.area.w - 20. * self.s) / self.grid_cell(Self::home(p)).0) as usize).max(1)
    }
    /// How many of the home page's items are folders. The drives follow under a heading of their own.
    fn homes_shown(&self, i: usize) -> usize { let v = &self.tabs[self.tab].panes[i].v; (0..v.order.len()).take_while(|p| !v.at(*p).unwrap().full.as_deref().is_some_and(is_root)).count() }
    /// The spot of one item, before scrolling is taken off.
    fn spot(&self, i: usize, pos: usize) -> R {
        let p = &self.tabs[self.tab].panes[i];
        let (s, a) = (self.s, p.area);
        if !p.v.grid && !Self::home(p) { let h = self.row_h(); return R::new(a.x + 6. * s, a.y + 4. * s + pos as f32 * h, a.w - 18. * s, h) }
        let n = self.cols(i);
        let (_, h) = self.grid_cell(Self::home(p));
        let w = (a.w - 24. * s) / n as f32;
        if Self::home(p) {
            let f = self.homes_shown(i);
            let rows = f.div_ceil(n) as f32;
            let w = w.min(330. * s);
            let (k, y) = if pos < f { (pos, 38. * s) } else { (pos - f, rows * h + 38. * s + if f > 0 { 46. * s } else { 0. }) };
            return R::new(a.x + 12. * s + (k % n) as f32 * w, a.y + y + (k / n) as f32 * h, w, h);
        }
        R::new(a.x + 10. * s + (pos % n) as f32 * w, a.y + 8. * s + (pos / n) as f32 * h, w, h)
    }
    fn cell(&self, i: usize, pos: usize) -> R { let mut r = self.spot(i, pos); r.y -= self.tabs[self.tab].panes[i].v.scroll.round(); r }
    fn tall(&self, i: usize) -> f32 { let n = self.tabs[self.tab].panes[i].v.order.len(); if n == 0 { return 0. } let (r, a) = (self.spot(i, n - 1), self.tabs[self.tab].panes[i].area); r.y + r.h - a.y + 10. * self.s }
    fn most(&self, i: usize) -> f32 { (self.tall(i) - self.tabs[self.tab].panes[i].area.h).max(0.) }
    /// The first and last items that touch the area between two heights.
    fn between(&self, i: usize, y0: f32, y1: f32) -> (usize, usize) {
        let p = &self.tabs[self.tab].panes[i];
        let n = p.v.order.len();
        if Self::home(p) { return (0, n) }
        let (c, h, a) = (self.cols(i), if p.v.grid { self.grid_cell(false).1 } else { self.row_h() }, p.area);
        let row = |y: f32| ((y - a.y + p.v.scroll) / h).floor().max(0.) as usize;
        ((row(y0 - 8. * self.s) * c).min(n), ((row(y1) + 1) * c).min(n))
    }
    fn show_focus(&mut self, i: usize) {
        let v = &self.tabs[self.tab].panes[i].v;
        if v.order.is_empty() { return }
        let (r, a, most) = (self.spot(i, v.focus), self.tabs[self.tab].panes[i].area, self.most(i));
        let head = if Self::home(&self.tabs[self.tab].panes[i]) { 40. * self.s } else { 6. * self.s };
        let v = &mut self.tabs[self.tab].panes[i].v;
        let (top, end) = (r.y - a.y - head, r.y + r.h - a.y + 6. * self.s - a.h);
        if v.scroll_to > top { v.scroll_to = top } else if v.scroll_to < end { v.scroll_to = end }
        v.scroll_to = v.scroll_to.clamp(0., most);
    }

    // ---- drawing ----
    fn hot(&self, r: R) -> bool { self.menu.is_none() && r.has(self.mouse.0, self.mouse.1) }
    fn blit(&self) { unsafe { let d = GetDC(self.h as _); BitBlt(d, 0, 0, self.cv.w, self.cv.h, self.cv.dc, 0, 0, SRCCOPY); ReleaseDC(self.h as _, d); } }
    fn button(&mut self, cv: &mut Canvas, r: R, g: &str, a: Act, on: bool, hint: &'static str) {
        let (s, p) = (self.s, self.pal);
        let hot = on && self.hot(r);
        if hot { cv.rrect(r, self.rad(), p.hover); self.hint = hint }
        cv.text(r, g, glyph(14. * s), if on { p.text } else { with_alpha(p.dim, 0.45) }, 1, 1);
        if on { self.zones.push((r, a)) }
    }
    fn rad(&self) -> f32 { self.cfg.f(K::FilesRad) * self.s }

    fn draw(&mut self) {
        let t0 = Instant::now();
        let mut cv = std::mem::replace(&mut self.cv, Canvas::new(1, 1));
        let (s, p, w, h) = (self.s, self.pal, cv.w as f32, cv.h as f32);
        self.zones.clear();
        self.crumbs.clear();
        self.hint = "";
        cv.set_clip(None);
        cv.clear(p.bg);
        let strip = 42. * s;
        let bar = 46. * s;
        let foot = if self.cfg.on(K::FilesStatus) { 27. * s } else { 0. };
        cv.rrect(R::new(0., 0., w, strip), 0., p.side);
        self.draw_tabs(&mut cv, w, strip);
        self.draw_bar(&mut cv, R::new(0., strip, w, bar));
        let side = if self.cfg.on(K::FilesSide) { (if self.st.side > 0 { self.st.side as f32 } else { 200. }).clamp(130., 420.) * s } else { 0. }.min(w * 0.45);
        let body = R::new(side, strip + bar, w - side, h - strip - bar - foot);
        self.side.clear();
        if side > 0. { self.draw_side(&mut cv, R::new(0., strip + bar, side, body.h)) }
        let n = self.tabs[self.tab].panes.len();
        let mut need = vec![];
        for i in 0..n {
            let pw = (body.w / n as f32).floor();
            let r = R::new(body.x + pw * i as f32, body.y, pw, body.h);
            self.draw_pane(&mut cv, i, r, n > 1, &mut need);
            cv.set_clip(None);
            if i > 0 { cv.rrect(R::new(r.x, r.y, 1f32.max(s.floor()), r.h), 0., p.line) }
        }
        cv.rrect(R::new(0., strip + bar - 1., w, 1.), 0., p.line);
        if foot > 0. { self.draw_foot(&mut cv, R::new(0., h - foot, w, foot)) }
        self.draw_note(&mut cv, R::new(body.x, body.y, body.w, body.h));
        // Ask for what is missing on screen. Whatever was asked for before and is no longer visible falls away.
        for k in self.icons.waiting() { self.asked.retain(|a| *a != k) }
        need.retain(|k| !self.asked.contains(k));
        self.asked.extend(need.iter().cloned());
        self.icons.want(need);
        self.cv = cv;
        self.dirty = false;
        self.drawn += 1;
        self.slowest = self.slowest.max(t0.elapsed().as_secs_f32());
    }

    fn draw_tabs(&mut self, cv: &mut Canvas, w: f32, strip: f32) {
        let (s, p, rad) = (self.s, self.pal, self.rad());
        let bw = 46. * s;
        let mut free = vec![];
        let n = self.tabs.len();
        let room = w - 3. * bw - 70. * s;
        let tw = (room / n as f32).clamp(44. * s, 216. * s).floor();
        // With more tabs than fit, the strip follows the active one.
        let fit = ((room / tw) as usize).max(1);
        let from = if n <= fit { 0 } else { self.tab.saturating_sub(fit / 2).min(n - fit) };
        let mut x = 8. * s;
        for i in from..(from + fit).min(n) {
            let r = R::new(x, 7. * s, tw - 4. * s, strip - 7. * s);
            let (on, hot) = (i == self.tab, self.hot(r));
            if on {
                cv.rrect(R::new(r.x, r.y, r.w, r.h + rad), rad.min(10. * s), p.bg);
                cv.rrect(R::new(r.x + 10. * s, r.y, r.w - 20. * s, 2. * s), s, p.accent);
            } else if hot || self.drop.as_ref().is_some_and(|d| d.0 == Act::Tab(i)) { cv.rrect(R::new(r.x, r.y + 2. * s, r.w, r.h - 6. * s), rad, p.hover) }
            self.zones.push((r, Act::Tab(i)));
            let x_on = tw > 90. * s && (on || hot);
            cv.text(R::new(r.x + 12. * s, r.y, r.w - if x_on { 38. } else { 20. } * s, r.h - 2. * s), &self.tabs[i].name(), font(12.5 * s), if on { p.text } else { p.dim }, 0, 1);
            if x_on {
                let c = R::new(r.x + r.w - 27. * s, r.y + (r.h - 22. * s) / 2. - s, 22. * s, 22. * s);
                if self.hot(c) { cv.rrect(c, rad.min(11. * s), p.hover); self.hint = "Close this tab (Ctrl+W)" }
                cv.text(c, "\u{E8BB}", glyph(9. * s), p.dim, 1, 1);
                self.zones.push((c, Act::TabX(i)));
            }
            free.push(r);
            x += tw;
        }
        let r = R::new(x + 2. * s, 10. * s, 30. * s, 27. * s);
        self.button(cv, r, "\u{E710}", Act::NewTab, true, "New tab (Ctrl+T)");
        free.push(r);
        let mut maxr = R::default();
        for (k, (g, a)) in [("\u{E921}", Act::Min), (if self.max { "\u{E923}" } else { "\u{E922}" }, Act::Max), ("\u{E8BB}", Act::Shut)].into_iter().enumerate() {
            let r = R::new(w - (3 - k) as f32 * bw, 0., bw, 32. * s);
            let hot = self.hot(r);
            if hot { cv.rrect(r, 0., if a == Act::Shut { 0xffc42b1c } else { p.hover }) }
            cv.text(r, g, glyph(10. * s), if hot && a == Act::Shut { 0xffffffff } else if self.active { p.text } else { p.dim }, 1, 1);
            self.zones.push((r, a));
            if a == Act::Max { maxr = r } else { free.push(r) }
        }
        FRAME.with(|f| *f.borrow_mut() = (strip, maxr, free));
    }

    fn draw_edit(&mut self, cv: &mut Canvas, r: R, f: Font) {
        let (s, p) = (self.s, self.pal);
        let Some((_, e)) = &self.edit else { return };
        let part = |a: usize, b: usize| e.text[a..b].iter().collect::<String>();
        let width = |i: usize| if i == 0 { 0. } else { text_w(&part(0, i).replace(' ', "\u{a0}"), f) };
        let (a, b) = e.range();
        let c = width(e.caret);
        // Long text slides so the caret stays in view.
        let off = (c - r.w + 6. * s).max(0.);
        let keep = cv.clip;
        cv.set_clip(Some(R::new(r.x - s, r.y, r.w + 2. * s, r.h)));
        if a != b { cv.rrect(R::new(r.x + width(a) - off, r.y + (r.h - 19. * s) / 2., width(b) - width(a), 19. * s), 2. * s, with_alpha(p.accent, 0.38)) }
        cv.text(R::new(r.x - off, r.y, r.w + off + 4000., r.h), &e.text().replace(' ', "\u{a0}"), f, p.text, 0, 1);
        cv.rrect(R::new(r.x + c - off, r.y + (r.h - 17. * s) / 2., 1.3f32.max(s), 17. * s), 0., p.accent);
        cv.clip = keep;
        self.edit_at = (r, off);
    }

    fn draw_bar(&mut self, cv: &mut Canvas, r: R) {
        let (s, p, rad) = (self.s, self.pal, self.rad());
        let (path, filter, deep, busy, can) = { let q = self.here(); (q.v.path.clone(), q.v.filter.clone(), q.v.deep, q.busy, (!q.v.back.is_empty() || q.v.deep, !q.v.fwd.is_empty())) };
        let y = r.y + 7. * s;
        let z = 32. * s;
        let mut x = 8. * s;
        for (g, a, on, hint) in [("\u{E72B}", Act::Back, can.0, "Back (Alt+Left)"), ("\u{E72A}", Act::Fwd, can.1, "Forward (Alt+Right)"), ("\u{E74A}", Act::Up, !path.is_empty(), "Up one folder (Alt+Up)"), ("\u{E72C}", Act::Reload, true, "Refresh (F5)")] {
            self.button(cv, R::new(x, y, z, z), g, a, on, hint);
            x += z + 2. * s;
        }
        let mut e = r.w - 8. * s;
        let grid = self.here().v.grid;
        let two = self.tabs[self.tab].panes.len() > 1;
        for (g, a, hint) in [("\u{E712}", Act::More, "More"), (if grid { "\u{E8FD}" } else { "\u{E80A}" }, Act::View, if grid { "Show as a list" } else { "Show as icons" }), ("\u{E746}", Act::Split, if two { "Close the second folder" } else { "Two folders side by side (F6 switches)" })] {
            e -= z;
            if a == Act::Split && two { cv.rrect(R::new(e, y, z, z), rad, p.hover) }
            self.button(cv, R::new(e, y, z, z), g, a, true, hint);
            e -= 2. * s;
        }
        let sw = (r.w * 0.22).clamp(130. * s, 260. * s);
        let sr = R::new(e - 6. * s - sw, y, sw, z);
        let ar = R::new(x + 6. * s, y, sr.x - x - 14. * s, z);
        // Search
        let on = matches!(self.edit, Some((Field::Search, _)));
        cv.rrect(sr, rad, p.field);
        if on { cv.stroke(sr, rad, 1.5 * s, p.accent) }
        cv.text(R::new(sr.x + 4. * s, sr.y, 26. * s, sr.h), "\u{E721}", glyph(12.5 * s), p.dim, 1, 1);
        self.zones.push((sr, Act::Search));
        if self.hot(sr) { self.hint = "Type to filter this folder. Press Enter to look in all folders inside it." }
        let tr = R::new(sr.x + 32. * s, sr.y, sr.w - 60. * s, sr.h);
        if on { self.draw_edit(cv, tr, font(12.5 * s)) } else { cv.text(tr, if filter.is_empty() { "Search" } else { &filter }, font(12.5 * s), if filter.is_empty() { p.dim } else { p.text }, 0, 1) }
        if !filter.is_empty() || deep { self.button(cv, R::new(sr.x + sr.w - 28. * s, sr.y + 4. * s, 24. * s, 24. * s), "\u{E894}", Act::SearchX, true, "Clear the search (Esc)") }
        // Address
        cv.rrect(ar, rad, p.field);
        self.zones.push((ar, Act::Address));
        if matches!(self.edit, Some((Field::Address, _))) {
            cv.stroke(ar, rad, 1.5 * s, p.accent);
            return self.draw_edit(cv, R::new(ar.x + 12. * s, ar.y, ar.w - 24. * s, ar.h), font(12.5 * s));
        }
        let c = crumbs(&path);
        let f = font(12.5 * s);
        let widths: Vec<f32> = c.iter().map(|c| text_w(&c.0, f).min(220. * s) + 16. * s).collect();
        let gap = 13. * s;
        // The end matters most, so parts at the front go first.
        let (mut from, mut need) = (0, widths.iter().sum::<f32>() + gap * c.len() as f32 + 8. * s);
        while need > ar.w - 24. * s && from + 1 < c.len() { need -= widths[from] + gap; from += 1 }
        let mut x = ar.x + 6. * s;
        if from > 0 { cv.text(R::new(x, ar.y, 18. * s, ar.h), "\u{2026}", f, p.dim, 1, 1); x += 18. * s }
        for (i, (n, full)) in c.iter().enumerate().skip(from) {
            let r = R::new(x, ar.y + 4. * s, widths[i].min(ar.x + ar.w - x - 8. * s), ar.h - 8. * s);
            if self.hot(r) || self.drop.as_ref().is_some_and(|d| d.0 == Act::Crumb(self.crumbs.len())) { cv.rrect(r, rad * 0.7, p.hover) }
            cv.text(r, n, f, if i + 1 == c.len() { p.text } else { p.dim }, 1, 1);
            self.zones.push((r, Act::Crumb(self.crumbs.len())));
            self.crumbs.push(full.clone());
            x += r.w;
            if i + 1 < c.len() { cv.text(R::new(x, ar.y, gap, ar.h), "\u{E76C}", glyph(8. * s), p.dim, 1, 1); x += gap }
        }
        if busy { cv.text(R::new(ar.x, ar.y, ar.w - 10. * s, ar.h), "\u{E895}", glyph(11. * s), p.dim, 2, 1) }
    }

    fn draw_side(&mut self, cv: &mut Canvas, r: R) {
        let (s, p, rad) = (self.s, self.pal, self.rad());
        cv.rrect(r, 0., p.side);
        cv.set_clip(Some(r));
        let here = self.here().v.path.clone();
        let mut y = r.y + 10. * s;
        let mut rows: Vec<(String, String, &str, Option<bool>)> = vec![("Home".into(), String::new(), "\u{E80F}", None), ("Pinned".into(), "#".into(), "", None)];
        for q in &self.pins {
            let i = self.homes.iter().position(|h| same(h, q));
            // These are listed in the order of home_folders.
            rows.push((leaf(q), q.clone(), i.and_then(|i| ["\u{E8FC}", "\u{E896}", "\u{E8A5}", "\u{E8B9}", "\u{E8D6}", "\u{E8B2}"].get(i).copied()).unwrap_or("\u{E8B7}"), Some(true)));
        }
        rows.push(("Drives".into(), "#".into(), "", None));
        for d in &self.drives { rows.push((d.name.clone(), d.full.clone().unwrap_or_default(), "\u{EDA2}", Some(false))) }
        rows.push((String::new(), "#".into(), "", None));
        rows.push(("Recycle Bin".into(), "shell:RecycleBinFolder".into(), "\u{E74D}", None));
        for (name, path, g, pin) in rows {
            if path == "#" {
                y += 8. * s;
                if !name.is_empty() { cv.text(R::new(r.x + 18. * s, y, r.w - 24. * s, 24. * s), &name, bold(11. * s), p.dim, 0, 1); y += 24. * s }
                continue;
            }
            let q = R::new(r.x + 8. * s, y, r.w - 16. * s, 30. * s);
            let n = self.side.len();
            let on = same(&here, &path);
            let lit = self.drop.as_ref().is_some_and(|d| d.0 == Act::Side(n));
            if on { cv.rrect(q, rad, with_alpha(p.accent, 0.2)); cv.rrect(R::new(q.x, q.y + 8. * s, 3. * s, q.h - 16. * s), 1.5 * s, p.accent) }
            else if lit || self.hot(q) { cv.rrect(q, rad, p.hover) }
            if lit { cv.stroke(q, rad, 1.5 * s, p.accent) }
            cv.text(R::new(q.x + 8. * s, q.y, 24. * s, q.h), g, glyph(14. * s), if on { p.accent } else { p.dim }, 1, 1);
            cv.text(R::new(q.x + 38. * s, q.y, q.w - 44. * s, q.h), &name, font(12.5 * s), p.text, 0, 1);
            self.zones.push((q, Act::Side(n)));
            self.side.push((name, path, pin == Some(true)));
            y += 31. * s;
        }
        cv.set_clip(None);
        cv.rrect(R::new(r.x + r.w - 1., r.y, 1., r.h), 0., p.line);
        self.zones.push((R::new(r.x + r.w - 4. * s, r.y, 7. * s, r.h), Act::SideEdge));
    }

    /// Column edges from the right: size, type, date. Narrow panes keep the most useful ones.
    fn columns(&self, i: usize) -> Vec<(By, f32, f32)> {
        let a = self.tabs[self.tab].panes[i].area;
        let s = self.s;
        let mut v = vec![];
        let mut e = a.x + a.w - 14. * s;
        let deep = self.tabs[self.tab].panes[i].v.deep;
        for (n, (by, k, d)) in [(By::Size, K::FilesSize, 86), (By::Type, K::FilesType, 150), (By::Time, K::FilesTime, 140)].into_iter().enumerate() {
            if !self.cfg.on(k) || (deep && by == By::Type) { continue }
            let w = self.st.cols.get(n).copied().unwrap_or(d).clamp(50, 400) as f32 * s;
            if e - w < a.x + 190. * s { break }
            if by == By::Type && a.w < 620. * s { continue }
            e -= w;
            v.push((by, e, w));
        }
        v
    }

    fn picture(&mut self, e: &Entry, full: &str, size: i32, need: &mut Vec<(IconKey, i32)>) -> (IconKey, i32) {
        // What is inside a zip has no picture of its own that could be read.
        let key = if self.here().v.zip && crate::zipdir::maybe(&parent(full)) { if e.is_dir() { IconKey::Folder } else { IconKey::Ext(e.ext()) } } else { fshell::icon_key(e, full, self.cfg.on(K::FilesThumbs) && size >= 28) };
        let k = (key, size);
        if self.cache.get(&k).is_none() && !need.contains(&k) { need.push(k.clone()) }
        k
    }
    fn put_icon(&mut self, cv: &mut Canvas, k: &(IconKey, i32), dir: bool, cx: f32, cy: f32, dim: bool) {
        let plain = (if dir { IconKey::Folder } else { match &k.0 { IconKey::Own(p, _) | IconKey::Thumb(p, _) => IconKey::Ext(ext_of(p).to_lowercase()), o => o.clone() } }, k.1);
        let p = self.pal;
        let im = match self.cache.get(k) { Some(Some(im)) => Some(im), _ => None };
        // Until the real one is there, the icon of its type or a sign stands in.
        let im = match im { Some(i) => Some(i), None => match self.cache.get(&plain) { Some(Some(i)) => Some(i), _ => None } };
        match im {
            Some(im) => { let z = (k.1 as f32 / im.w.max(im.h) as f32).min(1.); let mut b = Blit::at(cx.round(), cy.round(), im.w as f32 * z, im.h as f32 * z); if dim { b.alpha = 0.45 }
                // White paper on a white window: a faint line around it keeps it visible.
                if !p.dark && !matches!(k.0, IconKey::Thumb(..)) { for (x, y) in [(-1., 0.), (1., 0.), (0., -1.), (0., 1.)] { cv.image(im, Blit { cx: b.cx + x, cy: b.cy + y, alpha: b.alpha * 0.13, ink: 0xff303848, ..b }) } }
                cv.image(im, b) }
            None => { let z = k.1 as f32; cv.text(R::new(cx - z / 2., cy - z / 2., z, z), if dir { "\u{E8B7}" } else { "\u{E7C3}" }, glyph(z * 0.8), p.dim, 1, 1) }
        }
    }
    fn label(&self, e: &Entry) -> String {
        if self.cfg.on(K::FilesExt) || e.is_dir() { return e.name.clone() }
        let x = ext_of(&e.name);
        if x.is_empty() || x.len() > 5 { e.name.clone() } else { e.name[..e.name.len() - x.len() - 1].to_string() }
    }

    fn draw_pane(&mut self, cv: &mut Canvas, i: usize, r: R, two: bool, need: &mut Vec<(IconKey, i32)>) {
        let (s, p, rad) = (self.s, self.pal, self.rad());
        let t = self.tab;
        let mine = self.tabs[t].at == i;
        let home = Self::home(&self.tabs[t].panes[i]);
        let mut y = r.y;
        if two {
            let q = R::new(r.x, y, r.w, 28. * s);
            if mine { cv.rrect(q, 0., with_alpha(p.accent, 0.13)) }
            let v = &self.tabs[t].panes[i].v;
            // The end of a path says the most, so a long one loses its start.
            let (mut n, f) = (if v.path.is_empty() { "Home".to_string() } else { v.path.clone() }, font(12. * s));
            while text_w(&n, f) > q.w - 26. * s { match n.trim_start_matches("...\\").split_once('\\') { Some((_, b)) if !b.is_empty() => n = format!("...\\{b}"), _ => break } }
            cv.text(R::new(q.x + 14. * s, q.y, q.w - 24. * s, q.h), &n, f, if mine { p.text } else { p.dim }, 0, 1);
            self.zones.push((q, Act::Blank(i)));
            y += q.h;
        }
        if self.tabs[t].panes[i].v.zip && !matches!(self.tabs[t].panes[i].v.state, State::Failed(_)) {
            let q = R::new(r.x, y, r.w, 40. * s);
            cv.rrect(q, 0., with_alpha(p.accent, 0.1));
            self.zones.push((q, Act::Blank(i)));
            let mut e = q.x + q.w - 12. * s;
            for (n, ask) in [("Extract to...", true), ("Extract all", false)] {
                let w = text_w(n, font(12.5 * s)) + 26. * s;
                e -= w;
                let b = R::new(e, q.y + 6. * s, w, q.h - 12. * s);
                let hot = self.hot(b);
                cv.rrect(b, rad, if ask { mix(p.field, p.text, if hot { 0.14 } else { 0.05 }) } else if hot { mix(p.accent, 0xffffffff, 0.2) } else { p.accent });
                cv.text(b, n, font(12.5 * s), if ask { p.text } else { p.on_accent }, 1, 1);
                self.zones.push((b, Act::Take(i, ask)));
                e -= 8. * s;
            }
            cv.text(R::new(q.x + 14. * s, q.y, e - q.x - 20. * s, q.h), "Inside a zip file. Extract it to change anything.", font(12.5 * s), p.dim, 0, 1);
            y += q.h;
        }
        let list = !self.tabs[t].panes[i].v.grid && !home;
        let head = if list { 30. * s } else { 0. };
        self.tabs[t].panes[i].area = R::new(r.x, y + head, r.w, (r.y + r.h - y - head).max(1.));
        self.tabs[t].panes[i].head = head;
        let a = self.tabs[t].panes[i].area;
        if std::mem::take(&mut self.tabs[t].panes[i].v.reveal) { self.show_focus(i); if self.drawn == 0 { let v = &mut self.tabs[t].panes[i].v; v.scroll = v.scroll_to } }
        let most = self.most(i);
        { let q = &mut self.tabs[t].panes[i]; if !q.busy || q.v.state == State::Ready { q.v.scroll_to = q.v.scroll_to.clamp(0., most); q.v.scroll = q.v.scroll.clamp(0., most) } }
        self.zones.push((a, Act::Blank(i)));
        let cols = if list { self.columns(i) } else { vec![] };
        let icon = if list { ((self.cfg.f(K::FilesRow) - 10.).min(32.) * s) as i32 } else if home { (34. * s) as i32 } else { (self.cfg.f(K::FilesIcon) * s) as i32 };
        let size = self.cfg.f(K::FilesFont) * s;
        cv.set_clip(Some(a));
        let (from, to) = self.between(i, a.y, a.y + a.h);
        if home && to > 0 {
            let f = self.homes_shown(i);
            for (n, k) in [("Your folders", 0), ("Drives", f)] { if k < to && (k == f || f > 0) { let q = self.cell(i, k); cv.text(R::new(q.x + 6. * s, q.y - 32. * s, 200. * s, 26. * s), n, bold(14. * s), p.text, 0, 1) } }
        }
        let naming = match &self.edit { Some((Field::Rename(n, f), _)) if *n == i => Some(f.clone()), _ => None };
        for pos in from..to {
            let (e, full, sel, foc, deep) = { let v = &self.tabs[t].panes[i].v; let e = v.at(pos).unwrap(); (e.clone(), v.full(e), v.is_sel(pos), v.focus == pos, v.deep) };
            let q = self.cell(i, pos);
            let hot = self.hot(q) && a.has(self.mouse.0, self.mouse.1) && self.band.is_none();
            let lit = self.drop.as_ref().is_some_and(|d| d.0 == Act::Row(i, pos));
            let box_ = if list { R::new(q.x, q.y, q.w, q.h - 1.) } else { q.inset(3. * s) };
            if sel { cv.rrect(box_, rad, with_alpha(p.accent, if mine && self.active { 0.27 } else { 0.15 })) }
            if hot || lit { cv.rrect(box_, rad, p.hover) }
            if lit || (foc && mine && self.active && self.edit.is_none() && (sel || self.typed.1.is_some())) { cv.stroke(box_, rad, if lit { 2. } else { 1. } * s, with_alpha(p.accent, if lit { 1. } else { 0.6 })) }
            self.zones.push((R::new(q.x, q.y.max(a.y), q.w, (q.y + q.h).min(a.y + a.h) - q.y.max(a.y)), Act::Row(i, pos)));
            let k = self.picture(&e, &full, icon, need);
            let dim = e.hidden();
            let color = if dim { p.dim } else { p.text };
            let edit = naming.as_deref() == Some(full.as_str());
            if list {
                self.put_icon(cv, &k, e.is_dir(), q.x + 10. * s + icon as f32 / 2., q.y + q.h / 2., dim);
                let x = q.x + 20. * s + icon as f32;
                let end = cols.last().map_or(q.x + q.w, |c| c.1) - 10. * s;
                let nr = R::new(x, q.y, end - x, q.h);
                if edit { let b = R::new(x - 6. * s, q.y + s, nr.w + 6. * s, q.h - 3. * s); cv.rrect(b, rad, p.field); cv.stroke(b, rad, 1.5 * s, p.accent); self.draw_edit(cv, nr, font(size)) }
                else if deep {
                    let n = self.label(&e);
                    let w = text_w(&n, font(size)).min(nr.w * 0.6);
                    cv.text(R::new(x, q.y, w + s, q.h), &n, font(size), color, 0, 1);
                    let base = self.tabs[t].panes[i].v.path.len();
                    cv.text(R::new(x + w + 14. * s, q.y, nr.w - w - 14. * s, q.h), parent(&full).get(base..).unwrap_or("").trim_start_matches('\\'), font(size - s), p.dim, 0, 1);
                } else { cv.text(nr, &self.label(&e), font(size), color, 0, 1) }
                for (by, x, w) in &cols {
                    let text = match by {
                        By::Time => time_text(e.time),
                        By::Size => if e.is_dir() { String::new() } else { size_text(e.size) },
                        _ => if e.is_dir() { "Folder".into() } else { let x = e.ext(); if let Some(n) = self.types.get(&x) { n.clone() } else { let k = (IconKey::Ext(x.clone()), icon); if !need.contains(&k) { need.push(k) } x.to_uppercase() } },
                    };
                    let r = *by == By::Size;
                    cv.text(R::new(x + 4. * s, q.y, w - 14. * s, q.h), &text, font(size - 0.5 * s), p.dim, if r { 2 } else { 0 }, 1);
                }
            } else if home {
                self.put_icon(cv, &k, true, q.x + 34. * s, q.y + q.h / 2., false);
                let x = q.x + 64. * s;
                let w = q.w - 78. * s;
                if let Some(f) = e.free.filter(|_| e.size > 0) {
                    cv.text(R::new(x, q.y + 9. * s, w, 20. * s), &e.name, font(13. * s), p.text, 0, 1);
                    let u = 1. - f as f32 / e.size as f32;
                    let b = R::new(x, q.y + 33. * s, w, 5. * s);
                    cv.rrect(b, 2.5 * s, p.field);
                    cv.rrect(R::new(b.x, b.y, (b.w * u).max(5. * s), b.h), 2.5 * s, if u > 0.92 { 0xffe5534b } else { p.accent });
                    cv.text(R::new(x, q.y + 41. * s, w, 18. * s), &format!("{} free of {}", size_text(f), size_text(e.size)), font(11. * s), p.dim, 0, 1);
                } else { cv.text(R::new(x, q.y, w, q.h), &e.name, font(13. * s), p.text, 0, 1) }
            } else {
                self.put_icon(cv, &k, e.is_dir(), q.x + q.w / 2., q.y + 10. * s + icon as f32 / 2., dim);
                let lh = size + 5. * s;
                let nr = R::new(q.x + 8. * s, q.y + 14. * s + icon as f32, q.w - 16. * s, lh);
                if edit { let b = R::new(nr.x - 4. * s, nr.y - 2. * s, nr.w + 8. * s, lh + 5. * s); cv.rrect(b, rad, p.field); cv.stroke(b, rad, 1.5 * s, p.accent); self.draw_edit(cv, nr, font(size)) }
                else {
                    let n = self.label(&e);
                    let f = font(size);
                    let (one, two) = wrap(&n, |t| text_w(t, f) <= nr.w);
                    cv.text(nr, &one, f, color, 1, 1);
                    if !two.is_empty() { cv.text(R::new(nr.x, nr.y + lh, nr.w, lh), &two, f, color, 1, 1) }
                }
            }
        }
        // Nothing to show
        let v = &self.tabs[t].panes[i].v;
        if v.order.is_empty() {
            let (title, more) = match &v.state {
                State::Failed(e) => (e.clone(), Some(if v.zip { "Open with another program" } else { "Open in Windows File Explorer" })),
                State::Loading if self.tabs[t].panes[i].asked.elapsed() < Duration::from_millis(250) => (String::new(), None),
                State::Loading if v.deep => (format!("Looking through {} items...", self.tabs[t].panes[i].scanned), None),
                State::Loading => ("Opening...".into(), None),
                _ if v.deep => ("Nothing found in this folder or the folders inside it.".into(), None),
                _ if !v.filter.is_empty() => ("Nothing here matches. Press Enter to look in all folders inside this one.".into(), None),
                _ if !v.items.is_empty() => ("Only hidden items in here.".into(), None),
                _ => ("This folder is empty.".into(), None),
            };
            cv.text(R::new(a.x + 20. * s, a.y + a.h * 0.32, a.w - 40. * s, 26. * s), &title, font(13.5 * s), p.dim, 1, 1);
            if let Some(m) = more {
                let w = (text_w(m, font(12.5 * s)) + 32. * s).min(a.w - 20. * s);
                let b = R::new(a.x + (a.w - w) / 2., a.y + a.h * 0.32 + 36. * s, w, 32. * s);
                cv.rrect(b, rad, if self.hot(b) { mix(p.field, p.text, 0.1) } else { p.field });
                cv.text(b, m, font(12.5 * s), p.text, 1, 1);
                self.zones.push((b, Act::Fallback(i)));
            }
        }
        if let Some((n, from, _)) = &self.band { if *n == i {
            let v = &self.tabs[t].panes[i].v;
            let (x0, y0, x1, y1) = (from.0, from.1 - v.scroll, self.mouse.0, self.mouse.1);
            let b = R::new(x0.min(x1), y0.min(y1), (x1 - x0).abs().max(1.), (y1 - y0).abs().max(1.));
            cv.rrect(b, 0., with_alpha(p.accent, 0.16));
            cv.stroke(b, 0., s, with_alpha(p.accent, 0.7));
        } }
        if most > 0. {
            let (track, thumb) = self.thumb(i);
            let hot = self.hot(track) || matches!(self.press, Some((Act::Scroll(n), ..)) if n == i);
            cv.rrect(if hot { thumb } else { R::new(thumb.x + 3. * s, thumb.y, thumb.w - 4. * s, thumb.h) }, 4. * s, with_alpha(p.text, if hot { 0.42 } else { 0.22 }));
            self.zones.push((track, Act::Scroll(i)));
        }
        if self.drop.as_ref().is_some_and(|d| d.0 == Act::Blank(i)) { cv.stroke(a.inset(2. * s), rad, 2. * s, p.accent) }
        cv.set_clip(None);
        if list {
            let hy = a.y - head;
            let sort = self.tabs[t].panes[i].v.sort;
            let name_end = cols.last().map_or(a.x + a.w - 14. * s, |c| c.1);
            let mut heads = vec![(By::Name, a.x + 12. * s, name_end - a.x - 12. * s, "Name")];
            for (b, x, w) in &cols { heads.push((*b, *x, *w, match b { By::Time => "Changed", By::Type => "Type", _ => "Size" })) }
            for (b, x, w, n) in heads {
                let q = R::new(x, hy + 2. * s, w, head - 4. * s);
                if self.hot(q) { cv.rrect(q, rad, p.hover) }
                let end = b == By::Size;
                cv.text(R::new(x + 4. * s, hy, w - 14. * s, head), n, font(11.5 * s), if sort.by == b { p.text } else { p.dim }, if end { 2 } else { 0 }, 1);
                if sort.by == b { let tw = text_w(n, font(11.5 * s)); let ax = if end { x + w - 26. * s - tw } else { x + 8. * s + tw }; cv.text(R::new(ax, hy, 12. * s, head), if sort.desc { "\u{E70D}" } else { "\u{E70E}" }, glyph(8. * s), p.accent, 1, 1) }
                self.zones.push((q, Act::Head(i, b)));
            }
            for (n, (_, x, _)) in cols.iter().enumerate() { cv.rrect(R::new(*x - 2. * s, hy + 9. * s, 1., head - 18. * s), 0., p.line); self.zones.push((R::new(x - 6. * s, hy, 9. * s, head), Act::Edge(i, n))) }
            cv.rrect(R::new(a.x, a.y - 1., a.w, 1.), 0., p.line);
        }
    }
    /// The scroll bar's track and its handle.
    fn thumb(&self, i: usize) -> (R, R) {
        let (s, q) = (self.s, &self.tabs[self.tab].panes[i]);
        let track = R::new(q.area.x + q.area.w - 12. * s, q.area.y + 2. * s, 11. * s, q.area.h - 4. * s);
        let h = (track.h * q.area.h / self.tall(i).max(1.)).clamp(32. * s, track.h);
        (track, R::new(track.x, track.y + (track.h - h) * (q.v.scroll / self.most(i).max(1.)), track.w - s, h))
    }

    fn draw_foot(&mut self, cv: &mut Canvas, r: R) {
        let (s, p) = (self.s, self.pal);
        cv.rrect(r, 0., p.side);
        let q = self.here();
        let v = &q.v;
        let n = v.order.len();
        let mut t = if Self::home(q) || matches!(v.state, State::Failed(_)) || n == 0 && v.state == State::Loading { String::new() } else { format!("{n} {}", if n == 1 { "item" } else { "items" }) };
        if v.deep { t = format!("{n} found{}", if q.busy { format!(", {} looked at", q.scanned) } else if n >= 20_000 { " (showing the first 20,000)".into() } else { String::new() }) } else if !v.filter.is_empty() { t += &format!(" of {}", v.items.len()) }
        let sel = v.picked();
        if !sel.is_empty() {
            t += &format!("    {} selected", sel.len());
            if sel.iter().all(|e| !e.is_dir()) { t += &format!(", {}", size_text(sel.iter().map(|e| e.size).sum())) }
        }
        let right = if self.hint.is_empty() { q.space.map_or(String::new(), |(f, _)| format!("{} free", size_text(f))) } else { self.hint.to_string() };
        let f = font(11.5 * s);
        let w = text_w(&right, f).min(r.w * 0.6);
        cv.text(R::new(r.x + 14. * s, r.y, r.w - w - 40. * s, r.h), &t, f, p.dim, 0, 1);
        cv.text(R::new(r.x + r.w - w - 14. * s, r.y, w + s, r.h), &right, f, p.dim, 0, 1);
    }
    fn draw_note(&mut self, cv: &mut Canvas, r: R) {
        // News first, then how far the extracting is.
        let (t, undo, stop) = match (&self.note, self.running.last()) { (Some((t, _, u)), _) => (t.clone(), *u && !self.undo.is_empty(), false), (None, Some((_, t))) => (t.clone(), false, true), _ => return };
        let (t, s, p, rad) = (&t, self.s, self.pal, self.rad());
        let f = font(12.5 * s);
        let extra = if undo { 118. } else if stop { 82. } else { 40. } * s;
        let w = (text_w(t, f) + 24. * s + extra).min(r.w - 24. * s);
        let b = R::new(r.x + (r.w - w) / 2., r.y + r.h - 52. * s, w, 38. * s);
        cv.shadow(b, rad, 12. * s, 0x60000000);
        cv.rrect(b, rad, mix(p.bg, p.text, 0.14));
        cv.text(R::new(b.x + 14. * s, b.y, b.w - 20. * s - extra, b.h), t, f, p.text, 0, 1);
        if undo {
            let u = R::new(b.x + b.w - 108. * s, b.y + 6. * s, 68. * s, b.h - 12. * s);
            cv.rrect(u, rad, if self.hot(u) { mix(p.accent, 0xffffffff, 0.2) } else { p.accent });
            cv.text(u, "Undo", bold(12. * s), p.on_accent, 1, 1);
            self.zones.push((u, Act::Undo));
        }
        if stop {
            let u = R::new(b.x + b.w - 74. * s, b.y + 6. * s, 68. * s, b.h - 12. * s);
            cv.rrect(u, rad, if self.hot(u) { mix(p.accent, 0xffffffff, 0.2) } else { p.accent });
            cv.text(u, "Stop", bold(12. * s), p.on_accent, 1, 1);
            return self.zones.push((u, Act::Stop));
        }
        let x = R::new(b.x + b.w - 33. * s, b.y + 6. * s, 26. * s, b.h - 12. * s);
        if self.hot(x) { cv.rrect(x, rad, p.hover) }
        cv.text(x, "\u{E8BB}", glyph(9. * s), p.dim, 1, 1);
        self.zones.push((x, Act::NoteX));
    }

    // ---- input ----
    fn hit(&self, x: f32, y: f32) -> Option<Act> { self.zones.iter().rev().find(|z| z.0.has(x, y)).map(|z| z.1) }
    fn stop_edit(&mut self, keep: bool) {
        let Some((f, e)) = self.edit.take() else { return };
        self.dirty = true;
        if let (Field::Rename(_, full), true) = (f, keep) {
            let new = e.text();
            if new == leaf(&full) || new.is_empty() { return }
            if let Some(e) = bad_name(&new) { return self.say(e.into()) }
            self.job(Job::Rename(full, new));
        }
    }
    fn edit_pos(&self, x: f32) -> usize {
        let Some((f, e)) = &self.edit else { return 0 };
        let size = if matches!(f, Field::Rename(..)) { self.cfg.f(K::FilesFont) } else { 12.5 } * self.s;
        let x = x - self.edit_at.0.x + self.edit_at.1;
        let w = |i: usize| text_w(&e.text[..i].iter().collect::<String>().replace(' ', "\u{a0}"), font(size));
        (0..=e.text.len()).min_by(|a, b| (w(*a) - x).abs().total_cmp(&(w(*b) - x).abs())).unwrap_or(0)
    }
    fn focus_pane(&mut self, i: usize) { let t = &mut self.tabs[self.tab]; if t.at != i && i < t.panes.len() { t.at = i; self.title() } }

    fn down(&mut self, x: f32, y: f32) {
        let Some(a) = self.hit(x, y) else { return self.stop_edit(true) };
        // Clicks inside the text field being edited place the caret.
        let inside = self.edit.is_some() && self.edit_at.0.inset(-6. * self.s).has(x, y) && match (&self.edit, a) { (Some((Field::Address, _)), Act::Address) | (Some((Field::Search, _)), Act::Search) => true, (Some((Field::Rename(..), _)), Act::Row(..)) => true, _ => false };
        if inside {
            let p = self.edit_pos(x);
            if let Some((_, e)) = &mut self.edit { e.caret = p; if !key(VK_SHIFT) { e.mark = p } }
            self.press = Some((a, (x, y), true));
            self.dirty = true;
            return;
        }
        self.stop_edit(true);
        // Finishing a rename can move rows, but the click belongs to what was under the pointer.
        let (ctrl, shift) = (key(VK_CONTROL), key(VK_SHIFT));
        let now = Instant::now();
        let twice = self.last.is_some_and(|(b, t, q)| b == a && now - t < Duration::from_millis(unsafe { GetDoubleClickTime() } as u64) && (q.0 - x).abs() + (q.1 - y).abs() < 6. * self.s);
        self.last = if twice { None } else { Some((a, now, (x, y))) };
        self.press = Some((a, (x, y), false));
        match a {
            Act::Row(i, pos) => {
                self.focus_pane(i);
                let single = self.cfg.get(K::FilesClick) == 1;
                let v = &mut self.pane().v;
                if twice && !ctrl && !shift && !single { v.only(pos); self.press = None; return self.opened(false) }
                if shift { v.span(pos, ctrl) } else if ctrl { v.toggle(pos) }
                // A selected item keeps the others until the button comes up, so all of them can be dragged.
                else if !v.is_sel(pos) { v.only(pos) } else { v.focus = pos }
            }
            Act::Blank(i) => {
                self.focus_pane(i);
                let v = &mut self.pane().v;
                if !ctrl && !shift { v.clear_sel() }
                let (sc, keep) = (v.scroll, v.sel.clone());
                self.band = Some((i, (x, y + sc), keep));
            }
            Act::Scroll(i) => {
                let (_, th) = self.thumb(i);
                if !th.has(x, y) { let d = self.tabs[self.tab].panes[i].area.h * if y < th.y { -0.9 } else { 0.9 }; self.wheel_to(i, d); self.press = None }
                else { self.press = Some((a, (x, y - th.y), false)) }
            }
            Act::Tab(i) => self.pick_tab(i),
            Act::Search => {
                let f = self.here().v.filter.clone();
                self.edit = Some((Field::Search, Edit::new(&f)));
            }
            Act::Address => self.address(),
            _ => {}
        }
        self.dirty = true;
    }
    fn address(&mut self) { let p = self.here().v.path.clone(); self.edit = Some((Field::Address, Edit::new(&p))); self.dirty = true }
    fn wheel_to(&mut self, i: usize, d: f32) { let m = self.most(i); let v = &mut self.tabs[self.tab].panes[i].v; v.scroll_to = (v.scroll_to + d).clamp(0., m); self.dirty = true }

    fn up_at(&mut self, x: f32, y: f32) {
        self.band = None;
        self.dirty = true;
        let Some((a, _, edit)) = self.press.take() else { return };
        if edit { return }
        let now = self.hit(x, y);
        if now != Some(a) { return }
        let (ctrl, shift) = (key(VK_CONTROL), key(VK_SHIFT));
        match a {
            Act::Row(_, pos) if !ctrl && !shift => {
                let single = self.cfg.get(K::FilesClick) == 1;
                self.pane().v.only(pos);
                if single { self.opened(false) }
            }
            Act::TabX(i) => self.close_tab(i),
            Act::NewTab => self.act(Do::NewTab),
            Act::Min => unsafe { ShowWindow(self.h as _, SW_MINIMIZE); },
            Act::Max => unsafe { ShowWindow(self.h as _, if self.max { SW_RESTORE } else { SW_MAXIMIZE }); },
            Act::Shut => self.shut(),
            Act::Back => self.step(true),
            Act::Fwd => self.step(false),
            Act::Up => self.up(),
            Act::Reload => self.act(Do::Reload),
            Act::Crumb(i) => if let Some(p) = self.crumbs.get(i).cloned() { if ctrl { self.add_tab(&p) } else { self.go(&p) } },
            Act::SearchX => self.unsearch(),
            Act::Split => self.act(Do::Split),
            Act::View => self.act(Do::Grid),
            Act::More => self.more_menu(),
            Act::Side(i) => if let Some(p) = self.side.get(i).map(|s| s.1.clone()) { if p.starts_with("shell:") { shell_in(&explorer(), &p, ""); } else if ctrl { self.add_tab(&p) } else { self.go(&p) } },
            Act::Head(i, b) => { self.focus_pane(i); self.sort_by(i, b) }
            Act::Undo => self.act(Do::Undo),
            Act::NoteX => self.note = None,
            Act::Stop => if let Some(r) = self.running.last() { r.0.store(true, SeqCst) },
            Act::Take(i, ask) => { self.focus_pane(i); self.pane().v.clear_sel(); self.act(if ask { Do::ExtractTo } else { Do::Extract }) }
            Act::Fallback(i) if self.tabs[self.tab].panes[i].v.zip => if let Some((z, _)) = crate::zipdir::locate(&self.tabs[self.tab].panes[i].v.path) { fshell::open(self.port.clone(), vec![z], "openas") },
            Act::Fallback(_) => { let p = self.here().v.path.clone(); shell_in(&explorer(), &format!("\"{p}\""), ""); }
            _ => {}
        }
    }
    fn unsearch(&mut self) {
        self.edit = None;
        let i = self.tabs[self.tab].at;
        let p = self.pane();
        p.v.filter.clear();
        if p.v.deep { p.stop(); p.v.deep = false; p.v.items.clear(); p.v.sel.clear(); p.v.order.clear(); p.v.state = State::Loading; self.load(i, true) } else { p.v.arrange() }
        self.dirty = true;
    }

    fn moved(&mut self, x: f32, y: f32, left: bool) {
        let was = self.mouse;
        self.mouse = (x, y);
        let over = self.hit(x, y);
        let cur = match self.press.map(|p| p.0).or(over) { Some(Act::Edge(..) | Act::SideEdge) => IDC_SIZEWE, Some(Act::Address | Act::Search) => IDC_IBEAM, _ => IDC_ARROW };
        POINTER.set(cur);
        if !left && self.press.is_some() { self.press = None; self.band = None }
        if let Some((a, at, edit)) = self.press {
            let far = (x - at.0).abs() + (y - at.1).abs() > 7. * self.s;
            match a {
                _ if edit => { let p = self.edit_pos(x); if let Some((_, e)) = &mut self.edit { e.caret = p } self.dirty = true }
                Act::Row(i, _) if far => {
                    let v = &self.tabs[self.tab].panes[i].v;
                    if v.zip { self.press = None; self.dirty = true; return self.say("To take something out of a zip file, use Extract or Copy.".into()) }
                    // Drives and the folders on the home page stay where they are.
                    if !v.path.is_empty() || v.deep { let v = v.paths(); if !v.is_empty() { self.press = None; self.modal = Some(Modal::Drag(v)) } }
                }
                Act::Tab(i) if far => if let Some(Act::Tab(j) | Act::TabX(j)) = over { if i != j && j < self.tabs.len() { let t = self.tabs.remove(i); self.tabs.insert(j, t); self.tab = j; self.press = Some((Act::Tab(j), at, false)) } },
                Act::Scroll(i) => {
                    let (tr, th) = self.thumb(i);
                    let m = self.most(i);
                    let v = &mut self.tabs[self.tab].panes[i].v;
                    v.scroll_to = ((y - at.1 - tr.y) / (tr.h - th.h).max(1.) * m).clamp(0., m);
                    v.scroll = v.scroll_to;
                }
                Act::SideEdge => self.st.side = (x / self.s).clamp(130., 420.) as i32,
                Act::Edge(i, n) => if let Some((by, l, w)) = self.columns(i).get(n).copied() {
                    let k = match by { By::Size => 0, By::Type => 1, _ => 2 };
                    let mut c = if self.st.cols.len() == 3 { self.st.cols.clone() } else { vec![86, 150, 140] };
                    c[k] = ((l + w - x) / self.s).clamp(50., 400.) as i32;
                    self.st.cols = c;
                },
                _ => {}
            }
            self.dirty = true;
        }
        if self.band.is_some() { self.banded(); }
        // Redraw only when something under the pointer changed.
        if self.hit(was.0, was.1) != over || self.band.is_some() { self.dirty = true }
    }
    /// Selects what the rubber band touches.
    fn banded(&mut self) {
        let Some((i, from, keep)) = self.band.take() else { return };
        let sc = self.tabs[self.tab].panes[i].v.scroll;
        let (x0, x1) = (from.0.min(self.mouse.0), from.0.max(self.mouse.0));
        let (y0, y1) = ((from.1 - sc).min(self.mouse.1), (from.1 - sc).max(self.mouse.1));
        if x1 - x0 + y1 - y0 > 5. * self.s {
            let (a, b) = self.between(i, y0, y1);
            let hits: Vec<usize> = (a..b).filter(|p| { let r = self.cell(i, *p); r.x < x1 && r.x + r.w > x0 && r.y < y1 && r.y + r.h > y0 }).collect();
            let v = &mut self.tabs[self.tab].panes[i].v;
            if keep.len() == v.sel.len() { v.sel.clone_from(&keep) }
            for h in &hits { let k = v.order[*h] as usize; v.sel[k] = true }
            if let Some(h) = hits.last() { v.focus = *h; v.anchor = *h }
        }
        self.band = Some((i, from, keep));
    }

    fn pop(&mut self, items: Vec<menus::Item>, x: f32, y: f32) {
        let mut p = POINT { x: x as i32, y: y as i32 };
        unsafe { ClientToScreen(self.h as _, &mut p); }
        let work = unsafe { mon_info(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)).1 };
        let m = Menu::new(items, &self.cfg, self.s, (0., -1.), |w, h| {
            let x = (p.x as f32).min(work.right as f32 - w - 4.).max(work.left as f32 + 4.);
            let y = if p.y as f32 + h > work.bottom as f32 - 4. { (p.y as f32 - h).max(work.top as f32 + 4.) } else { p.y as f32 };
            (x, y)
        });
        self.menu = Some(m);
        self.dirty = true;
    }
    fn more_menu(&mut self) {
        let d = |g, l: &str, d| item(g, l, Cmd::Files(d));
        let hid = if self.cfg.on(K::FilesHidden) { "Hide hidden items" } else { "Show hidden items" };
        let side = if self.cfg.on(K::FilesSide) { "Hide the sidebar" } else { "Show the sidebar" };
        let v = vec![d("\u{E710}", "New tab", Do::NewTab), d("\u{E78B}", "New window", Do::NewWindow), d("\u{E7A7}", "Open closed tab again", Do::Reopen), sep(), d("\u{E8B3}", "Select all", Do::All), d("\u{E8AB}", "Swap selection", Do::Invert), sep(),
            d("\u{ED1A}", hid, Do::Hidden), d("\u{E8A0}", side, Do::Sidebar), sep(), d("\u{E8DA}", "Open in Windows File Explorer", Do::Explorer), d("\u{E713}", "Plume Files settings", Do::Settings)];
        let r = self.zones.iter().find(|z| z.1 == Act::More).map_or((0., 0.), |z| (z.0.x, z.0.y + z.0.h + 4.));
        self.pop(v, r.0, r.1);
    }
    fn context(&mut self, x: f32, y: f32) {
        self.stop_edit(true);
        let d = |g, l: &str, d| item(g, l, Cmd::Files(d));
        let v = match self.hit(x, y) {
            Some(Act::Row(i, pos)) => { self.focus_pane(i); let v = &mut self.pane().v; if !v.is_sel(pos) { v.only(pos) } else { v.focus = pos } self.item_menu() }
            Some(Act::Blank(i)) => { self.focus_pane(i); self.pane().v.clear_sel(); self.blank_menu() }
            Some(Act::Side(n)) => {
                let Some((_, p, pin)) = self.side.get(n).cloned() else { return };
                if p.starts_with("shell:") { return }
                let mut v = vec![d("\u{E8E5}", "Open", Do::Side(n, false)), d("\u{E710}", "Open in new tab", Do::Side(n, true))];
                if pin { let k = self.pins.iter().position(|q| *q == p).unwrap_or(0); v.extend([sep(), d("\u{E74A}", "Move up", Do::PinUp(k)), d("\u{E74B}", "Move down", Do::PinDown(k)), d("\u{E77A}", "Remove from the sidebar", Do::Unpin(k))]) }
                if !p.is_empty() { v.extend([sep(), d("\u{E946}", "Properties", Do::SideProps(n))]) }
                v
            }
            Some(Act::Tab(n) | Act::TabX(n)) => vec![d("\u{E710}", "New tab", Do::NewTab), d("\u{E8C8}", "Copy this tab", Do::CloneTab(n)), d("\u{E7A7}", "Open closed tab again", Do::Reopen), sep(), d("\u{E8BB}", "Close tab", Do::CloseTab(n)), d("\u{E894}", "Close other tabs", Do::OtherTabs(n))],
            Some(Act::Head(i, _)) => { self.focus_pane(i); vec![d("\u{E8CB}", "Sort by name", Do::SortBy(0)), d("\u{E8CB}", "Sort by date", Do::SortBy(1)), d("\u{E8CB}", "Sort by type", Do::SortBy(2)), d("\u{E8CB}", "Sort by size", Do::SortBy(3)), sep(), d("\u{E713}", "Choose columns", Do::Settings)] }
            _ => return,
        };
        self.pop(v, x, y);
    }
    fn item_menu(&self) -> Vec<menus::Item> {
        let d = |g, l: &str, d| item(g, l, Cmd::Files(d));
        let v = &self.here().v;
        let sel = v.picked();
        let (dirs, one) = (sel.iter().all(|e| v.enters(e)), sel.len() == 1);
        let mut m = vec![d("\u{E8E5}", "Open", Do::Open)];
        if v.zip {
            if dirs { m.push(d("\u{E710}", "Open in new tab", Do::OpenTab)) }
            m.extend([sep(), d("\u{E8B7}", "Extract", Do::Extract), d("\u{E8DE}", "Extract to...", Do::ExtractTo), d("\u{E8C8}", "Copy", Do::Copy), sep(), d("\u{E71B}", if one { "Copy path" } else { "Copy paths" }, Do::CopyPath)]);
            return m;
        }
        let zip = one && !sel[0].is_dir() && dirs;
        if dirs { m.push(d("\u{E710}", "Open in new tab", Do::OpenTab)); if one { m.push(d("\u{E746}", "Open on the other side", Do::OpenSide)) } } else if one { m.push(d("\u{E7AC}", "Open with", Do::OpenWith)) }
        if zip { m.extend([d("\u{E7AC}", "Open with", Do::OpenWith), sep(), d("\u{E8B7}", "Extract all", Do::Extract), d("\u{E8DE}", "Extract to...", Do::ExtractTo)]) }
        if !Self::home(self.here()) {
            m.extend([sep(), d("\u{E8C6}", "Cut", Do::Cut), d("\u{E8C8}", "Copy", Do::Copy)]);
            if !v.deep { m.push(d("\u{F413}", "Make a copy here", Do::Duplicate)) }
            if one { m.push(d("\u{E8AC}", "Rename", Do::Rename)) }
            m.extend([d("\u{E74D}", "Move to Recycle Bin", Do::Recycle), sep()]);
        } else { m.push(sep()) }
        m.push(d("\u{E71B}", if one { "Copy path" } else { "Copy paths" }, Do::CopyPath));
        if dirs { m.push(d("\u{E718}", "Add to the sidebar", Do::PinIt)) }
        m.extend([d("\u{E946}", "Properties", Do::Properties), sep(), d("\u{E8C4}", "More from Windows", Do::Windows)]);
        m
    }
    fn blank_menu(&self) -> Vec<menus::Item> {
        let d = |g, l: &str, d| item(g, l, Cmd::Files(d));
        let v = &self.here().v;
        let mut m = vec![];
        if v.zip { m.extend([d("\u{E8B7}", "Extract all", Do::Extract), d("\u{E8DE}", "Extract to...", Do::ExtractTo)]) }
        if !v.path.is_empty() && !v.deep && !v.zip {
            m.extend([d("\u{E8F4}", "New folder", Do::NewFolder), d("\u{E8A5}", "New text file", Do::NewFile)]);
            if fshell::can_paste() { m.push(d("\u{E77F}", "Paste", Do::Paste)) }
        }
        if let Some(u) = self.undo.last() { m.push(d("\u{E7A7}", &format!("Undo {}", u.what), Do::Undo)) }
        if !m.is_empty() { m.push(sep()) }
        m.push(d(if v.grid { "\u{E8FD}" } else { "\u{E80A}" }, if v.grid { "Show as a list" } else { "Show as icons" }, Do::Grid));
        m.extend([d("\u{E8B3}", "Select all", Do::All), d("\u{E72C}", "Refresh", Do::Reload)]);
        if v.zip && !v.deep { m.extend([sep(), d("\u{E718}", "Add this folder to the sidebar", Do::PinHere), d("\u{E946}", "Properties of the zip file", Do::Properties)]) }
        if !v.path.is_empty() && !v.deep && !v.zip { m.extend([sep(), d("\u{E718}", "Add this folder to the sidebar", Do::PinHere), d("\u{E756}", "Open a terminal here", Do::Terminal), d("\u{E8DA}", "Open in Windows File Explorer", Do::Explorer), d("\u{E946}", "Properties", Do::Properties), sep(), d("\u{E8C4}", "More from Windows", Do::Windows)]) }
        m
    }

    fn typing(&mut self, vk: u16, ctrl: bool, shift: bool) {
        let Some((f, e)) = &mut self.edit else { return };
        let f = f.clone();
        self.dirty = true;
        match vk {
            VK_ESCAPE => { self.edit = None; if f == Field::Search { self.unsearch() } }
            VK_RETURN => match f {
                Field::Rename(..) => self.stop_edit(true),
                Field::Address => { let t = e.text(); self.edit = None; self.visit(&t) }
                Field::Search => { self.edit = None; self.deep() }
            },
            VK_TAB => self.stop_edit(true),
            // From the search field straight into the results.
            VK_DOWN if f == Field::Search => { self.edit = None; let v = &mut self.pane().v; if v.count() == 0 { v.only(0) } v.reveal = true }
            0x43 | 0x58 if ctrl => { let t = e.picked(); if vk == 0x58 { e.insert("") } if !t.is_empty() { let _ = fshell::text_set(self.h, &t); } self.edited() }
            0x56 if ctrl => { match fshell::text_get() { Some(t) => { e.insert(t.lines().next().unwrap_or("")); self.edited() } None => self.say("The program you copied from does not answer.".into()) } }
            _ => if e.key(vk, ctrl, shift) { self.edited() } else if ctrl || vk >= VK_F1 && vk <= VK_F12 { let k = [0x54, 0x57, VK_TAB].contains(&vk); if k { self.stop_edit(true); self.keyed(vk) } },
        }
    }
    fn edited(&mut self) {
        self.dirty = true;
        let Some((Field::Search, e)) = &self.edit else { return };
        let t = e.text();
        let i = self.tabs[self.tab].at;
        let p = self.pane();
        if p.v.filter == t { return }
        // Typing again after a search in all folders goes back to this folder.
        if p.v.deep { p.stop(); p.v.deep = false; p.v.items.clear(); p.v.sel.clear(); p.v.order.clear(); p.v.state = State::Loading; p.v.filter = t; return self.load(i, true) }
        p.v.filter = t;
        p.v.arrange();
        (p.v.scroll, p.v.scroll_to) = (0., 0.);
    }

    fn keyed(&mut self, vk: u16) {
        let (ctrl, shift, alt) = (key(VK_CONTROL), key(VK_SHIFT), key(VK_MENU));
        if alt { match vk { VK_LEFT => return self.step(true), VK_RIGHT => return self.step(false), VK_UP => return self.up(), VK_RETURN => return self.act(Do::Properties), 0x44 => return self.address(), _ => return } }
        if self.edit.is_some() { return self.typing(vk, ctrl, shift) }
        self.dirty = true;
        let i = self.tabs[self.tab].at;
        match vk {
            0x41 if ctrl => self.act(Do::All),
            0x43 if ctrl && shift => self.act(Do::CopyPath),
            0x43 if ctrl => self.act(Do::Copy),
            0x58 if ctrl => self.act(Do::Cut),
            0x56 if ctrl => self.act(Do::Paste),
            0x5A if ctrl => self.act(Do::Undo),
            0x54 if ctrl && shift => self.act(Do::Reopen),
            0x54 if ctrl => self.act(Do::NewTab),
            0x57 if ctrl => self.close_tab(self.tab),
            0x4E if ctrl && shift => self.act(Do::NewFolder),
            0x4E if ctrl => self.act(Do::NewWindow),
            0x48 if ctrl => self.act(Do::Hidden),
            0x4C if ctrl => self.address(),
            0x46 | 0x45 if ctrl => { let f = self.here().v.filter.clone(); self.edit = Some((Field::Search, Edit::new(&f))) }
            VK_TAB if ctrl => { let n = self.tabs.len(); self.pick_tab(if shift { (self.tab + n - 1) % n } else { (self.tab + 1) % n }) }
            0x31..=0x38 if ctrl => self.pick_tab((vk - 0x31) as usize),
            0x39 if ctrl => self.pick_tab(self.tabs.len() - 1),
            VK_F2 => self.act(Do::Rename),
            VK_F3 => { let f = self.here().v.filter.clone(); self.edit = Some((Field::Search, Edit::new(&f))) }
            VK_F4 => self.address(),
            VK_F5 => self.act(Do::Reload),
            VK_F6 | VK_TAB => self.act(Do::Swap),
            VK_DELETE => self.act(if shift { Do::Erase } else { Do::Recycle }),
            VK_BACK => self.step(true),
            VK_RETURN => self.act(if ctrl { Do::OpenTab } else { Do::Open }),
            VK_ESCAPE => if self.note.take().is_none() { if !self.here().v.filter.is_empty() || self.here().v.deep { self.unsearch() } else { self.pane().v.clear_sel() } },
            VK_APPS | VK_F10 => { let v = &self.here().v; let (r, m) = if v.count() > 0 { let r = self.cell(i, v.focus); ((r.x + 40. * self.s, r.y + r.h), self.item_menu()) } else { let a = self.here().area; ((a.x + 40., a.y + 20.), self.blank_menu()) }; self.mouse = (-1., -1.); self.pop(m, r.0, r.1) }
            VK_SPACE => if ctrl { let v = &mut self.pane().v; let f = v.focus; v.toggle(f) } else if self.typed.0.is_empty() { let v = &mut self.pane().v; let f = v.focus; v.only(f) },
            VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT => {
                let (c, n) = (self.cols(i) as isize, self.here().v.order.len() as isize);
                if n == 0 { return }
                let page = { let p = self.here(); (p.area.h / self.spot(i, 0).h).floor().max(1.) as isize * c };
                let v = &mut self.pane().v;
                let f = v.focus as isize;
                let none = v.count() == 0 && f == 0;
                let to = match vk { VK_UP => f - c, VK_DOWN if none && !ctrl => 0, VK_DOWN => if f + c >= n && f / c < (n - 1) / c { n - 1 } else { f + c }, VK_LEFT => f - 1, VK_RIGHT => f + 1, VK_HOME => 0, VK_END => n - 1, VK_PRIOR => (f - page).max(f % c), _ => (f + page).min(n - 1) };
                // Beyond the first or last row nothing moves.
                if to < 0 || to >= n || (c == 1 && matches!(vk, VK_LEFT | VK_RIGHT)) { return }
                if shift { v.span(to as usize, false) } else if ctrl { v.focus = to as usize } else { v.only(to as usize) }
                if ctrl { self.typed.1 = Some(Instant::now()) }
                self.pane().v.reveal = true;
            }
            _ => {}
        }
    }
    fn char(&mut self, c: u16) {
        // Emoji and rare letters arrive in two halves.
        let c = if (0xD800..0xDC00).contains(&c) { self.high = c; return } else if (0xDC00..0xE000).contains(&c) { char::decode_utf16([self.high, c]).next().and_then(|r| r.ok()) } else { char::from_u32(c as u32) };
        let Some(c) = c.filter(|c| *c as u32 >= 32 && *c as u32 != 127) else { return };
        if let Some((_, e)) = &mut self.edit { e.insert(&c.to_string()); return self.edited() }
        if key(VK_CONTROL) && !key(VK_MENU) { return }
        // Typing in the list jumps to the name.
        if self.typed.1.is_none_or(|t| t.elapsed() > Duration::from_millis(900)) { self.typed.0.clear() }
        if c == ' ' && self.typed.0.is_empty() { return }
        self.typed.0.push(c);
        self.typed.1 = Some(Instant::now());
        let one = self.typed.0.chars().all(|x| x == c);
        let k = self.tabs[self.tab].at;
        let v = &mut self.tabs[self.tab].panes[k].v;
        // The same letter again walks through everything that starts with it.
        let to = v.typed(&self.typed.0, false).or_else(|| if one { v.typed(&c.to_string(), true) } else { None });
        if let Some(p) = to { v.only(p); v.reveal = true }
        self.dirty = true;
    }

    /// Where a drag above the window would land, and whether it moves or copies.
    fn drag_over(&mut self, at: Option<(i32, i32)>, files: &[String], keys: u32) -> Option<(String, u32)> {
        let was = self.drop.take();
        let r = at.and_then(|(x, y)| {
            let mut p = POINT { x, y };
            unsafe { ScreenToClient(self.h as _, &mut p); }
            let a = self.hit(p.x as f32, p.y as f32)?;
            self.mouse = (p.x as f32, p.y as f32);
            // Resting on a tab opens it. Lists scroll near their edges.
            if let Act::Tab(i) | Act::TabX(i) = a {
                match self.spring { Some((b, t)) if b == a => if t.elapsed() > Duration::from_millis(550) { self.spring = None; self.pick_tab(i) }, _ => self.spring = Some((a, Instant::now())) }
                return None;
            }
            self.spring = None;
            let (a, dir) = match a {
                Act::Row(i, pos) => {
                    let q = &self.tabs[self.tab].panes[i];
                    let z = 26. * self.s;
                    let d = if (p.y as f32) < q.area.y + z { -14. } else if p.y as f32 > q.area.y + q.area.h - z { 14. } else { 0. } * self.s;
                    let e = q.v.at(pos)?;
                    let full = q.v.full(e);
                    let r = if e.is_dir() && !files.iter().any(|f| same(f, &full)) { (a, full) } else if q.v.deep { return None } else { (Act::Blank(i), q.v.path.clone()) };
                    if d != 0. { self.wheel_to(i, d) }
                    r
                }
                Act::Blank(i) => { let v = &self.tabs[self.tab].panes[i].v; if v.deep { return None } (a, v.path.clone()) }
                Act::Side(n) => (a, self.side.get(n)?.1.clone()),
                Act::Crumb(n) => (a, self.crumbs.get(n)?.clone()),
                _ => return None,
            };
            if crate::zipdir::maybe(&dir) && crate::zipdir::locate(&dir).is_some() { return None }
            if dir.is_empty() || dir.starts_with("shell:") || files.iter().any(|f| within(&dir, f)) { return None }
            // Windows' own rule: move on the same drive, copy to another. Ctrl copies, Shift moves.
            let effect = if keys & 8 != 0 { fshell::COPY } else if keys & 4 != 0 || files.first().is_some_and(|f| volume(f) == volume(&dir)) { fshell::MOVE } else { fshell::COPY };
            if effect == fshell::MOVE && !files.is_empty() && files.iter().all(|f| same(&parent(f), &dir)) { return None }
            self.drop = Some((a, dir.clone()));
            Some((dir, effect))
        });
        if self.drop != was { self.dirty = true }
        r
    }

    fn menu_event(&mut self, e: Ev) {
        let Some(m) = &mut self.menu else { return };
        let (_, y) = e.xy();
        let mut run = None;
        match e.msg {
            WM_MOUSEMOVE => { let h = m.at(y); let h = if h >= 0 && matches!(m.items[h as usize].cmd, Cmd::None) { -1 } else { h }; if h != m.hover { m.hover = h; m.draw(&self.cfg) } }
            WM_MOUSELEAVE => { m.hover = -1; m.draw(&self.cfg) }
            WM_LBUTTONUP | WM_RBUTTONUP => run = m.items.get(m.at(y).max(0) as usize).filter(|_| m.at(y) >= 0).map(|i| i.cmd.clone()),
            WM_KEYDOWN => match e.wp as u16 {
                VK_UP => { m.arrow(-1); m.draw(&self.cfg) }
                VK_DOWN => { m.arrow(1); m.draw(&self.cfg) }
                VK_RETURN => run = m.items.get(m.hover.max(0) as usize).filter(|_| m.hover >= 0).map(|i| i.cmd.clone()),
                VK_ESCAPE => return self.unmenu(true),
                _ => {}
            },
            WM_ACTIVATE if e.wp & 0xffff == 0 => return self.unmenu(false),
            _ => {}
        }
        if let Some(Cmd::Files(d)) = run { self.unmenu(true); self.act(d) }
    }
    fn unmenu(&mut self, back: bool) { self.menu = None; self.dirty = true; if back { unsafe { SetForegroundWindow(self.h as _); } } }

    fn event(&mut self, e: Ev) {
        if e.h != self.h { if self.menu.as_ref().is_some_and(|m| m.layer.h == e.h) { self.menu_event(e) } return }
        let (x, y) = e.xy();
        match e.msg {
            M_FILES => while let Ok(m) = self.rx.try_recv() { self.message(m) },
            WM_PAINT => self.blit(),
            WM_SIZE => {
                self.max = e.wp == SIZE_MAXIMIZED as usize;
                let (w, h) = ((e.lp & 0xffff) as i32, (e.lp >> 16 & 0xffff) as i32);
                if w > 0 && h > 0 && e.wp != SIZE_MINIMIZED as usize && (w, h) != (self.cv.w, self.cv.h) { self.cv = Canvas::new(w, h) }
                self.dirty = true;
            }
            WM_DPICHANGED => { self.s = (e.wp & 0xffff) as f32 / 96.; set_min_size((560. * self.s) as i32, (340. * self.s) as i32); drop_text_cache(); self.dirty = true }
            WM_ACTIVATE => {
                self.active = e.wp & 0xffff != 0 || self.menu.is_some();
                self.dirty = true;
                // Drives that cannot be watched are looked at again when the person comes back.
                if e.wp & 0xffff != 0 { for i in 0..self.tabs.get(self.tab).map_or(0, |t| t.panes.len()) { let p = &self.tabs[self.tab].panes[i]; if (p.v.path.is_empty() || matches!(p.v.state, State::Failed(_)) || fshell::removable(&p.v.path)) && !p.busy && !p.v.deep { self.load(i, false) } } }
                else if self.press.is_none() { self.mouse = (-1., -1.) }
            }
            WM_MOUSEMOVE => self.moved(x, y, e.wp & 1 != 0),
            WM_MOUSELEAVE => { self.mouse = (-1., -1.); self.dirty = true }
            WM_LBUTTONDOWN => { self.mouse = (x, y); if self.menu.is_some() { return self.unmenu(true) } unsafe { SetCapture(self.h as _); } self.down(x, y) }
            WM_LBUTTONUP => { unsafe { ReleaseCapture(); } self.up_at(x, y) }
            WM_CAPTURECHANGED => { self.band = None; self.dirty = true }
            WM_RBUTTONUP => { self.mouse = (x, y); self.context(x, y) }
            WM_MBUTTONUP => match self.hit(x, y) {
                Some(Act::Tab(i) | Act::TabX(i)) => self.close_tab(i),
                Some(Act::Row(i, pos)) => { self.focus_pane(i); let v = &mut self.pane().v; if v.at(pos).is_some_and(|e| v.enters(e)) { v.only(pos); self.opened(true) } }
                Some(Act::Side(n)) => if self.side.get(n).is_some_and(|s| !s.1.starts_with("shell:")) { self.act(Do::Side(n, true)) },
                Some(Act::Crumb(n)) => if let Some(p) = self.crumbs.get(n).cloned() { self.add_tab(&p) },
                _ => {}
            },
            WM_XBUTTONDOWN => self.step(e.wp >> 16 & 0xffff == 1),
            WM_MOUSEWHEEL => {
                let mut p = POINT { x: x as i32, y: y as i32 };
                unsafe { ScreenToClient(self.h as _, &mut p); }
                let (px, py) = (p.x as f32, p.y as f32);
                if e.wp & 8 != 0 {
                    // Ctrl and the wheel change the size of icons, or of rows in the list.
                    let grid = self.here().v.grid;
                    let k = if grid { K::FilesIcon } else { K::FilesRow };
                    let v = (self.cfg.get(k) + (e.wheel() * if grid { 16. } else { 2. }) as i32).clamp(if grid { 48 } else { 22 }, if grid { 256 } else { 48 });
                    self.set(k, v);
                } else if let Some(i) = (0..self.tabs[self.tab].panes.len()).find(|i| { let a = self.tabs[self.tab].panes[*i].area; px >= a.x && px < a.x + a.w && py >= a.y - 60. * self.s }) {
                    let step = if self.tabs[self.tab].panes[i].v.grid { self.grid_cell(false).1 * 0.8 } else { self.row_h().max(26. * self.s) * 3. };
                    self.wheel_to(i, -e.wheel() * step);
                } else if py < 42. * self.s { let n = self.tabs.len(); let t = if e.wheel() > 0. { self.tab.saturating_sub(1) } else { (self.tab + 1).min(n - 1) }; self.pick_tab(t) }
            }
            WM_KEYDOWN => { if self.menu.is_some() { return self.menu_event(e) } self.keyed(e.wp as u16) }
            WM_CHAR => self.char(e.wp as u16),
            WM_TIMER => self.tick(),
            WM_COPYDATA => {
                let v = INBOX.with(|b| std::mem::take(&mut *b.borrow_mut()));
                if std::mem::take(&mut self.leaving) || unsafe { IsWindowVisible(self.h as _) } == 0 { unsafe { ShowWindow(self.h as _, SW_SHOW); } }
                for p in v { let p = asked(&p); if !p.is_empty() { self.bring(&p) } }
            }
            WM_DEVICECHANGE => fshell::drives(self.port.clone()),
            WM_SETTINGCHANGE => self.look(),
            M_RELOAD => self.look(),
            WM_ENDSESSION if e.wp != 0 => self.save(),
            WM_CLOSE => self.shut(),
            _ => {}
        }
        self.tick_on();
    }

    /// A slow timer runs only while something is due.
    fn end(&mut self) {
        unsafe { DestroyWindow(self.h as _); PostQuitMessage(0); }
        // Asked to open something in the very moment it closed: a new window does that.
        for p in INBOX.with(|b| std::mem::take(&mut *b.borrow_mut())) { start(&[], &p) }
    }
    fn tick_on(&mut self) {
        let need = self.leaving || self.note.is_some() || self.typed.1.is_some() || self.tabs.get(self.tab).is_some_and(|t| t.panes.iter().any(|p| p.due.is_some() || p.busy));
        if need != self.timer { self.timer = need; unsafe { if need { SetTimer(self.h as _, 1, 50, None); } else { KillTimer(self.h as _, 1); } } }
    }
    fn tick(&mut self) {
        if self.leaving { if WORKING.load(SeqCst) == 0 { self.end() } return }
        let now = Instant::now();
        if self.note.as_ref().is_some_and(|n| n.1.elapsed() > Duration::from_secs(if n.2 { 10 } else { 6 })) { self.note = None; self.dirty = true }
        if self.typed.1.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) { self.typed = (String::new(), None); self.dirty = true }
        for i in 0..self.tabs[self.tab].panes.len() {
            let p = &self.tabs[self.tab].panes[i];
            if p.busy { self.dirty = true }
            if p.due.is_some_and(|d| d <= now) && self.press.is_none() && self.band.is_none() { self.load(i, false) }
        }
    }
    fn moving(&self) -> bool { !self.leaving && (self.dirty || self.band.is_some() || self.menu.as_ref().is_some_and(|m| m.rev.t < 1.) || self.tabs.get(self.tab).is_some_and(|t| t.panes.iter().any(|p| p.v.scroll != p.v.scroll_to))) }
    fn frame(&mut self, dt: f32) {
        if let Some(m) = &mut self.menu { if m.rev.step(dt) { m.draw(&self.cfg) } }
        for p in &mut self.tabs[self.tab].panes { if approach(&mut p.v.scroll, p.v.scroll_to, 22., dt) { self.dirty = true; if (p.v.scroll - p.v.scroll_to).abs() < 0.4 { p.v.scroll = p.v.scroll_to } } }
        // The rubber band pulls the list along at its edges.
        if let Some(i) = self.band.as_ref().map(|b| b.0) {
            let a = self.tabs[self.tab].panes[i].area;
            let d = if self.mouse.1 < a.y { self.mouse.1 - a.y } else if self.mouse.1 > a.y + a.h { self.mouse.1 - a.y - a.h } else { 0. };
            if d != 0. { self.wheel_to(i, d * 8. * dt); let v = &mut self.tabs[self.tab].panes[i].v; v.scroll = v.scroll_to; self.banded() }
        }
        if self.dirty { self.draw(); self.blit() }
    }
}

/// Splits a long name over two lines, at a space where there is one.
fn wrap(n: &str, fits: impl Fn(&str) -> bool) -> (String, String) {
    if fits(n) { return (n.into(), String::new()) }
    let ends: Vec<usize> = n.char_indices().map(|c| c.0).chain([n.len()]).collect();
    let (mut lo, mut hi) = (1, ends.len() - 1);
    while lo < hi { let m = (lo + hi).div_ceil(2); if fits(&n[..ends[m]]) { lo = m } else { hi = m - 1 } }
    let cut = ends[lo];
    let at = n[..cut].rfind([' ', '-', '_']).map(|i| i + 1).filter(|i| *i * 2 > cut).unwrap_or(cut);
    (n[..at].trim_end().into(), n[at..].trim_start().into())
}
fn explorer() -> String { format!("{}\\explorer.exe", std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())) }
fn shell_in(file: &str, args: &str, dir: &str) -> bool {
    unsafe {
        let (f, a, d) = (wide(file), wide(args), wide(dir));
        windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), f.as_ptr(), a.as_ptr(), if dir.is_empty() { std::ptr::null() } else { d.as_ptr() }, SW_SHOWNORMAL) as usize > 32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_names_wrap() {
        let f = |t: &str| t.chars().count() <= 10;
        assert_eq!(wrap("short", f), ("short".into(), "".into()));
        assert_eq!(wrap("holiday photos 2024", f), ("holiday".into(), "photos 2024".into()));
        assert_eq!(wrap("żółtażabażółtażaba", f), ("żółtażabaż".into(), "ółtażaba".into()));
    }
    #[test]
    fn drives_and_shares_are_told_apart() { assert!(volume("C:\\a") == volume("c:\\b\\d") && volume("C:\\a") != volume("D:\\a") && volume("\\\\n\\a\\x") == volume("\\\\N\\A") && volume("\\\\n\\a") != volume("\\\\n\\b")) }
}

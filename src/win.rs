//! Win32 plumbing: prelude, event queue, layered windows, frame-paced message loop and small helpers.
pub use windows_sys::core::BOOL;
pub use windows_sys::Win32::Foundation::*;
pub use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
pub use windows_sys::Win32::Graphics::Dwm::*;
pub use windows_sys::Win32::Graphics::Gdi::*;
pub use windows_sys::Win32::System::LibraryLoader::*;
pub use windows_sys::Win32::System::Registry::*;
pub use windows_sys::Win32::System::Threading::*;
pub use windows_sys::Win32::UI::Accessibility::*;
pub use windows_sys::Win32::UI::HiDpi::*;
pub use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
pub use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::canvas::Canvas;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ptr::{null, null_mut};
use std::time::Instant;

/// Window handles are kept as plain integers so they can be hashed, sent and stored freely.
pub type H = isize;

/// Test builds use their own window names, so they can run next to an installed copy without touching it.
const TEST: bool = cfg!(feature = "test-input");
pub const BAR: &str = if TEST { "PlumeTestBar" } else { "PlumeBar" };
pub const SETTINGS: &str = if TEST { "PlumeTestSettings" } else { "PlumeSettings" };
pub const ICON: &str = if TEST { "PlumeTestIcon" } else { "PlumeIcon" };
pub const FILES: &str = if TEST { "PlumeTestFiles" } else { "PlumeFiles" };
pub const TRAY: &str = if TEST { "PlumeTestTray" } else { "Shell_TrayWnd" };

pub const M_RELOAD: u32 = WM_APP + 1;
pub const M_DEMO: u32 = WM_APP + 2;
pub const M_QUIT: u32 = WM_APP + 3;
pub const M_APPBAR: u32 = WM_APP + 4;
pub const M_WINKEY: u32 = WM_APP + 5;
pub const M_WINEVENT: u32 = WM_APP + 6;
pub const M_TRAY: u32 = WM_APP + 7;
pub const M_APPS: u32 = WM_APP + 8;
pub const M_START: u32 = WM_APP + 9;
pub const M_ALIGN: u32 = WM_APP + 10;
pub const M_WIDGET: u32 = WM_APP + 11;
pub const M_PINS: u32 = WM_APP + 12;
pub const M_UPDATE: u32 = WM_APP + 13;
/// The file explorer has answers waiting from its background threads.
pub const M_FILES: u32 = WM_APP + 14;

#[derive(Clone, Copy, Debug)]
pub struct Ev { pub h: H, pub msg: u32, pub wp: usize, pub lp: isize }
impl Ev {
    pub fn xy(&self) -> (f32, f32) { ((self.lp & 0xffff) as i16 as f32, ((self.lp >> 16) & 0xffff) as i16 as f32) }
    pub fn wheel(&self) -> f32 { ((self.wp >> 16) & 0xffff) as i16 as f32 / 120. }
}

thread_local! {
    static Q: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static MIN_SIZE: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
}

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
pub fn unwide(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]) }

/// Queues an event and wakes the loop. Safe from callbacks that run inside GetMessage.
pub fn push(e: Ev) {
    Q.with(|q| q.borrow_mut().push_back(e));
    unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_NULL, 0, 0); }
}

/// The oldest waiting event, for windows that also work inside Windows' own loops, such as while being resized.
pub fn next() -> Option<Ev> { Q.with(|q| q.borrow_mut().pop_front()) }

/// Window procedures only record events. App state is touched from the main loop alone, so there is no re-entrancy.
pub unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let e = Ev { h: h as H, msg: m, wp: w, lp: l };
    match m {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            BeginPaint(h, &mut ps);
            EndPaint(h, &ps);
            push(e);
            return 0;
        }
        WM_MOUSEACTIVATE if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0 => return MA_NOACTIVATE as _,
        WM_GETMINMAXINFO => {
            let (mw, mh) = MIN_SIZE.with(|m| m.get());
            if mw > 0 { (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: mw, y: mh } }
            return 0;
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            if !cfg!(feature = "test-input") { TrackMouseEvent(&mut t); }
            Q.with(|q| q.borrow_mut().push_back(e));
            return 0;
        }
        WM_CLOSE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MOUSEWHEEL
        | WM_KEYDOWN | WM_CHAR | WM_TIMER | WM_DROPFILES | WM_CAPTURECHANGED | M_RELOAD..=M_FILES => {
            push(e);
            return 0;
        }
        WM_ACTIVATE | WM_SIZE | WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_ENDSESSION | WM_DPICHANGED | WM_DESTROY => push(e),
        WM_QUERYENDSESSION => return 1,
        m if m >= 0xC000 => push(e),
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

pub unsafe extern "system" fn win_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != 0 || child != 0 || h.is_null() { return }
    push(Ev { h: h as H, msg: M_WINEVENT, wp: ev as usize, lp: 0 });
}

pub fn hinst() -> HINSTANCE { unsafe { GetModuleHandleW(null()) } }
pub fn register(class: &str, proc: WNDPROC) {
    unsafe {
        let n = wide(class);
        let mut c: WNDCLASSW = std::mem::zeroed();
        c.lpfnWndProc = proc;
        c.hInstance = hinst();
        c.lpszClassName = n.as_ptr();
        c.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassW(&c);
    }
}
pub fn create(class: &str, title: &str, ex: u32, style: u32, r: [i32; 4]) -> H {
    unsafe { CreateWindowExW(ex, wide(class).as_ptr(), wide(title).as_ptr(), style, r[0], r[1], r[2], r[3], null_mut(), null_mut(), hinst(), null()) as H }
}
pub fn set_min_size(w: i32, h: i32) { MIN_SIZE.with(|m| m.set((w, h))) }

pub trait Handler {
    fn event(&mut self, e: Ev);
    fn busy(&self) -> bool;
    fn frame(&mut self, dt: f32);
    fn fps(&self) -> f32;
}

/// Sleeps in GetMessage while idle, so an untouched bar uses no CPU. Runs at the frame limit only while animating.
pub fn run(app: &mut dyn Handler) {
    unsafe {
        let timer = CreateWaitableTimerExW(null(), null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS);
        let mut last = Instant::now();
        let mut was_busy = false;
        let mut m: MSG = std::mem::zeroed();
        loop {
            let drain = |app: &mut dyn Handler| while let Some(e) = Q.with(|q| q.borrow_mut().pop_front()) { app.event(e) };
            drain(app);
            if app.busy() {
                let step = 1. / app.fps().max(10.);
                let el = last.elapsed().as_secs_f32();
                if !was_busy || el >= step * 0.95 {
                    let dt = if was_busy { el.min(0.05) } else { step };
                    last = Instant::now();
                    was_busy = true;
                    app.frame(dt);
                } else {
                    let due = -(((step - el) * 1e7) as i64).max(1);
                    SetWaitableTimer(timer, &due, 0, None, null(), 0);
                    MsgWaitForMultipleObjectsEx(1, &timer, 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                }
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if m.message == WM_QUIT { return }
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            } else {
                was_busy = false;
                if GetMessageW(&mut m, null_mut(), 0, 0) <= 0 { return }
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}

/// A per-pixel-alpha window with its own canvas.
pub struct Layer { pub h: H, pub cv: Canvas, pub x: i32, pub y: i32 }
impl Layer {
    pub fn new(class: &str, ex: u32, x: i32, y: i32, w: i32, h: i32) -> Layer {
        let hw = create(class, "Plume", WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | ex, WS_POPUP, [x, y, w, h]);
        Layer { h: hw, cv: Canvas::new(w, h), x, y }
    }
    pub fn present(&self, dx: i32, dy: i32, alpha: f32) {
        unsafe {
            let (p, s, z) = (POINT { x: self.x + dx, y: self.y + dy }, SIZE { cx: self.cv.w, cy: self.cv.h }, POINT { x: 0, y: 0 });
            let b = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: (alpha.clamp(0., 1.) * 255.) as u8, AlphaFormat: 1 };
            UpdateLayeredWindow(self.h as _, null_mut(), &p, &s, self.cv.dc, &z, 0, &b, ULW_ALPHA);
        }
    }
    pub fn show(&self) { unsafe { ShowWindow(self.h as _, SW_SHOWNOACTIVATE); } }
}
impl Drop for Layer { fn drop(&mut self) { unsafe { DestroyWindow(self.h as _); } } }

pub fn work_area(at: H) -> (RECT, RECT, f32) {
    unsafe { mon_info(MonitorFromWindow(at as _, MONITOR_DEFAULTTOPRIMARY)) }
}
pub unsafe fn mon_info(m: HMONITOR) -> (RECT, RECT, f32) {
    let mut i: MONITORINFO = std::mem::zeroed();
    i.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(m, &mut i);
    let (mut dx, mut dy) = (96, 96);
    GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    (i.rcMonitor, i.rcWork, dx as f32 / 96.)
}
pub fn monitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL { (*(l as *mut Vec<HMONITOR>)).push(m); 1 }
    let mut v: Vec<HMONITOR> = vec![];
    unsafe {
        EnumDisplayMonitors(null_mut(), null(), Some(cb), &mut v as *mut _ as LPARAM);
        v.sort_by_key(|m| { let r = mon_info(*m).0; (r.left != 0 || r.top != 0) as i32 });
    }
    v
}

pub fn cursor() -> (i32, i32) { unsafe { let mut p = POINT { x: 0, y: 0 }; GetCursorPos(&mut p); (p.x, p.y) } }
pub fn win_rect(h: H) -> RECT { unsafe { let mut r = std::mem::zeroed(); GetWindowRect(h as _, &mut r); r } }

/// Sends a shortcut such as Win+A so Windows opens its own flyout.
pub fn send_keys(keys: &[u16]) {
    unsafe {
        let mk = |k: u16, up: bool| { let mut i: INPUT = std::mem::zeroed(); i.r#type = INPUT_KEYBOARD; i.Anonymous.ki.wVk = k; i.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 }; i };
        let v: Vec<INPUT> = keys.iter().map(|k| mk(*k, false)).chain(keys.iter().rev().map(|k| mk(*k, true))).collect();
        SendInput(v.len() as u32, v.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

/// Memory in use right now, in bytes: everything resident, and the part that belongs to Plume alone.
pub fn memory() -> (usize, usize) {
    unsafe {
        let mut m: windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        let n = std::mem::size_of_val(&m) as u32;
        windows_sys::Win32::System::ProcessStatus::K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as _, n);
        (m.WorkingSetSize, m.PrivateUsage)
    }
}
/// Gives back memory that is not needed right now. Windows loads a page again when something asks for it.
pub fn trim() {
    crate::canvas::drop_text_cache();
    unsafe {
        let heap = windows_sys::Win32::System::Memory::GetProcessHeap();
        windows_sys::Win32::System::Memory::HeapCompact(heap, 0);
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn launch(file: &str, args: &str) -> bool {
    unsafe {
        let (f, a, op) = (wide(file), wide(args), wide("open"));
        let d = std::path::Path::new(file).parent().filter(|_| file.contains(":\\")).map(|p| wide(&p.to_string_lossy()));
        windows_sys::Win32::UI::Shell::ShellExecuteW(null_mut(), op.as_ptr(), f.as_ptr(), if args.is_empty() { null() } else { a.as_ptr() }, d.as_ref().map_or(null(), |d| d.as_ptr()), SW_SHOWNORMAL) as usize > 32
    }
}

pub fn reg_get(path: &str, name: &str) -> Option<u32> {
    unsafe {
        let (mut v, mut n) = (0u32, 4u32);
        (RegGetValueW(HKEY_CURRENT_USER, wide(path).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_DWORD, null_mut(), &mut v as *mut _ as _, &mut n) == 0).then_some(v)
    }
}
pub fn reg_set(path: &str, name: &str, v: u32) -> bool {
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(path).as_ptr(), wide(name).as_ptr(), REG_DWORD, &v as *const _ as _, 4) == 0 }
}

pub fn reg_str(path: &str, name: &str, v: &str) {
    let v = wide(v);
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(path).as_ptr(), wide(name).as_ptr(), REG_SZ, v.as_ptr() as _, v.len() as u32 * 2); }
}
pub fn reg_get_str(path: &str, name: &str) -> Option<String> {
    let (mut b, mut n) = ([0u16; 1024], 2048u32);
    unsafe { (RegGetValueW(HKEY_CURRENT_USER, wide(path).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, null_mut(), b.as_mut_ptr() as _, &mut n) == 0).then(|| unwide(&b)) }
}

pub fn log(s: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::settings::dir().join("plume.log")) { let _ = writeln!(f, "{s}"); }
}

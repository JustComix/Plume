//! Window discovery and control, per-window DWM styling, and hiding/restoring the Windows taskbar.
use crate::canvas::Image;
use crate::settings::{dir, Cfg, K};
use crate::win::*;
use std::collections::HashMap;
use std::ptr::null_mut;
use windows_sys::Win32::UI::Shell::*;

pub struct Win { pub h: H, pub app: String, pub title: String }

pub fn title(h: H) -> String {
    unsafe { let mut b = [0u16; 256]; let n = GetWindowTextW(h as _, b.as_mut_ptr(), 256); String::from_utf16_lossy(&b[..n.max(0) as usize]) }
}
pub fn class(h: H) -> String {
    unsafe { let mut b = [0u16; 128]; let n = GetClassNameW(h as _, b.as_mut_ptr(), 128); String::from_utf16_lossy(&b[..n.max(0) as usize]) }
}
pub fn pid(h: H) -> u32 { unsafe { let mut p = 0; GetWindowThreadProcessId(h as _, &mut p); p } }
pub fn exe(h: H) -> String {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid(h));
        if p.is_null() { return String::new() }
        let (mut b, mut n) = ([0u16; 600], 600u32);
        let ok = QueryFullProcessImageNameW(p, 0, b.as_mut_ptr(), &mut n);
        CloseHandle(p);
        if ok == 0 { String::new() } else { String::from_utf16_lossy(&b[..n as usize]) }
    }
}

/// Windows covers a frozen app's window with a stand-in of its own. This finds the app's real window.
fn real(h: H) -> H {
    if class(h) != "Ghost" { return h }
    unsafe {
        let f = GetProcAddress(GetModuleHandleW(wide("user32.dll").as_ptr()), c"HungWindowFromGhostWindow".as_ptr() as _);
        let Some(f) = f else { return h };
        let f: extern "system" fn(HWND) -> HWND = std::mem::transmute(f);
        match f(h as _) as H { 0 => h, r => r }
    }
}

/// The process to end for a window, or None when ending it would take down more than that app.
pub fn owner(h: H) -> Option<u32> {
    let h = real(h);
    let (mut p, me) = (pid(h), std::process::id());
    if exe(h).to_lowercase().ends_with("\\applicationframehost.exe") {
        // One process frames every Store app, and the app itself owns a window inside the frame.
        unsafe extern "system" fn cb(c: HWND, l: LPARAM) -> BOOL { let q = &mut *(l as *mut (u32, u32)); let p = pid(c as H); if p != 0 && p != q.0 { q.1 = p; return 0 } 1 }
        let mut q = (p, 0u32);
        unsafe { EnumChildWindows(h as _, Some(cb), &mut q as *mut _ as LPARAM); }
        p = q.1;
    }
    // Folder windows belong to Explorer, which also runs the desktop.
    let shell = exe(h).to_lowercase().ends_with("\\explorer.exe") || p == pid(unsafe { GetShellWindow() } as H);
    (p != 0 && p != me && !shell).then_some(p)
}

/// Ends the apps behind these windows at once, without asking them to save.
pub fn end_task(wins: &[H]) {
    let mut ps: Vec<u32> = wins.iter().filter_map(|h| owner(*h)).collect();
    ps.sort(); ps.dedup();
    ps.retain(|p| unsafe {
        let o = OpenProcess(PROCESS_TERMINATE, 0, *p);
        if o.is_null() { return GetLastError() == ERROR_ACCESS_DENIED }
        let ok = TerminateProcess(o, 1);
        CloseHandle(o);
        ok == 0
    });
    if ps.is_empty() { return }
    // Apps running as administrator need Windows' own permission prompt.
    let args = ps.iter().fold(String::from("/F"), |a, p| format!("{a} /PID {p}"));
    std::thread::spawn(move || unsafe {
        let tk = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()) + "\\System32\\taskkill.exe";
        ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide(&tk).as_ptr(), wide(&args).as_ptr(), std::ptr::null(), SW_HIDE);
    });
}

fn is_app_window(h: H) -> bool {
    unsafe {
        if IsWindowVisible(h as _) == 0 { return false }
        let ex = GetWindowLongPtrW(h as _, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW != 0 || (ex & WS_EX_NOACTIVATE != 0 && ex & WS_EX_APPWINDOW == 0) { return false }
        if !GetWindow(h as _, GW_OWNER).is_null() && ex & WS_EX_APPWINDOW == 0 { return false }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(h as _, DWMWA_CLOAKED as u32, &mut cloaked as *mut _ as _, 4);
        cloaked == 0 && GetWindowTextLengthW(h as _) > 0
    }
}

/// Top-level app windows. `cache` avoids opening processes again for windows already seen.
pub fn list(cache: &mut HashMap<H, String>) -> Vec<Win> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL { (*(l as *mut Vec<H>)).push(h as H); 1 }
    let mut all: Vec<H> = vec![];
    unsafe { EnumWindows(Some(cb), &mut all as *mut _ as LPARAM); }
    cache.retain(|h, _| all.contains(h));
    let mut v = vec![];
    for h in all {
        if !is_app_window(h) { continue }
        let app = cache.entry(h).or_insert_with(|| {
            if matches!(class(h).as_str(), "Progman" | "WorkerW" | "Windows.UI.Core.CoreWindow") { return String::new() }
            let e = exe(real(h));
            if e.to_lowercase().ends_with("applicationframehost.exe") {
                return crate::com::aumid(h).map(|a| format!("shell:AppsFolder\\{a}")).unwrap_or_default();
            }
            e
        }).clone();
        if !app.is_empty() { v.push(Win { h, app, title: title(h) }) }
    }
    v
}

pub fn window_icon(h: H, size: i32) -> Option<Image> {
    unsafe {
        for t in [ICON_BIG, ICON_SMALL2] {
            let mut r = 0usize;
            SendMessageTimeoutW(h as _, WM_GETICON, t as usize, 0, SMTO_ABORTIFHUNG, 80, &mut r);
            if r != 0 { return Image::from_hicon(r as _, size) }
        }
        Image::from_hicon(GetClassLongPtrW(h as _, GCLP_HICON) as _, size)
    }
}

pub fn activate(h: H) {
    unsafe {
        if IsIconic(h as _) != 0 { ShowWindowAsync(h as _, SW_RESTORE); }
        SetForegroundWindow(h as _);
    }
}
/// Moves the keyboard to one of Plume's own windows. Windows can refuse that while a game is in front, so there are three ways in.
pub fn take_focus(h: H) -> bool {
    // Tests that only look at pictures leave the keyboard with whoever is working at the computer.
    if cfg!(feature = "test-input") && std::env::var_os("PLUME_NOFOCUS").is_some() { return false }
    unsafe {
        let got = || GetForegroundWindow() as H == h;
        SetForegroundWindow(h as _);
        // The program that made the latest input may take the foreground. This key has no meaning to anyone.
        if !got() { send_keys(&[0xE8]); SetForegroundWindow(h as _); }
        if !got() {
            let fg = GetForegroundWindow();
            let (me, it) = (GetCurrentThreadId(), GetWindowThreadProcessId(fg, null_mut()));
            // Sharing input with a program that hangs would hang the bar too.
            if it != 0 && it != me && IsHungAppWindow(fg) == 0 && AttachThreadInput(me, it, 1) != 0 {
                BringWindowToTop(h as _);
                SetForegroundWindow(h as _);
                AttachThreadInput(me, it, 0);
            }
        }
        SetFocus(h as _);
        got()
    }
}
pub fn close(h: H) { unsafe { PostMessageW(h as _, WM_CLOSE, 0, 0); } }

/// Does this one window fill the monitor the way a game, a video or a slide show does?
fn covers(h: H, mon: &RECT) -> bool {
    let r = win_rect(h);
    if r.left > mon.left || r.top > mon.top || r.right < mon.right || r.bottom < mon.bottom { return false }
    unsafe {
        if IsWindowVisible(h as _) == 0 || IsIconic(h as _) != 0 { return false }
        let framed = GetWindowLongPtrW(h as _, GWL_STYLE) as u32 & (WS_CAPTION | WS_THICKFRAME);
        // A maximized window fills the screen too when nothing is reserved for the bar, but it keeps its frame.
        // Store apps keep the frame in full screen as well. Theirs then matches the screen exactly instead of hanging over its edges.
        if IsZoomed(h as _) != 0 && (framed & WS_CAPTION == WS_CAPTION || framed & WS_THICKFRAME != 0) {
            return class(h) == "ApplicationFrameWindow" && (r.left, r.top, r.right, r.bottom) == (mon.left, mon.top, mon.right, mon.bottom)
        }
    }
    true
}
fn cloaked(h: H) -> bool {
    let mut c = 0u32;
    unsafe { DwmGetWindowAttribute(h as _, DWMWA_CLOAKED as u32, &mut c as *mut _ as _, 4); }
    c != 0
}
/// Overlays, tooltips and the like. They float over a game without replacing it.
fn floats(h: H) -> bool { unsafe { GetWindowLongPtrW(h as _, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT) != 0 } }
fn shared(h: H, mon: &RECT) -> i64 {
    let r = win_rect(h);
    (r.right.min(mon.right) - r.left.max(mon.left)).max(0) as i64 * (r.bottom.min(mon.bottom) - r.top.max(mon.top)).max(0) as i64
}

/// Is a full-screen window what the user sees on this monitor? `fg` is the window in use, which may be on another one.
pub fn fullscreen(fg: H, mon: &RECT) -> bool {
    let me = std::process::id();
    let area = (mon.right - mon.left) as i64 * (mon.bottom - mon.top) as i64;
    let desk = |c: &str| matches!(c, "Progman" | "WorkerW");
    if fg != 0 && pid(fg) != me {
        let c = class(fg);
        // Start and Search from Windows, opened over a game: the bar belongs with them.
        if c == "Windows.UI.Core.CoreWindow" { return false }
        if !desk(&c) && c != "XamlExplorerHostIslandWindow" && !cloaked(fg) {
            if covers(fg, mon) { return true }
            // Working in an ordinary window on this monitor always brings the bar back, even with a game still open behind it.
            let r = win_rect(fg);
            if !floats(fg) && shared(fg, mon) * 2 > (r.right - r.left) as i64 * (r.bottom - r.top) as i64 { return false }
        }
    }
    // Otherwise go down from the front to the first window that fills this monitor.
    unsafe {
        let mut h = GetTopWindow(null_mut());
        for _ in 0..2000 {
            if h.is_null() { break }
            let w = h as H;
            if IsWindowVisible(h) != 0 && IsIconic(h) == 0 && pid(w) != me && !floats(w) && shared(w, mon) * 2 > area && !cloaked(w) {
                let c = class(w);
                if !matches!(c.as_str(), "Windows.UI.Core.CoreWindow" | "XamlExplorerHostIslandWindow") { return !desk(&c) && covers(w, mon) }
            }
            h = GetWindow(h, GW_HWNDNEXT);
        }
    }
    false
}

/// Is another app's window lying over ours? Some games and tools put themselves in front of everything and leave the bar buried.
pub fn buried(h: H) -> bool {
    let (me, r) = (std::process::id(), win_rect(h));
    unsafe {
        let mut p = GetWindow(h as _, GW_HWNDPREV);
        for _ in 0..500 {
            if p.is_null() { return false }
            let w = p as H;
            if IsWindowVisible(p) != 0 && pid(w) != me && !floats(w) && shared(w, &r) > 0 && is_app_window(w) { return true }
            p = GetWindow(p, GW_HWNDPREV);
        }
    }
    false
}
pub fn raise(h: H) { unsafe { SetWindowPos(h as _, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } }

// ---- per-window styling through documented DWM attributes ----

pub fn attr(h: H, a: i32, v: u32) -> i32 { unsafe { DwmSetWindowAttribute(h as _, a as u32, &v as *const _ as _, 4) } }

pub fn style_window(h: H, c: &Cfg, active: bool, hue: f32, on: bool) {
    let bgr = |c: u32| (c & 0xff) << 16 | (c & 0xff00) | (c >> 16) & 0xff;
    let border = match (on, c.get(K::WinBorder)) {
        (false, _) | (_, 0) => 0xFFFFFFFF,
        (_, 1) => 0xFFFFFFFE,
        (_, _) if !active => 0xFFFFFFFF,
        (_, 2) => bgr(c.color(K::WinBorderC)),
        _ => bgr(hsv(hue, 0.65, 1.)),
    };
    attr(h, DWMWA_BORDER_COLOR, border);
    attr(h, DWMWA_WINDOW_CORNER_PREFERENCE, if on { c.get(K::Corners) as u32 } else { 0 });
    // Windows' own minimize animation would play on top of ours.
    attr(h, DWMWA_TRANSITIONS_FORCEDISABLED, (on && c.get(K::MinFx) != 0) as u32);
}

pub fn hsv(h: f32, s: f32, v: f32) -> u32 {
    let f = |n: f32| { let k = (n + h.rem_euclid(1.) * 6.) % 6.; ((v - v * s * k.min(4. - k).clamp(0., 1.)) * 255.).round() as u32 };
    0xff000000 | f(5.) << 16 | f(3.) << 8 | f(1.)
}

// ---- the Windows taskbar ----

pub fn native_bars() -> Vec<H> {
    // Lets a test act out a sign-in where the Windows taskbar is not there yet.
    if cfg!(feature = "test-input") && dir().join("noshell").exists() { return vec![] }
    let mut v = vec![];
    for c in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        let mut h: HWND = null_mut();
        loop {
            h = unsafe { FindWindowExW(null_mut(), h, wide(c).as_ptr(), std::ptr::null()) };
            if h.is_null() { break }
            // Plume owns a window with the same class for tray icons.
            if pid(h as H) != std::process::id() { v.push(h as H) }
        }
    }
    v
}
fn bar_state(set: Option<u32>) -> u32 {
    unsafe {
        let mut d: APPBARDATA = std::mem::zeroed();
        d.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        d.hWnd = native_bars().first().copied().unwrap_or(0) as _;
        if let Some(s) = set { d.lParam = s as _; SHAppBarMessage(ABM_SETSTATE, &mut d); s } else { SHAppBarMessage(ABM_GETSTATE, &mut d) as u32 }
    }
}
fn state_file() -> std::path::PathBuf { dir().join("native.state") }

/// Remembers the user's own auto-hide state on disk first, so even a killed process can be undone with `--restore`.
pub fn hide_native() {
    // At sign-in Plume can be up before the Windows taskbar exists. There is no state to remember yet.
    if native_bars().is_empty() { return }
    if !state_file().exists() { let _ = std::fs::write(state_file(), bar_state(None).to_string()); }
    bar_state(Some(ABS_AUTOHIDE));
    rehide_native();
}
pub fn rehide_native() { for h in native_bars() { unsafe { if IsWindowVisible(h as _) != 0 { ShowWindowAsync(h as _, SW_HIDE); } } } }
pub fn restore_native() {
    let Ok(s) = std::fs::read_to_string(state_file()) else { return };
    for h in native_bars() { unsafe { ShowWindowAsync(h as _, SW_SHOWNA); } }
    bar_state(Some(s.trim().parse().unwrap_or(ABS_ALWAYSONTOP)));
    let _ = std::fs::remove_file(state_file());
}

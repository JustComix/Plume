//! Tray icons without injection: Plume owns a top-most window with the tray's class name, so apps send their
//! icon updates here first. Everything is passed on to Explorer, which stays the source of truth.
use crate::canvas::Image;
use crate::win::*;
use crate::wins;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;

#[derive(Clone)]
pub struct Icon { pub id: String, pub exe: String, pub h: H, pub uid: u32, pub guid: [u8; 16], pub cb: u32, pub ver: u32, pub tip: String, pub hidden: bool, pub img: Option<Rc<Image>> }
impl Icon { pub fn key(&self) -> String { format!("tray:{:x}:{}", self.h, self.uid) } }

thread_local! {
    static ICONS: RefCell<Vec<Icon>> = const { RefCell::new(vec![]) };
    static REAL: Cell<H> = const { Cell::new(0) };
    static SIZE: Cell<i32> = const { Cell::new(20) };
    /// Screen position of the tray area, for apps that ask where their icon is.
    pub static SPOT: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
}

pub struct Tray { pub h: H }

impl Tray {
    pub fn new(icon_size: i32) -> Tray {
        SIZE.with(|s| s.set(icon_size));
        REAL.with(|r| r.set(explorer_tray()));
        register(TRAY, Some(proc));
        let h = create(TRAY, "", WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, WS_POPUP, [0, 0, 0, 0]);
        let t = Tray { h };
        t.raise();
        // Asks running apps to add their icons again.
        if !cfg!(feature = "test-input") { unsafe { SendNotifyMessageW(HWND_BROADCAST, taskbar_created(), 0, 0); } }
        t
    }
    /// The tray lookup finds the top-most window of this class, so stay in front of Explorer's.
    pub fn raise(&self) { unsafe { SetWindowPos(self.h as _, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } }
    pub fn lower(&self) { unsafe { for f in [HWND_NOTOPMOST, HWND_BOTTOM] { SetWindowPos(self.h as _, f, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } } }
}
impl Drop for Tray { fn drop(&mut self) { unsafe { DestroyWindow(self.h as _); } } }

pub fn taskbar_created() -> u32 { unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) } }
fn explorer_tray() -> H { if cfg!(feature = "test-input") { 0 } else { wins::native_bars().into_iter().find(|h| wins::class(*h) == TRAY).unwrap_or(0) } }
/// Icons on show. Each gets a name that stays the same between runs: its program, numbered when one has several.
pub fn icons() -> Vec<Icon> {
    ICONS.with(|v| {
        let v = v.borrow();
        let mut seen: Vec<String> = vec![];
        let mut out = vec![];
        for i in v.iter() {
            let stem = std::path::Path::new(&i.exe).file_stem().map_or("app".into(), |s| s.to_string_lossy().to_lowercase()).replace(['|', '\n'], " ");
            let n = seen.iter().filter(|s| **s == stem).count() + 1;
            if !i.hidden && i.img.is_some() { out.push(Icon { id: if n == 1 { stem.clone() } else { format!("{stem}~{n}") }, ..i.clone() }) }
            seen.push(stem);
        }
        out
    })
}
/// Drops icons whose app has gone away without cleaning up.
pub fn prune() -> bool {
    ICONS.with(|i| { let mut i = i.borrow_mut(); let n = i.len(); i.retain(|i| unsafe { IsWindow(i.h as _) } != 0); i.len() != n })
}

fn u32_at(b: &[u8], o: usize) -> u32 { b.get(o..o + 4).map_or(0, |s| u32::from_le_bytes(s.try_into().unwrap())) }
fn str_at(b: &[u8], o: usize, chars: usize) -> String {
    let end = (o + chars * 2).min(b.len());
    let v: Vec<u16> = b.get(o..end).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    unwide(&v)
}

/// The 32-bit NOTIFYICONDATA layout that every app sends, whatever its own bitness.
pub struct Msg { pub op: u32, pub h: H, pub uid: u32, pub flags: u32, pub cb: u32, pub icon: isize, pub tip: String, pub state: u32, pub mask: u32, pub ver: u32, pub guid: [u8; 16] }
pub fn parse(b: &[u8]) -> Option<Msg> {
    if b.len() < 8 + 152 || u32_at(b, 0) != 0x34753423 { return None }
    let n = &b[8..];
    let mut guid = [0u8; 16];
    if let Some(g) = n.get(936..952) { guid.copy_from_slice(g) }
    Some(Msg {
        op: u32_at(b, 4), h: u32_at(n, 4) as i32 as isize, uid: u32_at(n, 8), flags: u32_at(n, 12), cb: u32_at(n, 16),
        icon: u32_at(n, 20) as i32 as isize, tip: str_at(n, 24, 128), state: u32_at(n, 280), mask: u32_at(n, 284), ver: u32_at(n, 800), guid,
    })
}

fn update(m: Msg) -> bool {
    const F_MSG: u32 = 1; const F_ICON: u32 = 2; const F_TIP: u32 = 4; const F_STATE: u32 = 8; const F_GUID: u32 = 32;
    // Explorer's own network, volume and battery icons. Plume draws its own.
    if m.flags & F_GUID != 0 && m.guid[1..4] == [0xae, 0x20, 0x78] { return false }
    ICONS.with(|v| {
        let mut v = v.borrow_mut();
        let same = |i: &Icon| if m.flags & F_GUID != 0 && m.guid != [0; 16] { i.guid == m.guid } else { i.h == m.h && i.uid == m.uid };
        let at = v.iter().position(same);
        match m.op {
            2 => { if let Some(i) = at { v.remove(i); } at.is_some() }
            4 => { if let Some(i) = at { v[i].ver = m.ver } at.is_some() }
            0 | 1 => {
                let i = match at {
                    Some(i) => i,
                    None if m.op == 1 && m.flags & F_ICON == 0 => return false,
                    None => { v.push(Icon { id: String::new(), exe: wins::exe(m.h), h: m.h, uid: m.uid, guid: m.guid, cb: 0, ver: 0, tip: String::new(), hidden: false, img: None }); v.len() - 1 }
                };
                let i = &mut v[i];
                i.h = m.h; i.uid = m.uid;
                if m.flags & F_MSG != 0 { i.cb = m.cb }
                if m.flags & F_TIP != 0 { i.tip = m.tip }
                if m.flags & F_ICON != 0 { i.img = Image::from_hicon(m.icon as _, SIZE.with(|s| s.get())).map(Rc::new) }
                if m.flags & F_STATE != 0 && m.mask & 1 != 0 { i.hidden = m.state & 1 != 0 }
                true
            }
            _ => false,
        }
    })
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let real = REAL.with(|r| r.get());
    let forward = |ms: u32| { let mut r = 0usize; if real != 0 { SendMessageTimeoutW(real as _, m, w, l, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, ms, &mut r); } r as LRESULT };
    if m == WM_COPYDATA && l != 0 {
        let c = &*(l as *const COPYDATASTRUCT);
        let b = if c.lpData.is_null() { &[][..] } else { std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize) };
        if c.dwData == 1 {
            let handled = parse(b).map(update).unwrap_or(false);
            let r = forward(400);
            if handled { push(Ev { h: h as H, msg: M_TRAY, wp: 0, lp: 0 }); return 1 }
            return r;
        }
        if c.dwData == 3 && ICONS.with(|v| { let (hw, id) = (u32_at(b, 16) as i32 as isize, u32_at(b, 20)); v.borrow().iter().any(|i| i.h == hw && i.uid == id) }) {
            let (x, y) = SPOT.with(|s| s.get());
            let d = if u32_at(b, 4) == 1 { 0 } else { 24 };
            return ((x + d) as u16 as u32 | ((y + d) as u16 as u32) << 16) as LRESULT;
        }
        return forward(1000);
    }
    if m == WM_COMMAND || (WM_USER..0x8000).contains(&m) { return forward(400) }
    if m == taskbar_created() {
        REAL.with(|r| r.set(explorer_tray()));
    }
    DefWindowProcW(h, m, w, l)
}

/// Delivers a mouse action to the icon's owner in the protocol version it asked for.
pub fn click(i: &Icon, msg: u32) {
    let (x, y) = cursor();
    let send = |m: u32| unsafe {
        if i.ver >= 4 {
            SendNotifyMessageW(i.h as _, i.cb, (x as u16 as usize) | (y as u16 as usize) << 16, (m & 0xffff) as isize | (i.uid as isize & 0xffff) << 16);
        } else {
            SendNotifyMessageW(i.h as _, i.cb, i.uid as usize, m as isize);
        }
    };
    unsafe { AllowSetForegroundWindow(wins::pid(i.h)); }
    match msg {
        WM_LBUTTONUP => { send(WM_LBUTTONDOWN); send(WM_LBUTTONUP); if i.ver >= 3 { send(WM_USER) } }
        WM_RBUTTONUP => { send(WM_RBUTTONDOWN); send(WM_RBUTTONUP); if i.ver >= 3 { send(WM_CONTEXTMENU) } }
        m => send(m),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_notify_icon_data() {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(0, 0x34753423); put(4, 1); put(8, 956); put(12, 0x1234); put(16, 7); put(20, 0b111); put(24, 0x8001); put(28, 0xABCD);
        put(8 + 800, 4);
        for (i, c) in "Discord".encode_utf16().enumerate() { b[32 + i * 2..34 + i * 2].copy_from_slice(&c.to_le_bytes()) }
        let m = parse(&b).unwrap();
        assert_eq!((m.op, m.h, m.uid, m.cb, m.icon, m.ver, m.tip.as_str()), (1, 0x1234, 7, 0x8001, 0xABCD, 4, "Discord"));
        assert!(parse(&b[..40]).is_none());
    }
}

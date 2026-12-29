//! The bar: model (pinned and running apps), layout, input, animation and drawing.
//! Everything along the bar uses a "main" axis and everything across it a "cross" axis measured from the screen edge,
//! so one code path serves all four screen edges.
use crate::glass::Glass;
use crate::skin::Skin;
use crate::anim::*;
use crate::canvas::*;
use crate::canvas::{bold, font};
use crate::ghost::{self, CloseGhost, Job};
use crate::menus::*;
use crate::start::{self, Apps, Start};
use crate::settings::{MAX_SAME, WIDGETS, dir, hold, Cfg, Pin, TrayItem, K, T_BAR, T_MENU};
use crate::tray::{self, Icon, Tray};
use crate::win::*;
use crate::run;
use crate::widgets::{self, Desks, Guide, Tap};
use crate::{audio, com, looks, online, wins};
use crate::settings::{wf, Widget, CALENDAR, MEDIA, SYSTEM, LAUNCH, TIMER, VISUAL, WEATHER, WKINDS};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;
use windows_sys::Win32::UI::Shell::*;

const T_TICK: usize = 1; // clock, status, housekeeping
const T_REFRESH: usize = 2; // coalesces bursts of window events
const T_HOVER: usize = 3; // tooltip / preview delay
const T_HIDE: usize = 4; // auto-hide delay
const T_LEAVE: usize = 5; // grace period between bar and preview
const T_TRIM: usize = 9; // hands memory back once things are quiet
const T_FULL: usize = 8; // the window in use changed size
const T_SHELL: usize = 7; // waits for the Windows taskbar at sign-in
const T_DEMO: usize = 6; // brings the settings window back after a minimize demo

struct Group { id: String, name: String, pin: bool, launch: String, exe: String, look: String, wins: Vec<H>, icon: Option<Rc<Image>>, accent: u32, attention: bool, launched: Option<Instant> }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Start, Search, TaskView, App, Line, Tray, TrayMore, Stats, Status, Clock, Desktop, Visual, Weather, Media }

struct El {
    id: String, kind: Kind, zone: usize, slot: usize,
    w: f32, grow: f32, slide: f32, base: f32, c: f32, sc: f32,
    hover: f32, run: f32, act: f32, press: f32,
    fx: Option<(Fx, f32)>, then_open: bool, attn: i32, dying: bool,
    icon: Option<Rc<Image>>, accent: u32,
}
struct Particle { m: f32, c: f32, vm: f32, vc: f32, life: f32, size: f32, color: u32 }
/// Marks the second and later copies of one item, so each has a name of its own.
const COPY: char = '\u{1}';
fn plain(id: &str) -> &str { id.split(COPY).next().unwrap_or(id) }
/// The file explorer's place on the bar. It works like a pinned app, but comes and goes with its setting.
const FILES_ID: &str = "plume:files";
fn is_files(id: &str) -> bool { app_id(id) == FILES_ID }
fn app_id(id: &str) -> &str { plain(id).strip_prefix("app:").unwrap_or("") }
/// A tray icon on the move between the bar and the pop-up. `to` is the place and the position among the icons there.
struct TDrag { icon: Icon, from_bar: bool, start: (f32, f32), on: bool, held: Option<Layer>, to: Option<(usize, usize)> }
struct Drag { id: String, start: (f32, f32), now: (f32, f32), on: bool }

#[derive(Default)]
struct Texts { clock: String, date: String, cpu: String, ram: String, vol: Option<(i32, bool)>, net: u32, bat: Option<(i32, bool)> }

pub struct App {
    cfg: Cfg, s: f32, mon: RECT, layer: Layer, glass: Option<Glass>,
    groups: Vec<Group>, cache: HashMap<H, String>, els: Vec<El>, runs: Vec<(f32, f32)>,
    mouse: Option<(f32, f32)>, hot: Option<String>, mag: f32, hide: f32, want_hide: bool, bar_demo: f32, time: f32,
    fg: H, drag: Option<Drag>, parts: Vec<Particle>, dirty: bool, moving: bool, full: bool, game: bool, size_hook: Option<HWINEVENTHOOK>,
    fly: Option<Fly>, tdrag: Option<TDrag>, guide: Option<Guide>, menu_at: (f32, f32), rects: HashMap<H, (RECT, RECT)>, demo_win: H,
    tray: Option<Tray>, menu: Option<Menu>, start: Option<Start>, apps: Apps, preview: Option<Preview>, tip: Option<Layer>,
    closing: Vec<CloseGhost>, txt: Texts, cpu_last: (u64, u64), ticks: u32, upd_at: u32, upd: Option<String>, asked: String,
    hooks: Vec<HWINEVENTHOOK>, shell_msg: u32, created_msg: u32, appbar: bool, hue: f32, winkey: u32, closed_at: Option<Instant>, menu_gone: Option<Instant>, styled: bool, late: bool, loose: usize,
    desks: Desks, viz_t: f32, media_txt: String,
    /// The picture on the Start button, unless it is one of the symbols drawn on the spot.
    start_im: Option<Rc<Image>>,
}

pub fn run_bar() {
    com::init();
    // Left behind when an update replaced a running copy.
    crate::setup::tidy();
    register(BAR, Some(wndproc));
    register("PlumePopup", Some(wndproc));
    register("PlumeGlass", Some(wndproc));
    register("PlumeGhost", Some(wndproc));
    register("PlumeWidget", Some(wndproc));
    let cfg = Cfg::load();
    crate::fonts::choose(cfg.get(K::Font), cfg.get(K::MenuFont));
    let layer = Layer::new(BAR, WS_EX_NOACTIVATE, 0, 0, 8, 8);
    let mut a = App {
        cfg, s: 1., mon: unsafe { std::mem::zeroed() }, layer, glass: None, groups: vec![], cache: HashMap::new(), els: vec![], runs: vec![],
        mouse: None, hot: None, mag: 0., hide: 0., want_hide: false, bar_demo: 0., time: 0., fg: 0, drag: None, parts: vec![], dirty: true, moving: false, full: false, game: false, size_hook: None,
        fly: None, tdrag: None, guide: None, menu_at: (0., 0.), rects: HashMap::new(), demo_win: 0,
        tray: None, menu: None, start: None, apps: Rc::new(vec![]), preview: None, tip: None, closing: vec![], txt: Texts::default(), cpu_last: (0, 0), ticks: 0, upd_at: if cfg!(feature = "test-input") { 3 } else { 20 }, upd: None, asked: String::new(),
        hooks: vec![], shell_msg: 0, created_msg: tray::taskbar_created(), appbar: false, hue: 0., winkey: 0, closed_at: None, menu_gone: None, styled: false, late: false, loose: 0,
        desks: Desks::new(), viz_t: 0., media_txt: String::new(), start_im: None,
    };
    a.init();
    run(&mut a);
    a.shutdown();
}

fn norm(s: &str) -> String { s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect() }
fn stem(p: &str) -> String { std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() }
/// Launchers such as Discord's start a different exe than their shortcut names, so fall back to comparing names.
pub fn same_app(name: &str, launch: &str, exe: &str, app: &str) -> bool {
    if (!exe.is_empty() && exe.eq_ignore_ascii_case(app)) || launch.eq_ignore_ascii_case(app) || crate::pkg::same(launch, exe, app) { return true }
    if app.starts_with("shell:") { return false }
    let (n, a) = (norm(name), norm(&stem(app)));
    n.len() >= 4 && a.starts_with(&n)
}

impl App {
    // ---- lifecycle ----
    fn init(&mut self) {
        if !self.cfg.has_pins && !self.cfg.stuck {
            self.import_pins();
            self.cfg.has_pins = true;
            // Two minimize animations would play over each other, so the Windhawk mod wins until the user picks one.
            if other_minimize_mod() { self.cfg.set(K::MinFx, 0) }
            self.keep();
        }
        let mut moved = false;
        for p in &mut self.cfg.pins { if let Some((l, e)) = crate::pkg::moved(&p.launch, &p.exe) { moved |= l != p.launch || e != p.exe; p.launch = l; p.exe = e } }
        if moved { self.keep() }
        self.groups = self.cfg.pins.iter().map(|p| Group { id: p.launch.clone(), name: p.name.clone(), pin: true, launch: p.launch.clone(), exe: p.exe.clone(), look: p.look.clone(), wins: vec![], icon: None, accent: 0, attention: false, launched: None }).collect();
        unsafe {
            DragAcceptFiles(self.layer.h as _, 1);
            self.shell_msg = RegisterWindowMessageW(wide("SHELLHOOK").as_ptr());
            RegisterShellHookWindow(self.layer.h as _);
            for (a, b) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE), (EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED)] {
                self.hooks.push(SetWinEventHook(a, b, std::ptr::null_mut(), Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT));
            }
            SetTimer(self.layer.h as _, T_TICK, 1000, None);
            self.fg = GetForegroundWindow() as H;
        }
        self.watch_fg();
        self.apply();
        self.tick();
        self.refresh();
        self.layer.show();
        self.meet_shell();
        if self.cfg.on(K::Intro) {
            for (i, e) in self.els.iter_mut().enumerate() { e.fx = Some((Fx::Open(self.cfg.get(K::Open)), -0.09 * i as f32)) }
        }
        crate::setup::upgrade_start();
        self.check_pins(true);
        // Startup buffers are gone by now. Hand their pages back.
        trim();
        self.trim_soon(5000);
    }

    fn trim_soon(&self, ms: u32) { unsafe { SetTimer(self.layer.h as _, T_TRIM, ms, None); } }
    /// Popups, starting up and long use leave memory behind that nothing needs any more.
    fn tidy(&mut self) {
        // A rainbow border or music never ends, so those must not hold this up.
        if self.moving && !self.full || !self.closing.is_empty() || !self.popups().is_empty() || self.mouse.is_some() || self.preview.is_some() { return self.trim_soon(3000) }
        unsafe { KillTimer(self.layer.h as _, T_TRIM); }
        trim();
    }

    /// Explorer has to make its taskbar first: it checks for an existing one when it starts, and Plume's tray looks like one.
    fn meet_shell(&mut self) {
        if self.tray.is_some() { return }
        let up = !wins::native_bars().is_empty();
        // Without Explorer there is nothing to wait for forever.
        if !up && self.ticks < 45 { unsafe { SetTimer(self.layer.h as _, T_SHELL, 60, None); } return }
        unsafe { KillTimer(self.layer.h as _, T_SHELL); }
        self.tray = Some(Tray::new((16. * self.s).round() as i32));
        if self.ticks > 1 || self.late { self.appbar = false; self.apply() }
    }

    fn shutdown(&mut self) {
        unsafe {
            for h in self.hooks.drain(..) { UnhookWinEvent(h); }
            self.set_appbar(false);
            self.set_winkey(0);
            self.desks.all.clear();
            if self.styled { for h in self.cache.keys() { wins::style_window(*h, &self.cfg, false, 0., false) } }
        }
        self.tray = None;
        wins::restore_native();
    }

    /// Starts with the shortcuts already pinned to the Windows taskbar.
    fn import_pins(&mut self) {
        let src = std::path::Path::new(&std::env::var("APPDATA").unwrap_or_default()).join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar");
        let dst = dir().join("pins");
        let _ = std::fs::create_dir_all(&dst);
        let Ok(rd) = std::fs::read_dir(src) else { return };
        for f in rd.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))) {
            let to = dst.join(f.file_name().unwrap());
            if std::fs::copy(&f, &to).is_err() { continue }
            let mut p = Self::pin_from_file(&to.to_string_lossy());
            p.name = p.name.split(" (").next().unwrap_or("").to_string();
            self.cfg.pins.push(p);
        }
    }
    fn pin_from_file(path: &str) -> Pin {
        let name = stem(path);
        let mut exe = if path.to_lowercase().ends_with(".lnk") { com::lnk_target(path).unwrap_or_default() } else { path.to_string() };
        if exe.is_empty() && name == "File Explorer" { exe = "C:\\Windows\\explorer.exe".into() }
        Pin { name, launch: path.into(), exe, look: String::new() }
    }
    fn check_pins(&self, all: bool) {
        let v = self.groups.iter().filter(|g| g.pin && g.id != FILES_ID).map(|g| crate::pkg::Check { id: g.id.clone(), name: g.name.clone(), launch: g.launch.clone(), exe: g.exe.clone(), new: None }).collect();
        crate::pkg::check(v, all, self.layer.h);
    }
    /// Takes over what the check found, unless the pin changed in the meantime.
    fn fix_pins(&mut self) {
        let mut any = false;
        for c in crate::pkg::checked() {
            let Some((l, e)) = c.new else { continue };
            let Some(i) = self.groups.iter().position(|g| g.pin && g.id == c.id && g.launch == c.launch && g.exe == c.exe) else { continue };
            any = true;
            let g = &mut self.groups[i];
            if e != c.exe { g.icon = None }
            (g.launch, g.exe) = (l, e);
            // The new version may be running under an icon of its own.
            let (n, l, e) = (g.name.clone(), g.launch.clone(), g.exe.clone());
            if let Some(j) = self.groups.iter().position(|o| !o.pin && !o.wins.is_empty() && same_app(&n, &l, &e, if o.exe.is_empty() { &o.launch } else { &o.exe })) {
                let w = std::mem::take(&mut self.groups[j].wins);
                self.groups[i].wins.extend(w);
            }
        }
        if any { self.save_pins(); self.refresh() }
    }
    /// Saves the bar's own changes, on top of icons chosen in the meantime.
    fn keep(&mut self) {
        let _held = hold();
        self.cfg.take_looks(&Cfg::load());
        self.cfg.save();
    }
    fn save_pins(&mut self) {
        self.cfg.pins = self.groups.iter().filter(|g| g.pin && g.id != FILES_ID).map(|g| Pin { name: g.name.clone(), launch: g.launch.clone(), exe: g.exe.clone(), look: g.look.clone() }).collect();
        self.keep();
    }

    // ---- geometry ----
    fn px(&self, k: K) -> f32 { self.cfg.f(k) * self.s }
    fn pos(&self) -> i32 { self.cfg.get(K::Position) }
    fn vertical(&self) -> bool { self.pos() >= 2 }
    fn thick(&self) -> f32 { self.px(K::IconSize) + 2. * self.px(K::PadCross) }
    fn length(&self) -> f32 { if self.vertical() { (self.mon.bottom - self.mon.top) as f32 } else { (self.mon.right - self.mon.left) as f32 } }
    fn depth(&self) -> f32 {
        let i = self.px(K::IconSize);
        self.px(K::Margin) + self.thick() + i * (self.cfg.f(K::Magnify) / 100. - 1.) + i * (self.cfg.f(K::BounceH) / 100. * 1.1).max(0.8) + 20. * self.s
    }
    fn pt(&self, m: f32, c: f32) -> (f32, f32) {
        let (w, h) = (self.layer.cv.w as f32, self.layer.cv.h as f32);
        match self.pos() { 0 => (m, h - c), 1 => (m, c), 2 => (c, m), _ => (w - c, m) }
    }
    fn rc(&self, m0: f32, m1: f32, c0: f32, c1: f32) -> R {
        let (a, b) = (self.pt(m0, c0), self.pt(m1, c1));
        R::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
    }
    fn unpt(&self, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = (self.layer.cv.w as f32, self.layer.cv.h as f32);
        match self.pos() { 0 => (x, h - y), 1 => (x, y), 2 => (y, x), _ => (y, w - x) }
    }
    fn dir(&self) -> (f32, f32) { match self.pos() { 0 => (0., 1.), 1 => (0., -1.), 2 => (-1., 0.), _ => (1., 0.) } }
    /// Positions a popup beside the bar, centered on `m` and kept on the monitor.
    fn place(&self, m: f32, gap: f32) -> impl Fn(f32, f32) -> (f32, f32) {
        let (mon, pos, off, e) = (self.mon, self.pos(), self.px(K::Margin) + self.thick() + gap * self.s, 8. * self.s);
        move |w, h| {
            let (l, t, r, b) = (mon.left as f32, mon.top as f32, mon.right as f32, mon.bottom as f32);
            let cl = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
            match pos {
                0 => (cl(l + m - w / 2., l + e, r - e - w), (b - off - h).max(t)),
                1 => (cl(l + m - w / 2., l + e, r - e - w), t + off),
                2 => (l + off, cl(t + m - h / 2., t + e, b - e - h)),
                _ => (r - off - w, cl(t + m - h / 2., t + e, b - e - h)),
            }
        }
    }
    fn el_screen(&self, i: Option<usize>) -> RECT {
        let (m, half) = (i.map_or(self.length() / 2., |i| self.els[i].c), self.px(K::IconSize) / 2.);
        let c = self.px(K::Margin) + self.px(K::PadCross) + half;
        let r = self.rc(m - half, m + half, c - half, c + half);
        RECT { left: self.layer.x + r.x as i32, top: self.layer.y + r.y as i32, right: self.layer.x + (r.x + r.w) as i32, bottom: self.layer.y + (r.y + r.h) as i32 }
    }

    /// Applies settings to windows, reserved space and the native taskbar.
    fn apply(&mut self) {
        let ms = monitors();
        let m = ms.get(self.cfg.get(K::Monitor) as usize).or(ms.first()).copied();
        let Some(m) = m else { return };
        let (mon, _, s) = unsafe { mon_info(m) };
        self.mon = mon;
        self.s = s;
        let (l, d) = (self.length() as i32, self.depth().ceil() as i32);
        let (w, h) = if self.vertical() { (d, l) } else { (l, d) };
        self.layer.x = if self.pos() == 3 { mon.right - w } else { mon.left };
        self.layer.y = if self.pos() == 0 { mon.bottom - h } else { mon.top };
        if (self.layer.cv.w, self.layer.cv.h) != (w, h) { self.layer.cv = Canvas::new(w, h) }
        // Icons chosen in the editor arrive with the settings.
        for g in self.groups.iter_mut().filter(|g| g.pin) {
            if g.id == FILES_ID { g.look = self.cfg.files_pic.clone() } else if let Some(p) = self.cfg.pins.iter().find(|p| p.launch == g.launch) { g.look = p.look.clone() }
        }
        for g in &mut self.groups { g.icon = None }
        self.start_im = None;
        self.menu = None; self.preview = None; self.tip = None; self.fly = None;
        self.set_appbar(self.cfg.on(K::Reserve) && self.cfg.get(K::AutoHide) == 0);
        if self.cfg.on(K::HideNative) { wins::hide_native() } else { wins::restore_native() }
        self.set_winkey(self.cfg.get(K::WinKey) | (self.cfg.on(K::FilesOn) && self.cfg.on(K::FilesWinE)) as i32 * 2);
        self.meet_files();
        if let Some(g) = &mut self.glass { g.stale() }
        self.style_windows();
        self.build();
        self.update_hide();
        self.sync_widgets();
        self.dirty = true;
    }

    fn set_appbar(&mut self, on: bool) {
        // These calls go to the front-most tray window, which has to be Explorer's here.
        if let Some(t) = &self.tray { t.lower() }
        self.appbar_calls(on);
        if let Some(t) = &self.tray { t.raise() }
    }
    fn appbar_calls(&mut self, on: bool) {
        unsafe {
            let mut d: APPBARDATA = std::mem::zeroed();
            d.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
            d.hWnd = self.layer.h as _;
            d.uCallbackMessage = M_APPBAR;
            if !on { if self.appbar { SHAppBarMessage(ABM_REMOVE, &mut d); self.appbar = false } return }
            if !self.appbar { SHAppBarMessage(ABM_NEW, &mut d); self.appbar = true }
            let t = (self.px(K::Margin) + self.thick() + self.px(K::Margin).min(6. * self.s)).round() as i32;
            let mut r = self.mon;
            d.uEdge = match self.pos() { 0 => { r.top = r.bottom - t; ABE_BOTTOM } 1 => { r.bottom = r.top + t; ABE_TOP } 2 => { r.right = r.left + t; ABE_LEFT } _ => { r.left = r.right - t; ABE_RIGHT } };
            d.rc = r;
            SHAppBarMessage(ABM_SETPOS, &mut d);
        }
    }

    fn radius(&self) -> f32 { self.px(K::Radius).min(self.thick() / 2.) }

    /// Keeps frosted glass under each part of the bar.
    fn place_glass(&mut self, off: f32, vis: bool) {
        if self.cfg.get(K::Blur) == 0 { self.glass = None; return }
        let (m, t, rad) = (self.px(K::Margin) + off, self.thick(), self.radius());
        let rs: Vec<R> = self.runs.iter().map(|q| self.rc(q.0, q.1, m, m + t)).filter(|r| r.w >= 2.).collect();
        if self.glass.is_none() { self.glass = Glass::new() }
        let Some(g) = &mut self.glass else { return };
        if vis && !self.full && self.hide < 0.98 { g.place(self.layer.h, [self.layer.x, self.layer.y, self.layer.cv.w, self.layer.cv.h], &rs, rad) } else { g.hide() }
    }

    // ---- model ----
    /// Puts the file explorer among the apps, or takes it out again.
    fn meet_files(&mut self) {
        let (on, at) = (self.cfg.on(K::FilesOn), self.groups.iter().position(|g| g.id == FILES_ID));
        match at {
            None if on => self.groups.push(Group { id: FILES_ID.into(), name: "Plume Files".into(), pin: true, launch: FILES_ID.into(), exe: String::new(), look: self.cfg.files_pic.clone(), wins: vec![], icon: None, accent: 0, attention: false, launched: None }),
            Some(i) if !on => { self.groups.remove(i); }
            _ => return,
        }
        // Its open windows may sit under another icon.
        for g in &mut self.groups { g.wins.retain(|h| wins::class(*h) != FILES) }
        self.refresh();
    }
    fn refresh(&mut self) {
        let list = wins::list(&mut self.cache);
        let before: Vec<usize> = self.groups.iter().map(|g| g.wins.len()).collect();
        for g in &mut self.groups { g.wins.retain(|h| list.iter().any(|w| w.h == *h)) }
        for w in &list {
            if self.groups.iter().any(|g| g.wins.contains(&w.h)) { continue }
            let at = if wins::class(w.h) == FILES { self.groups.iter().position(|g| g.id == FILES_ID) } else { None };
            let at = at.or_else(|| self.groups.iter().position(|g| g.id != FILES_ID && same_app(&g.name, &g.launch, &g.exe, &w.app)));
            let i = at.unwrap_or_else(|| {
                let store = w.app.starts_with("shell:");
                let mut name = if store { w.title.clone() } else { stem(&w.app) };
                if let Some(c) = name.get(0..1).map(|c| c.to_uppercase()) { name.replace_range(0..1, &c) }
                self.groups.push(Group { id: w.app.clone(), name, pin: false, launch: w.app.clone(), exe: if store { String::new() } else { w.app.clone() }, look: String::new(), wins: vec![], icon: None, accent: 0, attention: false, launched: None });
                self.groups.len() - 1
            });
            let g = &mut self.groups[i];
            g.wins.push(w.h);
            g.launched = None;
        }
        // A pinned app that just closed plays its close effect, then settles back in.
        let ended: Vec<String> = self.groups.iter().zip(&before).filter(|(g, n)| g.pin && g.wins.is_empty() && **n > 0).map(|(g, _)| format!("app:{}", g.id)).collect();
        for id in ended {
            if let Some(i) = self.find(&id) { self.els[i].fx = Some((Fx::Close(self.cfg.get(K::Close)), 0.)); self.els[i].then_open = true }
            self.poof(&id);
        }
        self.groups.retain(|g| g.pin || !g.wins.is_empty());
        self.rects.retain(|h, _| self.cache.contains_key(h));
        if let Some(p) = &self.preview {
            let l = self.groups.iter().find(|g| g.id == p.gid).map(|g| g.wins.clone()).unwrap_or_default();
            if !p.shows(&l) { let gid = p.gid.clone(); self.preview = None; if !l.is_empty() { self.open_preview(&gid) } }
        }
        self.style_windows();
        self.build();
    }

    fn style_windows(&mut self) {
        let on = self.cfg.get(K::WinBorder) != 0 || self.cfg.get(K::Corners) != 0 || self.cfg.get(K::MinFx) != 0;
        // Leaves other windows alone entirely unless one of these options is in use.
        if on || self.styled { for g in &self.groups { for h in &g.wins { wins::style_window(*h, &self.cfg, *h == self.fg, self.hue, true) } } }
        self.styled = on;
    }

    fn icon_px(&self) -> i32 { ((self.px(K::IconSize) * (self.cfg.f(K::Magnify) / 100.).max(1.)).ceil() as i32 + 3) & !3 }
    fn load_icons(&mut self) {
        let rest = self.px(K::IconSize).round();
        let (size, mode, tint) = (self.icon_px(), self.cfg.get(K::IconTint), self.cfg.color(K::TintColor));
        for g in &mut self.groups {
            if g.icon.is_some() { continue }
            let own = |size: i32| {
                let im = if g.id == FILES_ID { crate::fshell::folder_image(size) } else { None };
                im.or_else(|| com::icon(&g.launch, size)).or_else(|| com::icon(&g.exe, size)).or_else(|| g.wins.first().and_then(|h| wins::window_icon(*h, size)))
            };
            // A chosen icon brings its own colors. Without its picture the app's own icon stands in.
            let chosen = looks::icon(&g.look, size, &self.cfg, K::Text, own);
            let plain = chosen.is_none();
            if let Some(im) = chosen.or_else(|| own(size)) { let mut im = im.with_sizes(&[rest as i32, (rest * 1.2) as i32]); g.accent = im.accent(); if plain { im.recolor(mode, tint) } g.icon = Some(Rc::new(im)) }
        }
        if self.start_im.is_none() { self.start_im = looks::start(&self.cfg, size).map(|im| Rc::new(im.with_sizes(&[rest as i32, (rest * 1.2) as i32]))) }
    }

    fn el_width(&self, k: Kind, id: &str) -> f32 {
        let (i, s, v) = (self.px(K::IconSize), self.s, self.vertical());
        let f = font(self.px(K::FontSize));
        // Room for the widest digit of this font, so the bar does not shift as the time passes.
        let wide = ('0'..='9').map(|c| (c, text_w(c.encode_utf8(&mut [0; 4]), f))).fold(('0', 0.), |a, b| if b.1 > a.1 { b } else { a }).0;
        let digits = |t: &str| t.chars().map(|c| if c.is_ascii_digit() { wide } else { c }).collect::<String>();
        match k {
            Kind::Line => s.max(1.) + 2. * s,
            Kind::Tray => (24. * s).min(i),
            Kind::TrayMore => 14. * s,
            Kind::Desktop => 8. * s,
            Kind::Status => (1 + self.txt.vol.is_some() as i32 + self.txt.bat.is_some() as i32) as f32 * 24. * s,
            Kind::Clock if v => (self.txt.clock.split([':', ' ']).count() as f32) * self.px(K::FontSize) * 1.3,
            Kind::Clock => { let (a, b) = (text_w(&digits(&self.txt.clock), f), text_w(&digits(&self.txt.date), f)); if self.two_lines() { a.max(b) } else if b > 0. { a + b + 12. * s } else { a } }
            Kind::Stats if v => self.px(K::FontSize) * 2.6,
            Kind::Stats => text_w("CPU 100%", f) * if self.two_lines() { 1. } else { 2.2 },
            Kind::App if !v && self.cfg.get(K::Labels) != 0 => {
                let Some(g) = self.groups.iter().find(|g| app_id(&id) == g.id) else { return i };
                if g.wins.is_empty() || (self.cfg.get(K::Labels) == 2 && !g.wins.contains(&self.fg)) { i } else { i + 10. * s + text_w(&g.name, f).min(150. * s) }
            }
            Kind::Visual => if v { self.px(K::BarVizW).min(4. * i) } else { self.px(K::BarVizW) },
            Kind::Weather if v => i,
            Kind::Weather => i * 0.8 + 6. * s + text_w(&self.weather_text(), f),
            Kind::Media if v => i,
            Kind::Media => 24. * s + if self.media_txt.is_empty() { 0. } else { 4. * s + text_w(&self.media_txt, f).min(200. * s) },
            _ => i,
        }
    }
    fn weather_text(&self) -> String { self.desks.data.weather.as_ref().map_or("--".into(), |w| widgets::deg(w.temp, self.desks.data.fahr)) }
    fn on_bar(&self, w: &str) -> bool { self.cfg.zones.iter().flatten().any(|x| x == w) }

    // ---- desktop widgets ----
    fn sync_widgets(&mut self) {
        self.sample();
        self.fit_widgets();
        self.desks.sync(&self.cfg);
        self.stack_widgets();
    }
    /// Starts and stops the background work that the widgets on screen need.
    fn sample(&mut self) {
        let h = self.layer.h;
        let open = self.start.is_some();
        online::want_media(self.on_bar("media") || self.desks.has(&self.cfg, MEDIA) || (open && self.in_start(MEDIA)), h);
        // Fetched ahead, so the Start menu never opens with an empty forecast.
        if self.on_bar("weather") || self.desks.has(&self.cfg, WEATHER) || self.in_start(WEATHER) { online::want_weather(self.cfg.loc, h) }
        let on = self.cfg.on(K::WidgetsOn);
        let paths: Vec<&str> = self.cfg.widgets.iter().filter(|w| on && w.kind == LAUNCH).flat_map(|w| w.runs.iter().map(|r| r.path.as_str())).collect();
        run::want(&paths, h);
        let sys = self.desks.has(&self.cfg, SYSTEM) || (open && self.in_start(SYSTEM));
        self.desks.data.sample(&self.cfg, sys);
        self.media_txt = self.desks.data.media.as_ref().map(|m| if m.artist.is_empty() { m.title.clone() } else { format!("{} \u{B7} {}", m.title, m.artist) }).unwrap_or_default();
    }
    fn in_start(&self, kind: usize) -> bool { self.cfg.get(K::StartMenu) == 0 && self.cfg.on(K::StartWids) && self.cfg.start_widgets.iter().any(|w| w.0 == kind) }
    fn stack_widgets(&mut self) {
        let w: Vec<H> = self.cache.keys().copied().collect();
        self.desks.stack(&self.cfg, self.fg, &w);
        audio::want(self.bar_visual() || self.desks.visible_visual(&self.cfg), self.layer.h);
    }
    fn bar_visual(&self) -> bool { !self.full && !self.want_hide && self.on_bar("visual") }
    fn sizes(&mut self) { for i in 0..self.els.len() { let w = self.el_width(self.els[i].kind, &self.els[i].id.clone()); self.els[i].w = w } self.dirty = true }

    fn widget_event(&mut self, i: usize, e: Ev) {
        let (x, y) = e.xy();
        let id = self.desks.all[i].id;
        let Some(n) = self.cfg.widgets.iter().position(|w| w.id == id) else { return };
        let d = &mut self.desks.all[i];
        let w = self.cfg.widgets[n].clone();
        // The window moves under the pointer, so drag by screen position.
        let at = if cfg!(feature = "test-input") { (d.layer.x as f32 + x, d.layer.y as f32 + y) } else { let c = cursor(); (c.0 as f32, c.1 as f32) };
        match e.msg {
            WM_LBUTTONDOWN => { d.grab = Some((x, y, false)); unsafe { SetCapture(e.h as _); } return }
            WM_MOUSEMOVE => {
                d.hover(Some((x, y)));
                if let Some(g) = &mut d.grab {
                    if !g.2 && w.v[wf::LOCK] == 0 && (x - g.0).hypot(y - g.1) > 5. * self.s { g.2 = true }
                    if g.2 {
                        let mon = unsafe { MonitorFromPoint(POINT { x: at.0 as i32, y: at.1 as i32 }, MONITOR_DEFAULTTONEAREST) };
                        if self.guide.as_ref().is_none_or(|g| g.mon != mon) { self.guide = None; self.guide = Some(self.new_guide(i, mon)) }
                        let free = unsafe { GetAsyncKeyState(VK_SHIFT as i32) } < 0;
                        self.guide.as_mut().unwrap().drag(&mut self.desks.all[i], at.0, at.1, w.matched(), free);
                        return;
                    }
                }
            }
            WM_MOUSELEAVE => d.hover(None),
            WM_CAPTURECHANGED => { if d.grab.take().is_some_and(|g| g.2) { self.drop_widget(i, n) } return }
            WM_LBUTTONUP => {
                let g = d.grab.take();
                unsafe { ReleaseCapture(); }
                match g {
                    Some((_, _, true)) => { self.drop_widget(i, n); return }
                    Some(_) => match d.tap(&w, &self.desks.data, x, y) {
                        Tap::None => {}
                        Tap::Settings => open_settings_at(WIDGET_TAB),
                        Tap::Run(i) => {
                            let me = &w.runs[i].path;
                            let live = self.desks.data.runs.iter().any(|r| r.path == *me && matches!(r.st, run::St::On | run::St::Starting));
                            // One at a time: the others in this widget make room first.
                            run::switch(w.runs.iter().map(|r| r.path.clone()).collect(), (!live).then(|| me.clone()), w.v[wf::WINDOW] != 0, self.layer.h);
                            self.desks.data.runs = run::states();
                        }
                        t => send_keys(&[match t { Tap::Prev => VK_MEDIA_PREV_TRACK, Tap::Next => VK_MEDIA_NEXT_TRACK, _ => VK_MEDIA_PLAY_PAUSE }]),
                    },
                    None => return,
                }
            }
            WM_RBUTTONUP => { self.widget_menu(&w, at); return }
            WM_MOUSEWHEEL => {
                let up = e.wheel();
                let f = if e.wp & 8 != 0 { Some((wf::SIZE, 5)) } else if w.kind == TIMER && w.style() == 1 && d.timer.since.is_none() { Some((wf::MINS, 1)) } else { None };
                if let Some((f, by)) = f {
                    self.cfg.widgets[n].set(f, w.v[f] + (up.signum() * by as f32) as i32);
                    self.keep();
                    if f == wf::SIZE { return self.sync_widgets() }
                } else if w.kind == CALENDAR { d.cal = (d.cal - up.signum() as i32).clamp(-1200, 1200) }
            }
            _ => return,
        }
        self.desks.draw(&self.cfg, false);
    }
    fn drop_widget(&mut self, i: usize, n: usize) {
        self.guide = None;
        let l = &self.desks.all[i].layer;
        (self.cfg.widgets[n].x, self.cfg.widgets[n].y) = (l.x, l.y);
        self.keep();
        self.sync_widgets();
    }
    fn widget_menu(&mut self, w: &Widget, at: (f32, f32)) {
        self.preview = None; self.tip = None; self.start = None;
        let k = &WKINDS[w.kind];
        let c = |a| Cmd::Widget(w.id, a);
        let mut v = vec![item("", k.name, Cmd::None), sep()];
        for (i, s) in k.styles.iter().enumerate() { v.push(item(if i as i32 == w.style() { "\u{E73E}" } else { "" }, *s, c(WCmd::Style(i as i32)))) }
        v.push(sep());
        if w.kind == TIMER { v.push(item("\u{E72C}", "Reset timer", c(WCmd::Reset))) }
        v.push(if w.v[wf::LAYER] == 1 { item("\u{E7F4}", "Keep on the desktop", c(WCmd::Layer)) } else { item("\u{E718}", "Keep above windows", c(WCmd::Layer)) });
        v.push(if w.v[wf::LOCK] == 1 { item("\u{E785}", "Unlock position", c(WCmd::Lock)) } else { item("\u{E72E}", "Lock position", c(WCmd::Lock)) });
        if w.kind == VISUAL && w.style() != 5 { v.push(item(if w.matched() { "\u{E73E}" } else { "\u{E9A6}" }, "Match the taskbar's width", c(WCmd::Match))) }
        v.push(item("\u{E8E3}", "Line up...", c(WCmd::AlignMenu)));
        v.push(item("\u{E713}", "Widget settings", c(WCmd::Settings)));
        v.push(item("\u{E74D}", "Remove widget", c(WCmd::Remove)));
        self.widget_popup(v, at);
    }
    fn widget_cmd(&mut self, id: u32, a: WCmd) {
        let Some(n) = self.cfg.widgets.iter().position(|w| w.id == id) else { return };
        let w = &mut self.cfg.widgets[n];
        match a {
            WCmd::Style(s) => w.set(wf::STYLE, s),
            WCmd::Lock => w.v[wf::LOCK] ^= 1,
            WCmd::Layer => w.v[wf::LAYER] ^= 1,
            WCmd::Match => w.v[wf::MATCH] ^= 1,
            WCmd::AlignMenu => return self.align_menu(id),
            WCmd::Align(to, op) => return self.align(id, to, op),
            WCmd::Remove => { self.cfg.widgets.remove(n); }
            WCmd::Reset => { if let Some(d) = self.desks.all.iter_mut().find(|d| d.id == id) { d.reset() } self.desks.draw(&self.cfg, false); return }
            WCmd::Settings => return open_settings_at(WIDGET_TAB),
        }
        self.keep();
        self.sync_widgets();
    }
    // ---- tray icons ----
    /// Remembers icons seen for the first time, so each one can be given a place.
    fn meet_tray(&mut self) {
        let mut new = false;
        for i in tray::icons() {
            let label: String = i.tip.lines().next().unwrap_or("").trim().chars().take(48).collect();
            match self.cfg.tray.iter_mut().find(|t| t.id == i.id) {
                Some(t) => {
                    if t.exe != i.exe { t.exe = i.exe.clone(); new = true }
                    if t.label.is_empty() && !label.is_empty() { t.label = label; new = true }
                }
                None => { let at = if self.cfg.get(K::TrayNew) == 1 { T_BAR } else { T_MENU }; self.cfg.tray.push(TrayItem { id: i.id, at, label, exe: i.exe }); new = true }
            }
        }
        if new { self.keep() }
    }
    /// Running icons kept in one place, in the user's order.
    fn tray_list(&self, at: usize) -> Vec<Icon> {
        let live = tray::icons();
        self.cfg.tray.iter().filter(|t| t.at == at).filter_map(|t| live.iter().find(|i| i.id == t.id).cloned()).collect()
    }
    fn fly_place(&self) -> impl Fn(f32, f32) -> (f32, f32) { self.place(self.near("traymore").or_else(|| self.els.iter().position(|e| e.kind == Kind::Tray)).map_or(self.length() / 2., |i| self.els[i].c), 10.) }
    fn toggle_fly(&mut self) {
        self.dirty = true;
        if self.fly.take().is_some() { return }
        if self.closed_at.is_some_and(|t| t.elapsed().as_millis() < 200) { return }
        let ic = self.tray_list(T_MENU);
        if ic.is_empty() { return }
        self.preview = None; self.tip = None;
        self.fly = Some(Fly::new(ic, &self.cfg, self.s, self.dir(), self.fly_place()));
    }
    fn fit_fly(&mut self) {
        let Some(mut f) = self.fly.take() else { return };
        let ic = self.tray_list(T_MENU);
        if ic.is_empty() && self.tdrag.is_none() { return }
        let same = ic.len() == f.icons.len();
        f.icons = ic;
        if !same { f.fit(self.fly_place()) }
        self.fly = Some(f);
    }
    fn fly_event(&mut self, e: Ev) {
        let (x, y) = e.xy();
        let f = self.fly.as_mut().unwrap();
        let at = (f.layer.x as f32 + x, f.layer.y as f32 + y);
        match e.msg {
            WM_MOUSEMOVE if self.tdrag.is_some() => self.tray_drag(at.0, at.1),
            WM_MOUSEMOVE => {
                let h = f.at(x, y).map_or(-1, |i| i as i32);
                if h == f.hover { return }
                f.hover = h;
                self.tip = None;
                if h >= 0 {
                    let (r, t) = (f.cell(h as usize), f.icons[h as usize].tip.clone());
                    let (cx, top, mon, s) = (f.layer.x as f32 + r.x + r.w / 2., f.layer.y as f32 + r.y, self.mon, self.s);
                    if !t.trim().is_empty() { self.tip = Some(tooltip(&t, &self.cfg, s, |w, h| ((cx - w / 2.).min(mon.right as f32 - w - 4.).max(mon.left as f32 + 4.), (top - h - 4. * s).max(mon.top as f32 + 4.)))) }
                }
                self.dirty = true;
            }
            WM_MOUSELEAVE => { f.hover = -1; self.tip = None; self.dirty = true }
            WM_LBUTTONDOWN => if let Some(i) = f.at(x, y) {
                self.tdrag = Some(TDrag { icon: f.icons[i].clone(), from_bar: false, start: at, on: false, held: None, to: None });
                unsafe { SetCapture(e.h as _); }
            },
            WM_LBUTTONUP => if let Some(d) = self.tdrag.take() {
                unsafe { ReleaseCapture(); }
                if d.on { self.tray_drop(d) } else { self.tip = None; self.set_spot(); tray::click(&d.icon, WM_LBUTTONUP) }
            },
            WM_CAPTURECHANGED => self.cancel_tdrag(),
            WM_RBUTTONUP => if let Some(i) = f.at(x, y) { let ic = f.icons[i].clone(); self.tip = None; self.set_spot(); tray::click(&ic, WM_RBUTTONUP) },
            WM_KEYDOWN if e.wp as u16 == VK_ESCAPE => self.close_fly(),
            WM_ACTIVATE if e.wp & 0xffff == 0 => self.close_fly(),
            _ => {}
        }
    }
    fn close_fly(&mut self) {
        if self.fly.take().is_some() { self.closed_at = Some(Instant::now()) }
        self.tip = None; self.tdrag = None;
        self.update_hide();
        self.dirty = true;
    }
    fn cancel_tdrag(&mut self) { if self.tdrag.take().is_some() { if let Some(f) = &mut self.fly { f.mark = None } self.dirty = true } }

    /// Follows a tray icon being dragged. `x` and `y` are on screen.
    fn tray_drag(&mut self, x: f32, y: f32) {
        let Some(mut d) = self.tdrag.take() else { return };
        let s = self.s;
        if !d.on && self.cfg.on(K::Unlocked) && (x - d.start.0).hypot(y - d.start.1) > 6. * s {
            d.on = true;
            self.tip = None; self.preview = None;
            let z = (34. * s) as i32;
            let mut l = Layer::new("PlumePopup", WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, x as i32 - z / 2, y as i32 - z / 2, z, z);
            l.cv.rrect(R::new(0., 0., z as f32, z as f32), 9. * s, with_alpha(self.cfg.color(K::MenuBg) | 0xff000000, 0.8));
            if let Some(im) = &d.icon.img { let q = (z / 2) as f32; l.cv.image(im, Blit::at(q, q, im.w as f32, im.h as f32)) }
            l.present(0, 0, 1.);
            l.show();
            d.held = Some(l);
        }
        if d.on {
            if let Some(l) = &mut d.held { l.x = x as i32 - l.cv.w / 2; l.y = y as i32 - l.cv.h / 2; l.present(0, 0, 1.) }
            let (m, c) = self.unpt(x - self.layer.x as f32, y - self.layer.y as f32);
            let mut mark = None;
            let in_fly = self.fly.as_ref().map(|f| (x - f.layer.x as f32, y - f.layer.y as f32)).filter(|p| self.fly.as_ref().unwrap().has(p.0, p.1));
            d.to = if let Some((fx, fy)) = in_fly {
                let f = self.fly.as_ref().unwrap();
                let n = f.slot(fx, fy);
                mark = Some(n);
                Some((T_MENU, n - f.icons[..n].iter().any(|i| i.id == d.icon.id) as usize))
            } else if c > -20. * s && c < self.px(K::Margin) + self.thick() * 1.4 && m >= 0. && m <= self.length() {
                if self.hit(m, c).is_some_and(|i| self.els[i].kind == Kind::TrayMore) { Some((T_MENU, usize::MAX)) }
                else { let me = d.icon.key(); Some((T_BAR, self.els.iter().filter(|e| e.kind == Kind::Tray && !e.dying && !e.id.contains(COPY) && e.id != me && e.base < m).count())) }
            } else if d.from_bar { Some((T_MENU, usize::MAX)) } else { None };
            if let Some(f) = &mut self.fly { f.mark = mark; f.hover = -1 }
            self.dirty = true;
        }
        self.tdrag = Some(d);
    }
    fn tray_drop(&mut self, d: TDrag) {
        if let Some(f) = &mut self.fly { f.mark = None }
        self.dirty = true;
        let Some((at, n)) = d.to else { return };
        let before = self.tray_list(at).into_iter().filter(|i| i.id != d.icon.id).nth(n).map(|i| i.id);
        self.cfg.tray_move(&d.icon.id, at, before.as_deref());
        self.keep();
        self.build();
        if self.fly.as_ref().is_some_and(|f| f.icons.is_empty()) { self.fly = None }
    }

    // ---- lining things up ----
    /// The visible bar on screen.
    fn bar_rect(&self) -> RECT {
        let (a, b) = (self.runs.first().map_or(0., |r| r.0), self.runs.last().map_or(self.length(), |r| r.1));
        let r = self.rc(a, b, self.px(K::Margin), self.px(K::Margin) + self.thick());
        let (l, t) = (self.layer.x + r.x.round() as i32, self.layer.y + r.y.round() as i32);
        RECT { left: l, top: t, right: self.layer.x + (r.x + r.w).round() as i32, bottom: self.layer.y + (r.y + r.h).round() as i32 }
    }
    fn fit_widgets(&mut self) {
        let b = self.bar_rect();
        let span = (!self.vertical() && b.right - b.left > 8).then_some((b.left, b.right - b.left));
        self.desks.fit(&self.cfg, span);
    }
    fn new_guide(&self, i: usize, mon: HMONITOR) -> Guide {
        let me = self.desks.all[i].layer.h;
        let mut r = vec![self.bar_rect()];
        r.extend(self.desks.all.iter().filter(|d| d.layer.h != me).map(|d| win_rect(d.layer.h)));
        let step = self.cfg.on(K::SnapGrid).then(|| self.cfg.f(K::GridStep));
        Guide::new(mon, step, self.cfg.on(K::ShowGrid), &r, me, self.cfg.color(K::MenuAccent))
    }
    /// `to` is 0 for the screen, 1 for the bar, or a widget's id plus 2.
    fn align(&mut self, id: u32, to: u32, op: u32) {
        let Some(d) = self.desks.all.iter().find(|d| d.id == id) else { return };
        let (_, mut a, s) = work_area(d.layer.h);
        let m = (16. * s) as i32;
        a = RECT { left: a.left + m, top: a.top + m, right: a.right - m, bottom: a.bottom - m };
        let (t, side) = match to {
            0 => (a, 0),
            1 => (self.bar_rect(), self.pos()),
            n => match self.desks.all.iter().find(|d| d.id == n - 2) { Some(o) => (win_rect(o.layer.h), 0), None => return },
        };
        let (x, y) = widgets::aligned(op, t, (d.layer.cv.w, d.layer.cv.h), (d.layer.x, d.layer.y), (8. * s) as i32, side);
        if let Some(w) = self.cfg.widgets.iter_mut().find(|w| w.id == id) { (w.x, w.y) = (x, y) }
        self.keep();
        self.sync_widgets();
    }
    fn align_menu(&mut self, id: u32) {
        let c = |to, op| Cmd::Widget(id, WCmd::Align(to, op));
        let v = vec![
            item("", "Line up with the taskbar", Cmd::None), sep(),
            item("\u{E8E4}", "Left edges", c(1, 0)), item("\u{E8E3}", "Centered", c(1, 1)), item("\u{E8E2}", "Right edges", c(1, 2)), item("\u{E74B}", "Rest against it", c(1, 6)),
            sep(), item("", "Line up with the screen", Cmd::None), sep(),
            item("\u{E8E4}", "Left", c(0, 0)), item("\u{E8E3}", "Center", c(0, 1)), item("\u{E8E2}", "Right", c(0, 2)),
            item("\u{E74A}", "Top", c(0, 3)), item("\u{E9E9}", "Middle", c(0, 4)), item("\u{E74B}", "Bottom", c(0, 5)),
        ];
        self.widget_popup(v, self.menu_at);
    }
    fn widget_popup(&mut self, v: Vec<Item>, at: (f32, f32)) {
        self.menu_at = at;
        let (_, m, s) = unsafe { mon_info(MonitorFromPoint(POINT { x: at.0 as i32, y: at.1 as i32 }, MONITOR_DEFAULTTONEAREST)) };
        self.menu = Some(Menu::new(v, &self.cfg, s, (0., -1.), move |w, h| (at.0.min(m.right as f32 - w - 4.).max(m.left as f32), at.1.min(m.bottom as f32 - h - 4.).max(m.top as f32))));
        self.dirty = true;
    }

    // ---- minimizing ----
    fn frame_rect(h: H) -> RECT { let mut r = win_rect(h); unsafe { DwmGetWindowAttribute(h as _, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut r as *mut _ as _, 16); } r }
    /// Notes where a window is. Windows forgets the place of a snapped window once it is minimized.
    fn note_rect(&mut self, h: H) {
        if unsafe { IsWindow(h as _) != 0 && IsIconic(h as _) == 0 } && self.cache.contains_key(&h) { self.rects.insert(h, (Self::frame_rect(h), ghost::normal_rect(h))); }
    }
    fn job(&self, h: H, el: Option<usize>) -> Job {
        let now = ghost::normal_rect(h);
        let k = |r: &RECT| (r.left, r.top, r.right, r.bottom);
        let from = if unsafe { IsIconic(h as _) } == 0 { Self::frame_rect(h) } else { self.rects.get(&h).filter(|r| k(&r.1) == k(&now)).map_or(now, |r| r.0) };
        Job { target: h, kind: self.cfg.get(K::MinFx), from, to: self.el_screen(el), vertical: self.vertical(), min_s: self.cfg.f(K::MinMs) / 1000., open_s: self.cfg.f(K::OpenMs) / 1000., bar: self.layer.h }
    }
    fn el_of(&self, h: H) -> Option<usize> { self.groups.iter().find(|g| g.wins.contains(&h)).map(|g| format!("app:{}", g.id)).and_then(|i| self.find(&i)) }
    fn minimize(&mut self, h: H) {
        if self.cfg.get(K::MinFx) == 0 { unsafe { ShowWindowAsync(h as _, SW_MINIMIZE); } return }
        self.note_rect(h);
        ghost::play(self.job(h, self.el_of(h)), false, true);
    }

    fn two_lines(&self) -> bool { self.thick() >= self.px(K::FontSize) * 2.9 }

    /// Rebuilds the element list, carrying over animation state by id.
    fn build(&mut self) {
        self.load_icons();
        self.meet_tray();
        let mut want: Vec<(String, Kind, usize, usize)> = vec![];
        let mut copies: HashMap<String, usize> = HashMap::new();
        for (z, ws) in self.cfg.zones.iter().enumerate() {
            for (slot, w) in ws.iter().enumerate() {
                let mut add = |id: String, k| {
                    let n = copies.entry(id.clone()).or_default();
                    want.push((if *n == 0 { id } else { format!("{id}{COPY}{n}") }, k, z, slot));
                    *n += 1;
                };
                match w.as_str() {
                    "start" => add(w.clone(), Kind::Start), "search" => add(w.clone(), Kind::Search), "taskview" => add(w.clone(), Kind::TaskView),
                    "line" => add(w.clone(), Kind::Line), "stats" => add(w.clone(), Kind::Stats), "status" => add(w.clone(), Kind::Status),
                    "visual" => add(w.clone(), Kind::Visual), "weather" => add(w.clone(), Kind::Weather), "media" => add(w.clone(), Kind::Media),
                    "clock" => add(w.clone(), Kind::Clock), "desktop" => add(w.clone(), Kind::Desktop),
                    "files" => if self.cfg.on(K::FilesOn) { add(format!("app:{FILES_ID}"), Kind::App) },
                    "apps" => for g in self.groups.iter().filter(|g| g.id != FILES_ID) { add(format!("app:{}", g.id), Kind::App) },
                    "tray" => {
                        if !self.tray_list(T_MENU).is_empty() { add("traymore".into(), Kind::TrayMore) }
                        for i in self.tray_list(T_BAR) { add(i.key(), Kind::Tray) }
                    }
                    _ => {}
                }
            }
        }
        let first = self.els.is_empty();
        let mut old = std::mem::take(&mut self.els);
        let mut new: Vec<El> = vec![];
        for (id, kind, zone, slot) in want {
            let w = self.el_width(kind, &id);
            let mut e = match old.iter().position(|e| e.id == id) {
                Some(i) => { let mut e = old.remove(i); if e.dying { e.dying = false; e.fx = None } e }
                None => El {
                    id: id.clone(), kind, zone, slot, w, grow: if first { 1. } else { 0. }, slide: 0., base: f32::NAN, c: 0., sc: 1., hover: 0., run: 0., act: 0., press: 0.,
                    fx: (!first && kind == Kind::App).then_some((Fx::Open(self.cfg.get(K::Open)), 0.)), then_open: false, attn: 0, dying: false, icon: None, accent: 0,
                },
            };
            e.kind = kind; e.zone = zone; e.slot = slot; e.w = w;
            if kind == Kind::App { if let Some(g) = self.groups.iter().find(|g| app_id(&id) == g.id) { e.icon = g.icon.clone(); e.accent = g.accent } }
            if kind == Kind::Tray { e.icon = tray::icons().into_iter().find(|i| i.key() == plain(&id)).and_then(|i| i.img) }
            new.push(e);
        }
        // Anything left has gone. Let it animate out from where it stood.
        let mut poofs = vec![];
        for mut e in old {
            if !e.dying {
                if !matches!(e.kind, Kind::App | Kind::Tray) { continue }
                e.dying = true;
                if e.kind == Kind::App { e.fx = Some((Fx::Close(self.cfg.get(K::Close)), 0.)); poofs.push(e.id.clone()) } else { e.fx = Some((Fx::Close(1), 0.)) }
            }
            let at = new.iter().position(|n| n.zone == e.zone && !n.base.is_nan() && n.base > e.base).unwrap_or_else(|| new.iter().rposition(|n| n.zone <= e.zone).map_or(0, |i| i + 1));
            new.insert(at, e);
        }
        self.els = new;
        for id in poofs { self.poof(&id) }
        let prev: Vec<f32> = self.els.iter().map(|e| e.base).collect();
        self.layout();
        for (e, p) in self.els.iter_mut().zip(prev) { if !p.is_nan() && !first { e.slide += p - e.base } }
        self.layout();
        self.fit_fly();
        self.dirty = true;
    }

    /// Resting positions from element widths, then magnification around the pointer.
    fn layout(&mut self) {
        let (len, gap, pad, side, i) = (self.length(), self.px(K::Spacing), self.px(K::PadMain) + 4. * self.s, self.px(K::SideMargin), self.px(K::IconSize));
        let style = self.cfg.get(K::Style);
        let width = |es: &[El], z: usize| es.iter().filter(|e| e.zone == z).map(|e| (e.w + gap) * e.grow).sum::<f32>();
        let zw = [width(&self.els, 0), width(&self.els, 1), width(&self.els, 2)];
        let mut starts = [0f32; 3];
        let zone_gap = if style == 0 { gap * 0.6 } else { 0. };
        if style == 0 {
            let used = zw.iter().filter(|w| **w > 0.).count() as f32;
            let total = zw.iter().sum::<f32>() + (used - 1.).max(0.) * zone_gap;
            let mut x = match self.cfg.get(K::Align) { 0 => side + pad, 1 => (len - total) / 2., _ => len - side - pad - total };
            for z in 0..3 { starts[z] = x; if zw[z] > 0. { x += zw[z] + zone_gap } }
        } else {
            starts[0] = side + pad;
            starts[2] = len - side - pad - zw[2];
            let lo = starts[0] + zw[0] + if style == 2 { 2. * pad + gap } else { 0. };
            starts[1] = ((len - zw[1]) / 2.).min(starts[2] - zw[1]).max(lo);
        }
        let mut x = starts;
        for e in &mut self.els {
            let w = (e.w + gap) * e.grow;
            e.base = x[e.zone] + w / 2.;
            e.c = e.base + e.slide;
            x[e.zone] += w;
        }
        self.runs.clear();
        let run_of = |z: usize| if style == 0 { 0 } else { z };
        let mut bounds: Vec<(usize, f32, f32)> = vec![];
        if style == 0 { bounds.push((0, starts[0], (0..3).map(|z| starts[z] + zw[z]).fold(0., f32::max))) } else { for z in 0..3 { if zw[z] > 0. { bounds.push((z, starts[z], starts[z] + zw[z])) } } }

        let big = self.cfg.f(K::Magnify) / 100.;
        let reach = (self.cfg.f(K::MagRange) + 0.5) * (i + gap);
        for e in &mut self.els { e.sc = 1. }
        for (r, a, b) in &mut bounds {
            if let (Some((m, _)), true) = (self.mouse, big > 1. && self.mag > 0.) {
                // The point under the pointer must stay put, otherwise icons run away from it.
                let m = m.clamp(*a, *b);
                let (mut old_x, mut new_x, mut map) = (*a, 0., None);
                let mut grown = vec![];
                for (k, e) in self.els.iter_mut().enumerate().filter(|(_, e)| run_of(e.zone) == *r) {
                    let w = (e.w + gap) * e.grow;
                    let left = e.base - w / 2.;
                    if left > old_x { new_x += left - old_x; old_x = left }
                    if matches!(e.kind, Kind::App | Kind::Start | Kind::Search | Kind::TaskView) {
                        let d = ((m - e.base) / reach).clamp(-1., 1.);
                        e.sc = 1. + (big - 1.) * self.mag * (d * std::f32::consts::FRAC_PI_2).cos().powi(2);
                    }
                    let nw = w + (e.sc - 1.) * i * e.grow;
                    if map.is_none() && m <= old_x + w { map = Some((m - old_x, w, new_x, nw)) }
                    grown.push((k, new_x + nw / 2.));
                    old_x += w; new_x += nw;
                }
                let at = map.map_or(new_x, |(o, w, x, nw)| x + if w > 0. { o / w * nw } else { 0. });
                let shift = m - at;
                for (k, c) in grown { self.els[k].c = c + shift + self.els[k].slide }
                *a = shift; *b = shift + new_x;
            }
        }
        if style == 1 { self.runs.push((side, len - side)) } else { for (_, a, b) in bounds { self.runs.push((a - pad + gap * 0.0, b + pad)) } }
    }

    fn hit(&self, m: f32, c: f32) -> Option<usize> {
        if c > self.px(K::Margin) + self.thick() * if self.mag > 0.1 { 1.35 } else { 1.05 } { return None }
        let gap = self.px(K::Spacing);
        self.els.iter().position(|e| { let w = (e.w + (e.sc - 1.) * self.px(K::IconSize) + gap) / 2.; !e.dying && (m - e.c).abs() <= w })
    }
    fn find(&self, id: &str) -> Option<usize> { self.els.iter().position(|e| e.id == id) }
    /// The copy of an item under the pointer, or else the first one.
    fn near(&self, id: &str) -> Option<usize> { self.hot.as_ref().filter(|h| plain(h) == id).and_then(|h| self.find(h)).or_else(|| self.find(id)) }
    fn group(&mut self, el: &str) -> Option<&mut Group> { let id = plain(el).strip_prefix("app:")?; self.groups.iter_mut().find(|g| g.id == id) }

    // ---- status ----
    /// Nothing of Plume is on screen: a game covers the bar and every widget.
    fn quiet(&self) -> bool { self.full && self.desks.all.iter().all(|d| d.covered) }
    /// What is left of the every-second work while nothing can be seen.
    fn quiet_tick(&mut self) {
        self.ticks += 3;
        unsafe { SetTimer(self.layer.h as _, T_TICK, 3000, None); }
        self.check_updates();
        self.check_fullscreen();
        self.desks.ring(&self.cfg);
        if self.quiet() && self.ticks / 3 % 10 == 0 && memory().0 > 9 << 20 { trim() }
    }
    fn tick(&mut self) {
        if self.quiet() { return self.quiet_tick() }
        use windows_sys::Win32::System::{Power::*, SystemInformation::*};
        self.ticks += 1;
        // The settings could not be read at the start, so try again now and then.
        if self.cfg.stuck && self.ticks % 10 == 0 { unsafe { PostMessageW(self.layer.h as _, M_RELOAD, 0, 0); } }
        let old = (self.txt.clock.clone(), self.txt.date.clone(), self.txt.cpu.clone(), self.txt.ram.clone(), self.txt.vol, self.txt.net, self.txt.bat);
        unsafe {
            let mut t: SYSTEMTIME = std::mem::zeroed();
            GetLocalTime(&mut t);
            // Wake just after the next second starts, so clocks stay on time.
            SetTimer(self.layer.h as _, T_TICK, 1010 - t.wMilliseconds.min(999) as u32 + if self.quiet() { 2000 } else { 0 }, None);
            let h = if self.cfg.on(K::Clock24) { t.wHour } else { (t.wHour + 11) % 12 + 1 };
            let mut c = if self.cfg.on(K::Clock24) { format!("{h:02}:{:02}", t.wMinute) } else { format!("{h}:{:02}", t.wMinute) };
            if self.cfg.on(K::ClockSec) { c += &format!(":{:02}", t.wSecond) }
            if !self.cfg.on(K::Clock24) { c += if t.wHour < 12 { " AM" } else { " PM" } }
            self.txt.clock = c;
            self.txt.date = if self.cfg.on(K::ClockDate) {
                let mut b = [0u16; 80];
                windows_sys::Win32::Globalization::GetDateFormatEx(std::ptr::null(), 1, &t, std::ptr::null(), b.as_mut_ptr(), 80, std::ptr::null());
                unwide(&b)
            } else { String::new() };
            if self.cfg.zones.iter().flatten().any(|w| w == "stats") {
                let mut f = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 3];
                let p = f.as_mut_ptr();
                GetSystemTimes(p, p.add(1), p.add(2));
                let v = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
                let (idle, total) = (v(f[0]), v(f[1]) + v(f[2]));
                let (di, dt) = (idle - self.cpu_last.0, (total - self.cpu_last.1).max(1));
                self.cpu_last = (idle, total);
                let mut ms: MEMORYSTATUSEX = std::mem::zeroed();
                ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
                GlobalMemoryStatusEx(&mut ms);
                self.txt.cpu = format!("CPU {}%", 100 - (di * 100 / dt).min(100));
                self.txt.ram = format!("RAM {}%", ms.dwMemoryLoad);
            }
            if self.ticks % 2 == 1 && self.cfg.zones.iter().flatten().any(|w| w == "status") {
                self.txt.vol = com::volume();
                self.txt.net = net_type();
                let mut p: SYSTEM_POWER_STATUS = std::mem::zeroed();
                GetSystemPowerStatus(&mut p);
                self.txt.bat = (p.BatteryFlag & 128 == 0 && p.BatteryLifePercent <= 100).then_some((p.BatteryLifePercent as i32, p.ACLineStatus == 1));
            }
        }
        if let Some(t) = &self.tray { t.raise() }
        // Right after sign-in Windows may not have every icon ready yet.
        if (self.ticks % 5 == 0 && tray::prune()) || (self.ticks < 60 && self.groups.iter().any(|g| g.icon.is_none())) { self.build() }
        // An update can move an app at any time. A window without a pin showing up is a hint that it just did.
        let loose = self.groups.iter().filter(|g| !g.pin).count();
        if self.ticks % 30 == 0 || loose > self.loose { self.check_pins(false) }
        self.loose = loose;
        if self.cfg.on(K::HideNative) && self.ticks > 1 { wins::rehide_native() }
        self.check_updates();
        self.check_fullscreen();
        self.update_hide();
        if self.ticks % 120 == 0 && memory().0 > 45 << 20 { self.trim_soon(500) }
        self.note_rect(self.fg);
        let was = (self.media_txt.clone(), self.weather_text());
        self.sample();
        self.desks.ring(&self.cfg);
        self.stack_widgets();
        self.desks.draw(&self.cfg, false);
        if was != (self.media_txt.clone(), self.weather_text()) { self.sizes() }
        for i in 0..self.groups.len() { if self.groups[i].launched.is_some_and(|t| t.elapsed().as_secs() > 12) { self.groups[i].launched = None } }
        if (&old.0, &old.1, &old.2, &old.3, old.4, old.5, old.6) != (&self.txt.clock, &self.txt.date, &self.txt.cpu, &self.txt.ram, self.txt.vol, self.txt.net, self.txt.bat) && !self.els.is_empty() { self.sizes() }
    }

    /// Looks for a new version a little after the start and then every six hours. Asks once per version, never in the middle of something.
    fn check_updates(&mut self) {
        if !self.cfg.on(K::Updates) { self.upd = None; return }
        if self.ticks >= self.upd_at { self.upd_at = self.ticks + 6 * 3600; crate::update::check(self.layer.h) }
        if self.full || self.upd.is_none() || self.menu.is_some() || self.start.is_some() || self.fly.is_some() || self.drag.is_some() || !crate::update::good_time() { return }
        if let Some(v) = self.upd.take() { self.asked = v; crate::update::open(true) }
    }

    /// Steps aside for games and videos, and makes sure nothing covers the bar the rest of the time.
    fn check_fullscreen(&mut self) {
        let fg = unsafe { GetForegroundWindow() } as H;
        // Between two windows there is no foreground for a moment. That is no reason to change anything.
        if fg != 0 { self.game = wins::fullscreen(fg, &self.mon) }
        self.follow_fullscreen();
        if !self.full && self.popups().is_empty() && wins::buried(self.layer.h) { self.to_front() }
    }
    fn popups(&self) -> Vec<H> { [self.start.as_ref().map(|s| s.layer.h), self.menu.as_ref().map(|m| m.layer.h), self.fly.as_ref().map(|f| f.layer.h)].into_iter().flatten().collect() }
    fn to_front(&mut self) {
        wins::raise(self.layer.h);
        if let Some(g) = &mut self.glass { g.stale() }
        for h in self.popups() { wins::raise(h) }
        self.dirty = true;
    }
    fn follow_fullscreen(&mut self) {
        // Plume's Start menu opened over a game brings the bar along, so other apps can be reached and closed.
        let f = self.game && self.popups().is_empty();
        if f == self.full { return }
        self.full = f;
        online::quiet(f);
        self.dirty = true;
        if f {
            self.preview = None; self.tip = None; self.drag = None; self.mouse = None; self.hot = None;
            // The glass is a window of its own. Left alone it would stay behind as a blurred strip over the game.
            if let Some(g) = &mut self.glass { g.hide() }
            unsafe { ShowWindow(self.layer.h as _, SW_HIDE); }
            self.trim_soon(1500);
        } else {
            self.trim_soon(20_000);
            unsafe { ShowWindow(self.layer.h as _, SW_SHOWNOACTIVATE); }
            self.to_front();
            // The clock and the rest stood still in the meantime.
            self.tick();
        }
    }
    /// Hears when the window in use changes size, so an app that goes full screen on its own is noticed right away.
    fn watch_fg(&mut self) {
        unsafe {
            if let Some(k) = self.size_hook.take() { UnhookWinEvent(k); }
            let p = wins::pid(self.fg);
            if p == 0 || p == std::process::id() { return }
            let k = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, std::ptr::null_mut(), Some(win_event), p, 0, WINEVENT_OUTOFCONTEXT);
            if !k.is_null() { self.size_hook = Some(k) }
        }
    }

    fn update_hide(&mut self) {
        let busy = self.mouse.is_some() || self.menu.is_some() || self.start.is_some() || self.preview.is_some() || self.drag.is_some() || self.fly.is_some() || self.tdrag.is_some();
        let want = !busy && match self.cfg.get(K::AutoHide) {
            0 => false,
            1 => true,
            _ => {
                let (r, b) = (win_rect(self.fg), self.rc(self.runs.first().map_or(0., |r| r.0), self.runs.last().map_or(0., |r| r.1), 0., self.px(K::Margin) + self.thick()));
                let (l, t) = (self.layer.x + b.x as i32, self.layer.y + b.y as i32);
                let desk = matches!(wins::class(self.fg).as_str(), "Progman" | "WorkerW" | "");
                !desk && unsafe { IsIconic(self.fg as _) } == 0 && r.left < l + b.w as i32 && r.right > l && r.top < t + b.h as i32 && r.bottom > t
            }
        };
        if want == self.want_hide { return }
        if want { unsafe { SetTimer(self.layer.h as _, T_HIDE, 420, None); } } else { unsafe { KillTimer(self.layer.h as _, T_HIDE); } self.want_hide = false; self.dirty = true }
    }

    // ---- actions ----
    fn play(&mut self, id: &str, fx: Fx) { if let Some(i) = self.find(id) { self.els[i].fx = Some((fx, 0.)); self.dirty = true } }
    fn poof(&mut self, id: &str) {
        if self.cfg.get(K::Close) != 4 { return }
        let Some(i) = self.find(id) else { return };
        let (m, c, s, col) = (self.els[i].c, self.px(K::Margin) + self.thick() / 2., self.px(K::IconSize), self.els[i].accent);
        for k in 0..16 {
            let a = k as f32 / 16. * std::f32::consts::TAU;
            let v = s * (1.1 + ((k * 7) % 5) as f32 * 0.22);
            self.parts.push(Particle { m: m + a.cos() * s * 0.2, c: c + a.sin() * s * 0.2, vm: a.cos() * v, vc: a.sin() * v, life: 1., size: s * (0.13 + ((k * 3) % 4) as f32 * 0.03), color: mix(0xffffffff, col | 0xff000000, (k % 3) as f32 * 0.35) });
        }
    }

    fn open_app(&mut self, id: &str) {
        let fx = Fx::Launch(self.cfg.get(K::Launch));
        let Some(g) = self.group(id) else { return };
        g.launched = Some(Instant::now());
        if g.id == FILES_ID {
            if g.wins.is_empty() { crate::files::open("") } else { crate::files::another() }
            return self.play(id, fx)
        }
        // The app may have been updated since the bar started.
        let new = crate::pkg::heal(&g.name, &g.launch, &g.exe);
        let moved = new.is_some() && g.pin;
        if let Some((l, e)) = new { g.launch = l; g.exe = e; g.icon = None }
        let l = g.launch.clone();
        spawn_launch(l, String::new());
        if moved { self.save_pins(); self.build() }
        self.play(id, fx);
    }

    fn click_app(&mut self, id: &str, new: bool) {
        let (fg, min) = (self.fg, self.cfg.on(K::ClickMin));
        let Some(g) = self.group(id) else { return };
        g.attention = false;
        if g.wins.is_empty() || new { return self.open_app(id) }
        let w = g.wins.clone();
        let at = w.iter().position(|h| *h == fg);
        let el = self.find(id);
        match at {
            Some(_) if w.len() == 1 && ghost::active(fg).is_none() => if min && unsafe { IsIconic(fg as _) } == 0 { self.minimize(fg) },
            Some(i) => self.show_window(w[(i + 1) % w.len()], el),
            None => self.show_window(w[0], el),
        }
        self.play(id, Fx::Click(self.cfg.get(K::Click)));
    }

    /// Restoring plays the minimize effect backwards before the real window returns.
    fn show_window(&mut self, h: H, el: Option<usize>) {
        // A second click while it is still moving turns it around on the spot.
        if let Some(open) = ghost::active(h) { return ghost::aim(h, !open) }
        if self.cfg.get(K::MinFx) != 0 && unsafe { IsIconic(h as _) } != 0 { return ghost::play(self.job(h, el), true, false) }
        wins::activate(h);
    }

    fn close_window(&mut self, h: H) {
        let k = self.cfg.get(K::WCloseFx);
        if k != 0 && !self.closing.iter().any(|c| c.src == h) {
            if let Some(g) = CloseGhost::new(h, k) {
                g.first_frame();
                wins::attr(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
                self.closing.push(g);
            }
        }
        wins::close(h);
    }

    fn exec(&mut self, c: Cmd) {
        match c {
            Cmd::Files(_) => open_settings_at(crate::ui::FILES_TAB),
            Cmd::None => {}
            Cmd::Launch(f, a) => {
                let id = self.groups.iter().find(|g| g.launch == f).map(|g| format!("app:{}", g.id));
                match id { Some(id) if a.is_empty() => self.open_app(&id), _ => spawn_launch(f, a) }
            }
            Cmd::Activate(h) => self.show_window(h, self.el_of(h)),
            Cmd::Page(t) => open_settings_at(t),
            Cmd::CloseWin(h) => self.close_window(h),
            Cmd::NewWindow(id) => self.open_app(&id),
            Cmd::Pin(id) => { if let Some(g) = self.group(&id) { g.pin = true; if let Some((l, e)) = crate::pkg::heal(&g.name, &g.launch, &g.exe) { g.launch = l; g.exe = e } } self.save_pins(); self.check_pins(true) }
            Cmd::Unpin(id) if is_files(&id) => { self.cfg.set(K::FilesOn, 0); self.cfg.tie_files(false); self.keep(); self.apply() }
            Cmd::Unpin(id) => { if let Some(g) = self.group(&id) { g.pin = false; g.look.clear(); g.icon = None } self.save_pins(); self.refresh() }
            Cmd::PinApp(n, l) => self.add_pin(Pin { name: n, launch: l, exe: String::new(), look: String::new() }),
            Cmd::CloseAll(id) => { let w = self.group(&id).map(|g| g.wins.clone()).unwrap_or_default(); for h in w { self.close_window(h) } }
            Cmd::EndTask(id) => { let w = self.group(&id).map(|g| g.wins.clone()).unwrap_or_default(); wins::end_task(&w) }
            Cmd::Folder(p) => if self.cfg.on(K::FilesOn) { crate::files::show(&p) } else { spawn_launch("explorer.exe".into(), format!("/select,\"{p}\"")) },
            Cmd::Settings => open_settings(),
            Cmd::Set(k, v) => { { let _held = hold(); self.cfg.take_looks(&Cfg::load()); self.cfg.set(k, v); self.cfg.save(); } self.apply() }
            // The layout may have changed while the menu was open.
            Cmd::Unbar(z, n, w) => if self.cfg.zones[z].get(n) == Some(&w) { self.cfg.zones[z].remove(n); self.cfg.tie_files(true); self.keep(); self.build() },
            Cmd::Divider(z, n) => if self.cfg.zones.iter().flatten().filter(|w| *w == "line").count() < MAX_SAME { let l = &mut self.cfg.zones[z]; l.insert((n + 1).min(l.len()), "line".into()); self.keep(); self.build() },
            Cmd::TaskMgr => spawn_launch("taskmgr.exe".into(), String::new()),
            Cmd::Desktop => send_keys(&[VK_LWIN, VK_D]),
            Cmd::Quit => unsafe { PostQuitMessage(0) },
            Cmd::Power(i) => power(i),
            Cmd::EditIcon(t) => crate::iconed::open(&t),
            Cmd::Widget(id, a) => self.widget_cmd(id, a),
            Cmd::Keys(k) => send_keys(&[k]),
            Cmd::Start(c) => {
                start::edit(&mut self.cfg, c);
                self.keep();
                self.sample();
                if let Some(s) = &mut self.start { s.refresh(&self.cfg) }
            }
        }
        self.dirty = true;
    }

    fn add_pin(&mut self, p: Pin) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.launch.eq_ignore_ascii_case(&p.launch) || same_app(&p.name, &p.launch, &p.exe, &g.exe)) { g.pin = true }
        else { self.groups.push(Group { id: p.launch.clone(), name: p.name, pin: true, launch: p.launch, exe: p.exe, look: p.look, wins: vec![], icon: None, accent: 0, attention: false, launched: None }) }
        self.save_pins();
        self.build();
    }

    fn toggle_start(&mut self) {
        if self.start.is_some() { self.menu = None; return self.close_start() }
        if self.closed_at.is_some_and(|t| t.elapsed().as_millis() < 200) { return }
        if self.cfg.get(K::StartMenu) == 1 { return send_keys(&[VK_LWIN]) }
        self.preview = None; self.tip = None; self.menu = None;
        let center = self.cfg.get(K::StartPlace) == 1;
        let m = self.near("start").map_or(self.length() / 2., |i| self.els[i].c);
        let (by_btn, mon) = (self.place(m, 12.), self.mon);
        let place = move |w: f32, h: f32| if center { (((mon.left + mon.right) as f32 - w) / 2., ((mon.top + mon.bottom) as f32 - h) / 2.) } else { by_btn(w, h) };
        let st = Start::new(&self.cfg, &self.desks.data, self.apps.clone(), self.s, self.dir(), self.layer.h, place);
        let h = st.layer.h;
        self.start = Some(st);
        self.sample();
        self.follow_fullscreen();
        wins::take_focus(h);
        self.dirty = true;
    }

    /// A right-click menu on top of the Start menu goes away on its own, and the Start menu keeps the keyboard.
    fn close_menu(&mut self) {
        if let (Some(_), Some(s)) = (&self.menu, &self.start) { wins::take_focus(s.layer.h); }
        self.menu = None;
        self.dirty = true;
    }
    fn close_start(&mut self) {
        self.start = None;
        self.sample();
        self.dirty = true;
        self.trim_soon(4000);
    }
    /// Runs what was chosen in the Start menu. Changing it, or the music, leaves it open.
    fn from_start(&mut self, c: Cmd) {
        if !matches!(c, Cmd::Keys(_) | Cmd::Start(_) | Cmd::PinApp(..)) { self.close_start() }
        self.exec(c);
        self.update_hide();
    }

    fn open_menu(&mut self, i: Option<usize>, m: f32) {
        self.preview = None; self.tip = None; self.start = None;
        let mut v = vec![];
        let mut at = m;
        if let Some(e) = i.map(|i| &self.els[i]).filter(|e| e.kind == Kind::App) {
            at = e.c;
            let id = e.id.clone();
            if let Some(g) = self.groups.iter().find(|g| app_id(&id) == g.id) {
                v.push(item("", g.name.clone(), Cmd::None));
                v.push(sep());
                for h in g.wins.iter().take(8) { v.push(item("\u{E737}", wins::title(*h), Cmd::Activate(*h))) }
                if !g.wins.is_empty() { v.push(sep()) }
                v.push(item("\u{E710}", if g.wins.is_empty() { "Open" } else { "New window" }, Cmd::NewWindow(id.clone())));
                if g.exe.contains(":\\") { v.push(item("\u{E838}", "Show in folder", Cmd::Folder(g.exe.clone()))) }
                if g.pin { v.push(item("\u{E70F}", "Edit icon", Cmd::EditIcon(if g.id == FILES_ID { "files".into() } else { g.launch.clone() }))) }
                if g.id == FILES_ID { v.push(item("\u{E713}", "Plume Files settings", Cmd::Files(crate::files::Do::Settings))) }
                v.push(if g.id == FILES_ID { item("\u{E738}", "Remove from bar", Cmd::Unpin(id.clone())) } else if g.pin { item("\u{E77A}", "Unpin from bar", Cmd::Unpin(id.clone())) } else { item("\u{E718}", "Pin to bar", Cmd::Pin(id.clone())) });
                if !g.wins.is_empty() { v.push(item("\u{E8BB}", if g.wins.len() > 1 { "Close all windows" } else { "Close window" }, Cmd::CloseAll(id.clone()))) }
                if g.wins.iter().any(|h| wins::owner(*h).is_some()) { v.push(item("\u{E74D}", "End task", Cmd::EndTask(id))) }
            }
        } else {
            let un = self.cfg.get(K::Unlocked);
            v.push(item("\u{E713}", "Plume settings", Cmd::Settings));
            // An item of the layout that was clicked itself can go from here, or get a divider next to it.
            if let Some((z, n, w)) = i.map(|i| &self.els[i]).and_then(|e| Some((e.zone, e.slot, self.cfg.zones.get(e.zone)?.get(e.slot)?.clone()))) {
                at = i.map_or(m, |i| self.els[i].c);
                let name = WIDGETS.iter().find(|k| k.0 == w).map_or(w.as_str(), |k| k.1);
                if w == "start" { v.push(item("\u{E70F}", "Edit icon", Cmd::EditIcon("start".into()))) }
                v.push(item("\u{E710}", "Add a divider after this", Cmd::Divider(z, n)));
                v.push(item("\u{E738}", format!("Remove from bar: {name}"), Cmd::Unbar(z, n, w)));
            }
            if self.on_bar("tray") { v.push(item("\u{E70E}", "Choose tray icons", Cmd::Page(LAYOUT_TAB))) }
            v.push(item(if un == 1 { "\u{E785}" } else { "\u{E72E}" }, if un == 1 { "Lock widget positions" } else { "Unlock widget positions" }, Cmd::Set(K::Unlocked, 1 - un)));
            v.push(sep());
            v.push(item("\u{E9D9}", "Task Manager", Cmd::TaskMgr));
            v.push(item("\u{E7F4}", "Show desktop", Cmd::Desktop));
            v.push(sep());
            v.push(item("\u{E7E8}", "Quit Plume", Cmd::Quit));
        }
        self.menu = Some(Menu::new(v, &self.cfg, self.s, self.dir(), self.place(at, 10.)));
        self.dirty = true;
    }

    fn open_preview(&mut self, gid: &str) {
        let Some(g) = self.groups.iter().find(|g| g.id == gid) else { return };
        let m = self.near(&format!("app:{gid}")).map_or(0., |i| self.els[i].c);
        self.tip = None;
        self.preview = Preview::new(gid, &g.wins, &self.cfg, self.s, self.vertical(), self.place(m, 10. + self.cfg.f(K::IconSize) * (self.cfg.f(K::Magnify) / 100. - 1.)));
    }

    fn show_tip(&mut self) {
        let Some(i) = self.hot.as_ref().and_then(|h| self.find(h)) else { return };
        let (id, kind, c) = (self.els[i].id.clone(), self.els[i].kind, self.els[i].c);
        let t = match kind {
            Kind::App => {
                let Some(g) = self.groups.iter().find(|g| app_id(&id) == g.id) else { return };
                if !g.wins.is_empty() && self.cfg.on(K::Preview) { let gid = g.id.clone(); return self.open_preview(&gid) }
                g.name.clone()
            }
            Kind::Tray => tray::icons().into_iter().find(|t| t.key() == plain(&id)).map(|t| t.tip).unwrap_or_default(),
            Kind::TrayMore => if self.fly.is_some() { return } else { "Show hidden icons" }.into(),
            Kind::Status => self.status_text(),
            Kind::Start => "Start".into(), Kind::Search => "Search".into(), Kind::TaskView => "Task view".into(), Kind::Desktop => "Show desktop".into(),
            Kind::Clock => "Notifications and calendar".into(),
            Kind::Visual => return,
            Kind::Weather => match &self.desks.data.weather { Some(w) => format!("{}\n{}, feels like {}", self.cfg.city, widgets::sky(w.code), widgets::deg(w.feels, self.desks.data.fahr)), None if self.cfg.loc.is_none() => "Click to pick your city".into(), None => "Weather is not available right now".into() },
            Kind::Media => match &self.desks.data.media { Some(m) => format!("{}\n{}\nClick to {}", m.title, m.artist, if m.playing { "pause" } else { "play" }), None => "Nothing playing".into() },
            _ => return,
        };
        self.tip_text(&t, c);
    }
    fn tip_text(&mut self, t: &str, m: f32) {
        if t.is_empty() { self.tip = None; return }
        self.tip = Some(tooltip(t, &self.cfg, self.s, self.place(m, 10. + self.cfg.f(K::IconSize) * (self.cfg.f(K::Magnify) / 100. - 1.) * self.mag)));
    }
    fn status_text(&self) -> String {
        let mut v = vec![match self.txt.net { 0 => "No internet".to_string(), 71 => "Wi-Fi connected".into(), _ => "Network connected".into() }];
        if let Some((n, m)) = self.txt.vol { v.push(if m { "Volume muted".into() } else { format!("Volume {n}%") }) }
        if let Some((n, c)) = self.txt.bat { v.push(format!("Battery {n}%{}", if c { ", charging" } else { "" })) }
        v.join("\n")
    }

    // ---- input ----
    fn bar_mouse(&mut self, m: f32, c: f32) {
        if self.want_hide || self.hide > 0.5 { self.mouse = Some((m, c)); self.update_hide(); self.dirty = true; return }
        self.mouse = Some((m, c));
        self.update_hide();
        let (s6, unlocked) = (6. * self.s, self.cfg.on(K::Unlocked));
        if self.tdrag.is_none() && self.cfg.on(K::Unlocked) {
            // Pulling a tray icon out of the bar lets it go to the pop-up as well.
            if let Some(d) = self.drag.as_ref().filter(|d| d.id.starts_with("tray:") && (m - d.start.0).hypot(c - d.start.1) > s6) {
                let (o, s) = (self.pt(d.start.0, d.start.1), (self.layer.x as f32, self.layer.y as f32));
                if let Some(icon) = tray::icons().into_iter().find(|i| i.key() == plain(&d.id)) { self.tdrag = Some(TDrag { icon, from_bar: true, start: (o.0 + s.0, o.1 + s.1), on: false, held: None, to: None }); self.drag = None }
            }
        }
        if self.tdrag.is_some() { let p = self.pt(m, c); return self.tray_drag(p.0 + self.layer.x as f32, p.1 + self.layer.y as f32) }
        if let Some(d) = &mut self.drag {
            d.now = (m, c);
            if !d.on && ((m - d.start.0).abs() > s6 || (c - d.start.1).abs() > s6 * 2.) && ((d.id.starts_with("app:") && !is_files(&d.id)) || (unlocked && !d.id.starts_with("tray:"))) { d.on = true; self.preview = None; self.tip = None }
            if d.on && d.id.starts_with("app:") && !is_files(&d.id) {
                // Live reorder: swap once the pointer passes a neighbour's center.
                let id = app_id(&d.id).to_string();
                let home = self.els.iter().find(|e| e.id == d.id).map(|e| (e.zone, e.slot));
                let from = self.groups.iter().position(|g| g.id == id);
                let to = self.els.iter().filter(|e| e.kind == Kind::App && !e.dying && Some((e.zone, e.slot)) == home && app_id(&e.id) != id).filter(|e| e.base < m).count();
                // Counted without the file explorer, which has a place of its own.
                let to = self.groups.iter().enumerate().filter(|g| g.1.id != FILES_ID).nth(to).map_or(usize::MAX, |g| g.0);
                if let Some(from) = from { if from != to && to < self.groups.len() { let g = self.groups.remove(from); self.groups.insert(to, g); self.build() } }
            }
            self.dirty = true;
            return;
        }
        let hot = self.hit(m, c).map(|i| self.els[i].id.clone());
        if hot != self.hot {
            self.hot = hot;
            self.tip = None;
            let had = self.preview.is_some();
            let same = self.preview.as_ref().is_some_and(|p| self.hot.as_deref().is_some_and(|h| h.starts_with("app:") && app_id(h) == p.gid));
            if !same {
                // Once previews are up, moving along the bar switches them quickly.
                unsafe { SetTimer(self.layer.h as _, T_HOVER, if had { 90 } else { self.cfg.get(K::PreviewMs) as u32 }, None); KillTimer(self.layer.h as _, T_LEAVE); }
                if had { let app = self.hot.as_ref().is_some_and(|h| h.starts_with("app:")); if !app { self.preview = None } }
            }
        }
        self.dirty = true;
    }

    fn release(&mut self, d: Drag) {
        unsafe { ReleaseCapture(); }
        let Some(i) = self.find(&d.id) else { return };
        if !d.on { return self.click(i) }
        if d.id.starts_with("app:") && !is_files(&d.id) {
            // Dragging a pinned, closed app well away from the bar removes it.
            if d.now.1 > self.px(K::Margin) + self.thick() * 2.2 { return self.exec(Cmd::Unpin(d.id)) }
            self.save_pins();
        } else if let Some((zone, idx, _)) = self.drop_spot(&d) {
            let (from, old) = (self.els[i].zone, self.els[i].slot);
            if old >= self.cfg.zones[from].len() { return }
            let w = self.cfg.zones[from].remove(old);
            let idx = if from == zone && old < idx { idx - 1 } else { idx };
            let n = self.cfg.zones[zone].len();
            self.cfg.zones[zone].insert(idx.min(n), w);
            self.keep();
            self.build();
        }
        self.dirty = true;
    }
    /// Nearest gap between widgets as (zone, index, position on the bar).
    fn drop_spot(&self, d: &Drag) -> Option<(usize, usize, f32)> {
        let me = self.els.iter().find(|e| e.id == d.id).map(|e| (e.zone, e.slot))?;
        let gap = self.px(K::Spacing) / 2.;
        let mut best: Option<(f32, (usize, usize, f32))> = None;
        for (z, ws) in self.cfg.zones.iter().enumerate() {
            for i in (0..ws.len()).filter(|i| (z, *i) != me) {
                let es: Vec<&El> = self.els.iter().filter(|e| (e.zone, e.slot) == (z, i) && !e.dying).collect();
                let (Some(a), Some(b)) = (es.first(), es.last()) else { continue };
                for (x, idx) in [(a.base - a.w / 2. - gap, i), (b.base + b.w / 2. + gap, i + 1)] {
                    let dist = (d.now.0 - x).abs();
                    if best.is_none_or(|b| dist < b.0) { best = Some((dist, (z, idx, x))) }
                }
            }
        }
        best.map(|b| b.1)
    }

    fn click(&mut self, i: usize) {
        let (id, kind) = (self.els[i].id.clone(), self.els[i].kind);
        self.preview = None; self.tip = None;
        let fx = Fx::Click(self.cfg.get(K::Click));
        match kind {
            Kind::App => { let shift = unsafe { GetKeyState(VK_SHIFT as i32) } < 0; self.click_app(&id, shift) }
            Kind::Start => { self.play(&id, fx); self.toggle_start() }
            Kind::Search => { self.play(&id, fx); if self.cfg.get(K::StartMenu) == 0 { self.toggle_start() } else { send_keys(&[VK_LWIN, VK_S]) } }
            Kind::TaskView => { self.play(&id, fx); send_keys(&[VK_LWIN, VK_TAB]) }
            Kind::Tray => if let Some(t) = tray::icons().iter().find(|t| t.key() == plain(&id)) { self.set_spot(); tray::click(t, WM_LBUTTONUP) },
            Kind::TrayMore => self.toggle_fly(),
            Kind::Status => send_keys(&[VK_LWIN, VK_A]),
            Kind::Clock => send_keys(&[VK_LWIN, VK_N]),
            Kind::Stats => self.exec(Cmd::TaskMgr),
            Kind::Desktop => self.exec(Cmd::Desktop),
            Kind::Media => send_keys(&[VK_MEDIA_PLAY_PAUSE]),
            Kind::Weather => open_settings_at(WIDGET_TAB),
            Kind::Line | Kind::Visual => {}
        }
        self.dirty = true;
    }
    fn set_spot(&self) { let (x, y) = cursor(); tray::SPOT.with(|s| s.set((x - 12, y - 12))) }

    fn bar_event(&mut self, e: Ev) {
        let (x, y) = e.xy();
        let (m, c) = self.unpt(x, y);
        match e.msg {
            WM_MOUSEMOVE => self.bar_mouse(m, c),
            WM_MOUSELEAVE => {
                if self.drag.is_some() || self.tdrag.is_some() { return }
                self.mouse = self.mouse.filter(|_| false);
                self.hot = None; self.tip = None;
                unsafe { KillTimer(self.layer.h as _, T_HOVER); if self.preview.is_some() { SetTimer(self.layer.h as _, T_LEAVE, 260, None); } }
                self.update_hide();
                self.dirty = true;
            }
            WM_LBUTTONDOWN => if let Some(i) = self.hit(m, c) {
                self.drag = Some(Drag { id: self.els[i].id.clone(), start: (m, c), now: (m, c), on: false });
                unsafe { SetCapture(self.layer.h as _); }
                self.dirty = true;
            },
            WM_LBUTTONUP if self.tdrag.is_some() => { let d = self.tdrag.take().unwrap(); unsafe { ReleaseCapture(); } if d.on { self.tray_drop(d) } }
            WM_LBUTTONUP => if let Some(d) = self.drag.take() { self.release(d) },
            WM_CAPTURECHANGED => { self.drag = None; self.cancel_tdrag(); self.dirty = true }
            WM_RBUTTONUP => {
                let i = self.hit(m, c);
                if let Some(e) = i.map(|i| &self.els[i]).filter(|e| e.kind == Kind::Tray) {
                    if let Some(t) = tray::icons().iter().find(|t| t.key() == plain(&e.id)) { self.set_spot(); self.tip = None; tray::click(t, WM_RBUTTONUP) }
                } else { self.open_menu(i, m) }
            }
            WM_MBUTTONUP => if let Some(i) = self.hit(m, c) {
                let id = self.els[i].id.clone();
                match self.els[i].kind {
                    Kind::App => match self.cfg.get(K::Middle) {
                        0 => self.click_app(&id, true),
                        1 => { self.preview = None; let fg = self.fg; if let Some(h) = self.group(&id).and_then(|g| if g.wins.contains(&fg) { Some(fg) } else { g.wins.first().copied() }) { self.close_window(h) } }
                        _ => {}
                    },
                    Kind::Status => { com::toggle_mute(); self.volume_changed(self.els[i].c) }
                    _ => {}
                }
            },
            WM_MOUSEWHEEL => {
                // Wheel coordinates are screen based. The last mouse position is already ours.
                let Some((m, c)) = self.mouse else { return };
                let i = self.hit(m, c);
                let app = i.filter(|i| self.els[*i].kind == Kind::App).map(|i| self.els[i].id.clone());
                if let Some(w) = app.and_then(|id| self.group(&id).map(|g| g.wins.clone())).filter(|w| w.len() > 1) {
                    let at = w.iter().position(|h| *h == self.fg).map_or(0, |p| (p as i32 - e.wheel().signum() as i32).rem_euclid(w.len() as i32) as usize);
                    self.show_window(w[at], i);
                } else if self.cfg.get(K::Scroll) == 1 { com::change_volume((e.wheel() * 2.) as i32); self.volume_changed(m) }
            }
            WM_DROPFILES => unsafe {
                let mut b = [0u16; 600];
                let n = DragQueryFileW(e.wp as _, u32::MAX, std::ptr::null_mut(), 0);
                for i in 0..n.min(10) {
                    DragQueryFileW(e.wp as _, i, b.as_mut_ptr(), 600);
                    let p = unwide(&b);
                    let l = p.to_lowercase();
                    if l.ends_with(".exe") || l.ends_with(".lnk") || l.ends_with(".url") { self.add_pin(Self::pin_from_file(&p)) }
                }
                DragFinish(e.wp as _);
            },
            WM_TIMER => match e.wp {
                T_TRIM => self.tidy(),
                T_TICK => self.tick(),
                T_FULL => { unsafe { KillTimer(self.layer.h as _, T_FULL); } self.check_fullscreen(); self.update_hide() }
                T_SHELL => { self.late = true; self.meet_shell() }
                T_REFRESH => { unsafe { KillTimer(self.layer.h as _, T_REFRESH); } self.refresh() }
                T_HOVER => { unsafe { KillTimer(self.layer.h as _, T_HOVER); } if self.menu.is_none() && self.start.is_none() && self.drag.is_none() && self.mouse.is_some() { self.show_tip() } }
                T_HIDE => { unsafe { KillTimer(self.layer.h as _, T_HIDE); } if self.mouse.is_none() && self.menu.is_none() && self.start.is_none() && self.preview.is_none() { self.want_hide = true; self.dirty = true } }
                T_DEMO => { unsafe { KillTimer(self.layer.h as _, T_DEMO); } let h = std::mem::take(&mut self.demo_win); if ghost::active(h) != Some(true) { self.show_window(h, self.el_of(h)) } }
                T_LEAVE => {
                    unsafe { KillTimer(self.layer.h as _, T_LEAVE); }
                    let (x, y) = cursor();
                    let over = self.preview.as_ref().is_some_and(|p| { let r = win_rect(p.h); x >= r.left && x < r.right && y >= r.top && y < r.bottom });
                    if !over && self.mouse.is_none() { self.preview = None; self.update_hide() }
                }
                _ => {}
            },
            M_RELOAD if e.wp == 1 => { self.cfg.reload(); crate::fonts::choose(self.cfg.get(K::Font), self.cfg.get(K::MenuFont)); self.sync_widgets(); self.sizes() }
            // Sound started or stopped, or new weather or a new track arrived.
            M_PINS => self.fix_pins(),
            M_UPDATE => {
                // The updater that started this version may still have held the old file when the bar came up.
                crate::setup::tidy();
                match e.wp {
                    1 => self.upd = crate::update::worth_asking().filter(|v| *v != self.asked),
                    // No connection yet, which is common right after sign-in.
                    2 => self.upd_at = self.ticks + 300,
                    _ => {}
                }
            }
            M_WIDGET if e.wp == 1 => { self.desks.draw(&self.cfg, true); self.dirty = true }
            M_WIDGET => { self.sample(); self.desks.draw(&self.cfg, false); self.sizes() }
            M_RELOAD => { self.cfg.reload(); crate::fonts::choose(self.cfg.get(K::Font), self.cfg.get(K::MenuFont)); self.apply(); self.tick(); self.build(); if let Some(s) = &mut self.start { s.refresh(&self.cfg) } self.trim_soon(4000) }
            M_DEMO if [K::MinFx, K::MinMs, K::OpenMs].iter().any(|k| *k as usize == e.wp) => {
                let h = e.lp;
                if self.demo_win != 0 || wins::class(h) != SETTINGS || unsafe { IsIconic(h as _) } != 0 || ghost::active(h).is_some() { return }
                self.demo_win = h;
                self.minimize(h);
                unsafe { SetTimer(self.layer.h as _, T_DEMO, self.cfg.get(K::MinMs) as u32 + 500, None); }
            }
            M_ALIGN => self.align(e.wp as u32, (e.lp >> 8) as u32, (e.lp & 255) as u32),
            M_DEMO => self.demo(e.wp),
            M_QUIT | WM_ENDSESSION if e.msg == M_QUIT || e.wp != 0 => unsafe { PostQuitMessage(0) },
            M_WINKEY if e.wp == 1 => crate::files::open(""),
            M_WINKEY | M_START => self.toggle_start(),
            M_APPS => { if let Some(s) = &mut self.start { s.loaded(); self.apps = s.apps.clone(); self.dirty = true } }
            M_APPBAR => match e.wp as u32 { ABN_FULLSCREENAPP => self.check_fullscreen(), ABN_POSCHANGED => {}, _ => {} },
            WM_DISPLAYCHANGE | WM_DPICHANGED => self.apply(),
            m if m == self.shell_msg => if e.wp as u32 & 0xffff == 0x8006 {
                let id = self.groups.iter_mut().find(|g| g.wins.contains(&e.lp)).map(|g| { let first = !g.attention; g.attention = true; (format!("app:{}", g.id), first) });
                if let Some((id, true)) = id { if let Some(i) = self.find(&id) { self.els[i].attn = 5; self.dirty = true } }
            },
            // Explorer restarted and brought its taskbar back.
            m if m == self.created_msg && self.tray.is_none() => { self.late = true; self.meet_shell() }
            m if m == self.created_msg => if self.cfg.on(K::HideNative) && wins::native_bars().iter().any(|h| unsafe { IsWindowVisible(*h as _) } != 0) { self.appbar = false; self.apply() },
            _ => {}
        }
    }
    fn volume_changed(&mut self, m: f32) { self.txt.vol = com::volume(); let t = self.status_text(); let l = t.lines().find(|l| l.starts_with("Volume")).unwrap_or("").to_string(); self.tip_text(&l, m); self.dirty = true }

    fn window_event(&mut self, ev: u32, h: H) {
        match ev {
            EVENT_SYSTEM_FOREGROUND => {
                let own = [Some(self.layer.h), self.menu.as_ref().map(|m| m.layer.h), self.start.as_ref().map(|s| s.layer.h), self.fly.as_ref().map(|f| f.layer.h)].contains(&Some(h));
                // Old news about a menu that has closed since.
                if !own && unsafe { IsWindow(h as _) } == 0 { return self.check_fullscreen() }
                if !own {
                    if self.menu.take().is_some() | self.start.take().is_some() { self.closed_at = Some(Instant::now()); self.sample(); self.trim_soon(4000) }
                    let old = std::mem::replace(&mut self.fg, h);
                    self.watch_fg();
                    self.note_rect(old);
                    self.note_rect(h);
                    for g in &mut self.groups { if g.wins.contains(&h) { g.attention = false } }
                    if self.cfg.get(K::WinBorder) != 0 { for g in &self.groups { for w in &g.wins { if *w == h || *w == old { wins::style_window(*w, &self.cfg, *w == h, self.hue, true) } } } }
                    if self.cfg.get(K::Labels) == 2 { self.build() }
                }
                self.check_fullscreen();
                self.update_hide();
                self.stack_widgets();
                self.dirty = true;
            }
            EVENT_OBJECT_LOCATIONCHANGE => if h == self.fg { unsafe { SetTimer(self.layer.h as _, T_FULL, 90, None); } },
            EVENT_SYSTEM_MINIMIZESTART => {
                let el = self.el_of(h);
                if self.cfg.get(K::MinFx) != 0 && el.is_some() && ghost::active(h).is_none() { ghost::play(self.job(h, el), false, false) }
                if self.fg == h { self.fg = 0 }
                self.update_hide();
                self.dirty = true;
            }
            EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE => {
                for c in &mut self.closing { if c.src == h && !c.armed { c.arm(); self.dirty = true } }
                if self.cache.contains_key(&h) { self.soon() }
            }
            EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED | EVENT_OBJECT_CLOAKED => {
                if self.cfg.on(K::HideNative) && wins::class(h).starts_with("Shell_") { wins::rehide_native() }
                if unsafe { GetAncestor(h as _, GA_ROOT) } as H == h { self.soon() }
            }
            _ => {}
        }
    }
    fn soon(&self) { unsafe { SetTimer(self.layer.h as _, T_REFRESH, 45, None); } }

    fn demo(&mut self, k: usize) {
        let k = |x: K| k == x as usize;
        let c = &self.cfg;
        let fx = if k(K::Click) { Fx::Click(c.get(K::Click)) } else if k(K::Launch) { Fx::Launch(c.get(K::Launch)) } else if k(K::Attention) { Fx::Launch(c.get(K::Attention)) }
            else if k(K::Open) || k(K::Intro) { Fx::Open(c.get(K::Open)) } else if k(K::Close) { Fx::Close(c.get(K::Close)) }
            else if k(K::BarFx) { self.bar_demo = 1.1; self.dirty = true; return } else { return };
        let mut n = 0.;
        for e in self.els.iter_mut().filter(|e| e.kind == Kind::App && !e.dying) { e.fx = Some((fx, -0.12 * n)); e.then_open = matches!(fx, Fx::Close(_)); n += 1. }
        if k(K::Close) { let ids: Vec<String> = self.els.iter().filter(|e| e.kind == Kind::App).map(|e| e.id.clone()).collect(); for i in ids { self.poof(&i) } }
        self.dirty = true;
    }

    /// 1: the Windows key opens Plume's Start menu, 2: Windows key + E opens the file explorer, 3: both.
    fn set_winkey(&mut self, what: i32) {
        KEYS.store(what as u8, std::sync::atomic::Ordering::Relaxed);
        let on = what != 0;
        if on == (self.winkey != 0) { return }
        if on { self.winkey = winkey_thread(self.layer.h) } else { unsafe { PostThreadMessageW(self.winkey, WM_QUIT, 0, 0); } self.winkey = 0 }
    }

    // ---- frame ----
    fn step(&mut self, dt: f32) {
        let a = dt * self.cfg.f(K::Speed) / 100.;
        self.time += a;
        let mut mv = false;
        let dragging = self.drag.as_ref().is_some_and(|d| d.on);
        mv |= approach(&mut self.mag, if self.mouse.is_some() && !dragging { 1. } else { 0. }, 13., a);
        if self.bar_demo > 0. { self.bar_demo -= dt; mv = true }
        let hidden = self.want_hide || self.bar_demo > 0.4;
        mv |= approach(&mut self.hide, hidden as i32 as f32, 11., a);
        let (fg, hover_fx, h_px) = (self.fg, self.cfg.get(K::Hover), self.cfg.get(K::Attention));
        let mut reopen = vec![];
        for e in &mut self.els {
            let g = if e.kind == Kind::App { self.groups.iter().find(|g| app_id(&e.id) == g.id) } else { None };
            let hot = self.hot.as_deref() == Some(&e.id) && !dragging;
            mv |= approach(&mut e.hover, hot as i32 as f32, 16., a);
            mv |= hot && hover_fx == 4;
            mv |= approach(&mut e.run, g.is_some_and(|g| !g.wins.is_empty()) as i32 as f32, 12., a);
            mv |= approach(&mut e.act, g.is_some_and(|g| g.wins.contains(&fg)) as i32 as f32, 14., a);
            mv |= approach(&mut e.press, (self.drag.as_ref().is_some_and(|d| d.id == e.id && !d.on)) as i32 as f32, 28., a);
            if e.slide.abs() < 0.4 { e.slide = 0. } else { e.slide *= (-13. * a).exp(); mv = true }
            let fading = e.fx.is_some_and(|f| f.1 < 0.45);
            if !(e.dying && fading) { mv |= approach(&mut e.grow, if e.dying { 0. } else { 1. }, 12., a) }
            if e.attn > 0 && e.fx.is_none() { e.attn -= 1; e.fx = Some((Fx::Launch(h_px), 0.)) }
            if let Some((fx, t)) = &mut e.fx {
                mv = true;
                *t += a / duration(*fx);
                if *t >= 1. {
                    let again = matches!(fx, Fx::Launch(k) if *k != 0) && g.is_some_and(|g| g.launched.is_some());
                    if again { *t -= 1. } else { if e.then_open { reopen.push(e.id.clone()) } e.fx = None; e.then_open = false }
                }
            }
        }
        for id in reopen { self.play(&id, Fx::Open(self.cfg.get(K::Open))) }
        self.els.retain(|e| !(e.dying && e.fx.is_none() && e.grow < 0.02));
        for p in &mut self.parts { p.m += p.vm * a; p.c += p.vc * a; p.vm *= (-3. * a).exp(); p.vc *= (-3. * a).exp(); p.life -= a * 1.9 }
        self.parts.retain(|p| p.life > 0.);
        mv |= !self.parts.is_empty();
        self.moving = mv;
    }

    fn draw(&mut self) {
        self.layout();
        self.fit_widgets();
        let mut cv = std::mem::replace(&mut self.layer.cv, Canvas::new(1, 1));
        // Geometry helpers read the canvas size, so draw against a detached copy of it.
        let (w, h) = (cv.w as f32, cv.h as f32);
        let pos = self.pos();
        let pt = |m: f32, c: f32| match pos { 0 => (m, h - c), 1 => (m, c), 2 => (c, m), _ => (w - c, m) };
        let rc = |m0: f32, m1: f32, c0: f32, c1: f32| { let (a, b) = (pt(m0, c0), pt(m1, c1)); R::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs()) };
        let (s, i, mar, thick, v) = (self.s, self.px(K::IconSize), self.px(K::Margin), self.thick(), self.vertical());
        let (padc, bh) = (self.px(K::PadCross), self.cfg.f(K::BounceH) / 100.);
        let mode = self.cfg.get(K::BarFx);
        let off = if mode == 0 { -(mar + thick + self.px(K::Shadow) + 4.) * self.hide } else { 0. };
        let shrink = if mode == 2 { 1. - self.hide } else { 1. };
        let m0 = mar + off;
        cv.clear(0);

        let rad = self.radius();
        let runs = self.runs.clone();
        let skin = Skin::of(&self.cfg, s).sideways(v);
        for (a, b) in &runs {
            let (mid, half) = ((a + b) / 2., (b - a) / 2. * shrink);
            if half < 1. { continue }
            let r = rc(mid - half, mid + half, m0, m0 + thick);
            cv.shadow(r, rad, self.px(K::Shadow), ((self.cfg.f(K::ShadowA) * 2.55) as u32) << 24);
            skin.paint(&mut cv, r, rad);
        }

        let text = self.cfg.color(K::Text);
        let f = font(self.px(K::FontSize));
        let (ind, inds) = (self.cfg.get(K::Indicator), self.px(K::IndSize));
        let dragging = self.drag.as_ref().filter(|d| d.on).map(|d| (d.id.clone(), d.now));
        let order: Vec<usize> = (0..self.els.len()).filter(|k| dragging.as_ref().is_none_or(|d| d.0 != self.els[*k].id)).chain(dragging.iter().filter_map(|d| self.find(&d.0))).collect();
        let mid_run = |c: f32| if shrink < 1. { let r = runs.iter().min_by(|a, b| ((a.0 + a.1) / 2. - c).abs().total_cmp(&((b.0 + b.1) / 2. - c).abs())).copied().unwrap_or((c, c)); let m = (r.0 + r.1) / 2.; m + (c - m) * shrink } else { c };
        for k in order {
            let e = &self.els[k];
            let held = dragging.as_ref().filter(|d| d.0 == e.id).map(|d| d.1);
            let mut c = mid_run(held.map_or(e.c, |h| h.0));
            let lift = held.map_or(0., |h| (h.1 - mar - thick / 2.).max(-thick * 0.2).min(self.depth() - thick));
            let sz = i * e.sc * shrink;
            let mut x = hover(self.cfg.get(K::Hover), e.hover, self.time);
            if let Some((fx, t)) = e.fx { x = x.then(eval(fx, t, bh)) }
            let p = 1. - 0.08 * e.press;
            let xa = x.alpha * if held.is_some() { 0.85 } else { 1. } * e.grow.min(1.);
            let full_w = (e.w + (e.sc - 1.) * i) * shrink;
            let base_c = m0 + padc + sz / 2.;
            let ic = base_c + (x.up * sz) + lift;
            let g = if e.kind == Kind::App { self.groups.iter().find(|g| app_id(&e.id) == g.id) } else { None };

            // Tile behind the element.
            let tile = (self.px(K::Spacing) / 2.).min(padc * 0.62).max(0.);
            let (tc0, tc1) = if e.kind == Kind::App { (base_c - sz / 2. - tile, base_c + sz / 2. + tile) } else { (m0 + padc * 0.35, m0 + thick - padc * 0.35) };
            let r = rc(c - full_w / 2. - tile, c + full_w / 2. + tile, tc0, tc1);
            let tr = self.px(K::TileRadius);
            if e.kind != Kind::Line {
                cv.rrect(r, tr, with_alpha(self.cfg.color(K::ActiveTile), e.act * xa));
                cv.rrect(r, tr, with_alpha(self.cfg.color(K::HoverTile), e.hover * xa));
            }

            let ic_color = if self.cfg.on(K::IndAuto) && e.accent != 0 { e.accent } else { self.cfg.color(K::IndColor) };
            if x.glow > 0.01 { let q = pt(c, ic); cv.glow(q.0, q.1, sz * 1.05, sz * 1.05, with_alpha(ic_color, 0.75 * x.glow)) }

            match e.kind {
                Kind::App | Kind::Tray => {
                    let label = full_w - sz;
                    if e.kind == Kind::App && label > 4. {
                        if let Some(g) = g { cv.text(rc(c - full_w / 2. + sz + 8. * s, c + full_w / 2., m0, m0 + thick), &g.name, f, with_alpha(text, xa), 0, 1) }
                        c -= label / 2.;
                    }
                    let alert = g.is_some_and(|g| g.attention);
                    // Indicator sits between the icon and the screen edge.
                    if e.run > 0.01 && ind > 0 {
                        let col = with_alpha(if alert { 0xFFFFA22E } else { ic_color }, e.run * xa * (0.62 + 0.38 * e.act));
                        let n = g.map_or(1, |g| g.wins.len()).clamp(1, 3) as f32;
                        // Where it sits by itself, and how far it is moved toward the icon.
                        let near = self.cfg.f(K::IndNear) / 100.;
                        let slide = |from: f32, to: f32| from + (to - from).max(0.) * near;
                        let cc = slide(m0 + (padc * 0.5).max(inds / 2. + 1.), m0 + padc - inds / 2.);
                        match ind {
                            1 => for q in 0..n as i32 { let p = pt(c + (q as f32 - (n - 1.) / 2.) * inds * 1.7, cc); cv.circle(p.0, p.1, inds / 2., col) },
                            2 => { let y = slide(m0, m0 + padc - inds * 0.75); cv.rrect(rc(c - sz * 0.5 - tile, c + sz * 0.5 + tile, y, y + inds * 0.75), 0., col) }
                            3 => { let l = inds + (sz * 0.42 - inds).max(0.) * (0.25 + 0.75 * e.act); cv.rrect(rc(c - l / 2., c + l / 2., cc - inds / 2., cc + inds / 2.), inds / 2., col) }
                            4 => {
                                // Its middle stops at the icon's edge: any further and the icon would cover the light.
                                let p = pt(c, slide(m0 + inds * 0.4, m0 + padc - inds * 0.3));
                                let (a, b) = (sz * (0.62 + 0.18 * near), inds * (3.4 + near)); cv.glow(p.0, p.1, if v { b } else { a }, if v { a } else { b }, col) }
                            _ => cv.stroke(r, tr, (inds * 0.5).max(1.), col),
                        }
                    }
                    if let Some(im) = &e.icon {
                        let (small, cc) = if e.kind == Kind::Tray { ((16. * s).round().min(i) * p, m0 + thick / 2. + x.up * sz) } else { (sz * p, ic) };
                        let q = pt(c + x.side * sz, cc);
                        // Squash along the bar's own axes, whichever edge it is on.
                        let (bw, bh2) = if v { (small * x.sy, small * x.sx) } else { (small * x.sx, small * x.sy) };
                        // Squashed icons keep their feet on the ground.
                        let q = if x.sy < 1. && matches!(e.fx, Some((Fx::Click(1 | 2) | Fx::Launch(1 | 5) | Fx::Open(6), _))) { let d = small * (1. - x.sy) / 2.; match pos { 0 => (q.0, q.1 + d), 1 => (q.0, q.1 - d), 2 => (q.0 - d, q.1), _ => (q.0 + d, q.1) } } else { q };
                        // At rest, sit exactly on whole pixels so the icon is shown untouched.
                        let still = e.fx.is_none() && (e.kind == Kind::Tray || (self.mag == 0. && e.hover == 0.)) && e.press == 0. && e.slide == 0. && shrink == 1. && held.is_none();
                        let (q, bw, bh2) = if still { let (w, h) = (bw.round(), bh2.round()); (((q.0 - w / 2.).round() + w / 2., (q.1 - h / 2.).round() + h / 2.), w, h) } else { (q, bw, bh2) };
                        let mut b = Blit::at(q.0, q.1, bw, bh2);
                        b.rot = x.rot; b.alpha = xa; b.burn = x.burn;
                        if x.shatter > 0. {
                            for n in 0..25 {
                                let (gx, gy) = ((n % 5) as f32, (n / 5) as f32);
                                let (dx, dy) = ((gx - 2.) / 2., (gy - 2.) / 2.);
                                let t = x.shatter;
                                let jit = ((n * 31) % 7) as f32 / 7.;
                                let mut q2 = Blit::at(q.0 + (gx - 2.) * bw / 5. + dx * small * 0.7 * t, q.1 + (gy - 2.) * bh2 / 5. + (dy * 0.6 - 0.3) * small * t + small * t * t * (0.6 + jit * 0.4), bw / 5. * (1. - 0.4 * t), bh2 / 5. * (1. - 0.4 * t));
                                q2.rot = (jit - 0.5) * 7. * t; q2.alpha = xa;
                                q2.src = [gx / 5., gy / 5., (gx + 1.) / 5., (gy + 1.) / 5.];
                                cv.image(im, q2);
                            }
                        } else { cv.image(im, b) }
                    } else if let Some(g) = g.filter(|_| x.shatter == 0. && x.burn == 0.) {
                        // No icon to be found, for example after the app was removed: a tile with its first letter instead of a gap.
                        let (q, z) = (pt(c + x.side * sz, ic), sz * p * 0.86);
                        cv.rrect(R::new(q.0 - z / 2., q.1 - z / 2., z, z), z * 0.24, with_alpha(text, 0.16 * xa));
                        let t: String = g.name.chars().take(1).flat_map(char::to_uppercase).collect();
                        cv.text(R::new(q.0 - z / 2., q.1 - z / 2., z, z), &t, bold(z * 0.5), with_alpha(text, 0.85 * xa), 1, 1);
                    }
                }
                Kind::Start | Kind::Search | Kind::TaskView => {
                    let q = pt(c + x.side * sz, ic);
                    let (gw, gh) = (sz * 0.56 * p * x.sx.abs(), sz * 0.56 * p * x.sy);
                    let col = with_alpha(text, xa);
                    if e.kind != Kind::Start {
                        let gl = if e.kind == Kind::Search { "\u{E721}" } else { "\u{E7C4}" };
                        cv.text(R::new(q.0 - sz, q.1 - sz, sz * 2., sz * 2.), gl, glyph((sz * 0.52 * p * x.sy.min(x.sx.abs().max(0.2))).round()), col, 1, 1);
                    } else if let Some(im) = &self.start_im {
                        cv.image(im, Blit { rot: x.rot, alpha: xa, ..Blit::at(q.0, q.1, sz * p * x.sx, sz * p * x.sy) });
                    } else { looks::classic(&mut cv, self.cfg.get(K::StartIcon), q, gw, gh, x.rot, s, col) }
                }
                Kind::Visual => {
                    let r = rc(c - e.w * shrink / 2., c + e.w * shrink / 2., m0 + thick * 0.18, m0 + thick * 0.82);
                    // The bar stands on its side at the left and right edges, but the bars still rise upwards.
                    let n = (r.w / (6. * s)) as usize;
                    widgets::visual(&mut cv, r, self.cfg.get(K::BarViz), n, 1., self.cfg.color(K::BarViz1), self.cfg.color(K::BarViz2), &self.desks.data.spec, s);
                }
                Kind::Weather => {
                    let q = i * 0.8;
                    let (code, day) = self.desks.data.weather.as_ref().map_or((3, true), |w| (w.code, w.day));
                    let t = self.weather_text();
                    if v { let p = pt(c, m0 + thick / 2.); widgets::weather_icon(&mut cv, p.0, p.1 - 7. * s, q * 0.8, code, day, 0xFF6FB1FF); cv.text(R::new(p.0 - thick / 2., p.1 + q * 0.25, thick, 18. * s), &t, f, with_alpha(text, xa), 1, 1) }
                    else { let p = pt(c - e.w / 2. + q / 2., m0 + thick / 2.); widgets::weather_icon(&mut cv, p.0, p.1, q, code, day, 0xFF6FB1FF); cv.text(rc(c - e.w / 2. + q + 6. * s, c + e.w / 2. + 2. * s, m0, m0 + thick), &t, f, with_alpha(text, xa * shrink), 0, 1) }
                }
                Kind::Media => {
                    let on = self.desks.data.media.as_ref().is_some_and(|m| m.playing);
                    let gl = if self.desks.data.media.is_none() { "\u{E8D6}" } else if on { "\u{E769}" } else { "\u{E768}" };
                    let a = if v { c } else { c - e.w / 2. + 12. * s };
                    let z = pt(a, m0 + thick / 2.);
                    cv.text(R::new(z.0 - 14. * s, z.1 - 14. * s, 28. * s, 28. * s), gl, glyph(16. * s), with_alpha(text, xa), 1, 1);
                    if !v { cv.text(rc(a + 16. * s, c + e.w / 2. + 2. * s, m0, m0 + thick), &self.media_txt, f, with_alpha(text, xa * shrink), 0, 1) }
                }
                Kind::Line => cv.rrect(rc(c - s.max(1.) / 2., c + s.max(1.) / 2., m0 + thick * 0.24, m0 + thick * 0.76), 0., with_alpha(text, 0.22 * shrink)),
                Kind::Desktop => cv.rrect(rc(c - 1.5 * s, c + 1.5 * s, m0 + thick * 0.3, m0 + thick * 0.7), 1.5 * s, with_alpha(text, 0.35 + 0.5 * e.hover)),
                Kind::TrayMore => cv.text(rc(c - 12. * s, c + 12. * s, m0, m0 + thick), ["\u{E70E}", "\u{E70D}", "\u{E76C}", "\u{E76B}"][(pos as usize) ^ self.fly.is_some() as usize], glyph(11. * s), with_alpha(text, xa * 0.85), 1, 1),
                Kind::Status => {
                    let mut gl = vec![match self.txt.net { 0 => "\u{F384}", 71 => "\u{E701}", _ => "\u{E839}" }.to_string()];
                    if let Some((n, m)) = self.txt.vol { gl.push(if m { "\u{E74F}" } else { match n { 0 => "\u{E992}", 1..=33 => "\u{E993}", 34..=66 => "\u{E994}", _ => "\u{E995}" } }.into()) }
                    if let Some((n, ch)) = self.txt.bat { let k = (n / 10).clamp(0, 10) as u32; gl.push(char::from_u32(if k == 10 { if ch { 0xEA93 } else { 0xE83F } } else { (if ch { 0xE85A } else { 0xE850 }) + k }).unwrap_or(' ').to_string()) }
                    let n = gl.len() as f32;
                    for (q, g) in gl.iter().enumerate() { let a = c + (q as f32 - (n - 1.) / 2.) * 24. * s * shrink; cv.text(rc(a - 14. * s, a + 14. * s, m0, m0 + thick), g, glyph(16. * s), with_alpha(text, xa), 1, 1) }
                }
                Kind::Clock | Kind::Stats => {
                    let r = rc(c - e.w * shrink / 2., c + e.w * shrink / 2., m0, m0 + thick);
                    let col = with_alpha(text, xa * shrink * shrink);
                    let (a, b) = if e.kind == Kind::Clock { (&self.txt.clock, &self.txt.date) } else { (&self.txt.cpu, &self.txt.ram) };
                    let lh = self.px(K::FontSize) * 1.3;
                    if v {
                        let l: Vec<String> = if e.kind == Kind::Clock { a.split([':', ' ']).map(String::from).collect() } else { vec![a.replace("CPU ", ""), b.replace("RAM ", "")] };
                        for (q, t) in l.iter().enumerate() { cv.text(R::new(r.x, r.y + q as f32 * lh, r.w, lh), t, f, col, 1, 1) }
                    } else if b.is_empty() { cv.text(r, a, f, col, 1, 1) }
                    else if self.two_lines() {
                        let al = if e.kind == Kind::Clock && e.zone > 0 { 2 } else { 0 };
                        cv.text(R::new(r.x, r.y + r.h / 2. - lh, r.w, lh), a, f, col, al, 1);
                        cv.text(R::new(r.x, r.y + r.h / 2., r.w, lh), b, f, with_alpha(col, 0.78), al, 1);
                    } else { cv.text(r, a, f, col, 0, 1); cv.text(r, b, f, with_alpha(col, 0.78), 2, 1) }
                }
            }
        }
        for p in &self.parts { let q = pt(p.m, p.c + off); cv.circle(q.0, q.1, p.size * p.life.sqrt(), with_alpha(p.color, p.life * 0.8)) }
        if let Some(d) = self.drag.as_ref().filter(|d| d.on && (!d.id.starts_with("app:") || is_files(&d.id))) {
            if let Some((_, _, x)) = self.drop_spot(d) { cv.rrect(rc(x - 1.5 * s, x + 1.5 * s, m0 + 5. * s, m0 + thick - 5. * s), 1.5 * s, self.cfg.color(K::IndColor)) }
        }
        if let Some((T_BAR, n)) = self.tdrag.as_ref().and_then(|d| d.to) {
            let me = self.tdrag.as_ref().unwrap().icon.key();
            let es: Vec<&El> = self.els.iter().filter(|e| e.kind == Kind::Tray && !e.dying && !e.id.contains(COPY) && e.id != me).collect();
            let gap = self.px(K::Spacing) / 2.;
            let x = match (es.get(n), es.last().copied().or_else(|| self.find("traymore").map(|i| &self.els[i]))) { (Some(e), _) => Some(e.c - e.w / 2. - gap), (_, Some(e)) => Some(e.c + e.w / 2. + gap), _ => None };
            if let Some(x) = x { cv.rrect(rc(x - 1.5 * s, x + 1.5 * s, m0 + 5. * s, m0 + thick - 5. * s), 1.5 * s, self.cfg.color(K::IndColor)) }
        }
        // While hidden, a nearly invisible line on the edge catches the pointer.
        if self.want_hide || self.hide > 0.01 { cv.rrect(rc(0., self.length(), 0., 2.), 0., 0x01000000) }
        self.layer.cv = cv;
        let al = if mode == 1 { 1. - self.hide } else { 1. };
        // Fully faded windows stop receiving the mouse, so never go all the way to zero.
        self.layer.present(0, 0, if mode == 1 { al.max(0.004) } else { 1. });
        self.place_glass(off, mode != 1 || al > 0.5);
    }
}

impl Handler for App {
    fn event(&mut self, e: Ev) {
        if e.msg == M_WINEVENT { return self.window_event(e.wp as u32, e.h) }
        if e.msg == M_TRAY { return self.build() }
        if e.h == self.layer.h { return self.bar_event(e) }
        if let Some(i) = self.desks.all.iter().position(|d| d.layer.h == e.h) { return self.widget_event(i, e) }
        let (x, y) = e.xy();
        if self.fly.as_ref().is_some_and(|f| f.layer.h == e.h) { return self.fly_event(e) }
        if self.menu.as_ref().is_some_and(|m| m.layer.h == e.h) {
            let m = self.menu.as_mut().unwrap();
            let mut run = None;
            match e.msg {
                WM_MOUSEMOVE => { let h = m.at(y); if h != m.hover { m.hover = h; self.dirty = true } }
                WM_MOUSELEAVE => { m.hover = -1; self.dirty = true }
                WM_LBUTTONUP => { m.hover = m.at(y); run = m.items.get(m.hover as usize).map(|i| i.cmd.clone()).filter(|c| !matches!(c, Cmd::None)) }
                WM_KEYDOWN => match e.wp as u16 {
                    VK_ESCAPE => return self.close_menu(),
                    VK_DOWN => { m.arrow(1); self.dirty = true }
                    VK_UP => { m.arrow(-1); self.dirty = true }
                    VK_RETURN => run = m.items.get(m.hover as usize).map(|i| i.cmd.clone()),
                    _ => {}
                },
                WM_ACTIVATE if e.wp & 0xffff == 0 => {
                    self.menu = None;
                    // A click beside the menu goes back to the Start menu under it. A click elsewhere ends both.
                    if self.start.as_ref().is_some_and(|s| s.layer.h != e.lp) { self.close_start(); self.closed_at = Some(Instant::now()) }
                    self.menu_gone = Some(Instant::now());
                    self.trim_soon(4000);
                    self.update_hide();
                    self.dirty = true;
                }
                _ => {}
            }
            if let Some(c) = run {
                if self.start.is_some() { self.close_menu(); return self.from_start(c) }
                self.menu = None;
                self.exec(c);
                self.update_hide();
            }
        } else if self.start.as_ref().is_some_and(|s| s.layer.h == e.h) {
            let (cfg, st) = (&self.cfg, self.start.as_mut().unwrap());
            let mut run = None;
            self.dirty = true;
            match e.msg {
                WM_MOUSEMOVE => self.dirty = st.motion(cfg, x, y),
                WM_MOUSELEAVE => st.leave(),
                // The click that closes a right-click menu should not also open the app under it.
                WM_LBUTTONDOWN if self.menu_gone.is_some_and(|t| t.elapsed().as_millis() < 150) => {}
                WM_LBUTTONDOWN => { st.press(cfg, x, y); unsafe { SetCapture(e.h as _); } }
                WM_LBUTTONUP => { unsafe { ReleaseCapture(); } run = st.release(cfg, &self.desks.data, x, y) }
                WM_RBUTTONUP => {
                    let v = st.menu(cfg, st.hit(cfg, x, y), |p| self.groups.iter().any(|g| g.pin && (g.launch.eq_ignore_ascii_case(&p.launch) || same_app(&p.name, &p.launch, &p.exe, &g.exe))));
                    let at = (st.layer.x as f32 + x, st.layer.y as f32 + y);
                    if !v.is_empty() { self.widget_popup(v, at) }
                    return;
                }
                WM_MOUSEWHEEL => st.wheel(cfg, e.wheel()),
                WM_CHAR => st.chr(e.wp as u32),
                WM_KEYDOWN if e.wp as u16 == VK_ESCAPE => { self.close_start(); self.update_hide() }
                WM_KEYDOWN => run = st.key(cfg, &self.desks.data, e.wp as u16),
                WM_ACTIVATE if e.wp & 0xffff == 0 => if self.menu.as_ref().is_none_or(|m| m.layer.h != e.lp) { self.close_start(); self.closed_at = Some(Instant::now()); self.update_hide() }
                _ => self.dirty = false,
            }
            if let Some(c) = run { self.from_start(c) }
        } else if self.preview.as_ref().is_some_and(|p| p.h == e.h) {
            let p = self.preview.as_mut().unwrap();
            match e.msg {
                WM_PAINT => p.blit(),
                WM_MOUSEMOVE => { p.mouse(&self.cfg, x, y); unsafe { KillTimer(self.layer.h as _, T_LEAVE); } }
                WM_MOUSELEAVE => unsafe { SetTimer(self.layer.h as _, T_LEAVE, 260, None); },
                WM_LBUTTONUP | WM_MBUTTONUP => if let Some(c) = p.click(e.msg == WM_MBUTTONUP) { if matches!(c, Cmd::Activate(_)) { self.preview = None } self.exec(c) },
                _ => {}
            }
        }
    }
    fn busy(&self) -> bool {
        audio::active() || self.dirty || (self.moving && !self.full) || !self.closing.is_empty() || self.fly.as_ref().is_some_and(|m| m.rev.t < 1.) || self.cfg.get(K::WinBorder) == 3
            || self.menu.as_ref().is_some_and(|m| m.rev.t < 1.) || self.start.as_ref().is_some_and(|m| m.rev.t < 1.)
    }
    fn fps(&self) -> f32 {
        let only_border = !self.dirty && !self.moving && self.closing.is_empty() && self.menu.is_none() && self.start.is_none();
        let sound = if audio::active() { [30., 60., 120.][self.cfg.get(K::VizFps) as usize] } else { 0. };
        if only_border { return if sound > 0. { sound } else { 15. } }
        [60., 120., 144., 240.][self.cfg.get(K::Fps) as usize]
    }
    fn frame(&mut self, dt: f32) {
        self.viz_t += dt;
        self.follow_fullscreen();
        let sound = audio::active() && self.viz_t >= 0.9 / [30., 60., 120.][self.cfg.get(K::VizFps) as usize];
        if sound { self.viz_t = 0.; self.desks.draw(&self.cfg, true) }
        let redraw = std::mem::take(&mut self.dirty) || self.moving || (sound && self.bar_visual());
        if redraw && !self.full { self.step(dt); self.draw() }
        if self.cfg.get(K::WinBorder) == 3 {
            self.hue = (self.hue + dt * 0.12).fract();
            if self.groups.iter().any(|g| g.wins.contains(&self.fg)) {
                let c = wins::hsv(self.hue, 0.65, 1.);
                wins::attr(self.fg, DWMWA_BORDER_COLOR, (c & 0xff) << 16 | (c & 0xff00) | (c >> 16) & 0xff);
            }
        }
        if let Some(m) = &mut self.menu { if m.rev.step(dt) || redraw { m.draw(&self.cfg) } }
        if let Some(s) = &mut self.start { let mv = s.step(dt); if mv || redraw { s.draw(&self.cfg, &self.desks.data) } self.dirty |= mv }
        if let Some(f) = &mut self.fly { if f.rev.step(dt) || redraw { f.draw(&self.cfg) } }
        self.closing.retain_mut(|g| g.step(dt));
    }
}

fn other_minimize_mod() -> bool {
    unsafe {
        let (mut v, mut n) = (1u32, 4u32);
        let key = wide("SOFTWARE\\Windhawk\\Engine\\Mods\\macos-minimize-animation");
        RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), wide("Disabled").as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut _ as _, &mut n) == 0 && v == 0
    }
}

/// Starts something. With Plume Files on, folders and zip files open there instead of in Windows File Explorer.
fn spawn_launch(f: String, a: String) {
    std::thread::spawn(move || {
        com::init();
        if a.is_empty() { if let Some(p) = com::folder_of(&f).filter(|_| Cfg::load().on(K::FilesOn)) { return crate::files::open(&p) } }
        launch(&f, &a);
    });
}
/// Position of the Widgets page in the settings window.
pub const WIDGET_TAB: usize = 4;
pub const LAYOUT_TAB: usize = 3;
pub fn open_settings() { open_settings_at(0) }
pub fn open_settings_at(tab: usize) {
    let h = unsafe { FindWindowW(wide(SETTINGS).as_ptr(), std::ptr::null()) };
    if !h.is_null() { if tab > 0 { unsafe { PostMessageW(h, M_START, tab, 0); } } return wins::activate(h as H) }
    if let Ok(e) = std::env::current_exe() { let _ = std::process::Command::new(e).args(["--settings", &tab.to_string()]).spawn(); }
}


fn power(i: i32) {
    use windows_sys::Win32::System::{Power::SetSuspendState, Shutdown::LockWorkStation};
    unsafe {
        match i {
            0 => { LockWorkStation(); }
            1 => { std::thread::spawn(|| SetSuspendState(false, false, false)); }
            2 => spawn_launch("shutdown.exe".into(), "/l".into()),
            3 => spawn_launch("shutdown.exe".into(), "/r /t 0".into()),
            _ => spawn_launch("shutdown.exe".into(), "/s /hybrid /t 0".into()),
        }
    }
}

/// Interface type of the default route: 71 is Wi-Fi, 0 is offline. Only consults the local routing table.
fn net_type() -> u32 {
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    unsafe {
        let mut i = 0u32;
        if GetBestInterface(0x08080808, &mut i) != 0 { return 0 }
        let mut r: MIB_IF_ROW2 = std::mem::zeroed();
        r.InterfaceIndex = i;
        if GetIfEntry2(&mut r) != 0 { 6 } else { r.Type }
    }
}

/// What the keyboard hook listens for, as in `set_winkey`.
static KEYS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// The hook runs on its own thread so a busy frame can never delay typing.
fn winkey_thread(bar: H) -> u32 {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
    static BAR: AtomicIsize = AtomicIsize::new(0);
    static ALONE: AtomicBool = AtomicBool::new(false);
    unsafe extern "system" fn hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if n == 0 {
            let k = &*(l as *const KBDLLHOOKSTRUCT);
            let win = k.vkCode == VK_LWIN as u32 || k.vkCode == VK_RWIN as u32;
            if k.flags & LLKHF_INJECTED == 0 || cfg!(feature = "test-input") {
                let (what, down) = (KEYS.load(Relaxed), |k: u16| GetAsyncKeyState(k as i32) < 0);
                if what & 2 != 0 && k.vkCode == 0x45 && w as u32 == WM_KEYDOWN && (down(VK_LWIN) || down(VK_RWIN)) && !down(VK_CONTROL) && !down(VK_SHIFT) && !down(VK_MENU) {
                    ALONE.store(false, Relaxed);
                    // Windows never sees the E, so it needs another key to know that this was not the Windows key alone.
                    send_keys(&[0xE8]);
                    PostMessageW(BAR.load(Relaxed) as _, M_WINKEY, 1, 0);
                    return 1;
                }
                if w as u32 == WM_KEYDOWN || w as u32 == WM_SYSKEYDOWN { if !win { ALONE.store(false, Relaxed) } else if GetAsyncKeyState(k.vkCode as i32) >= 0 { ALONE.store(true, Relaxed) } }
                else if win && ALONE.swap(false, Relaxed) && what & 1 != 0 {
                    // An unassigned key press stops Windows from opening its own Start menu.
                    send_keys(&[0xE8]);
                    PostMessageW(BAR.load(Relaxed) as _, M_WINKEY, 0, 0);
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), n, w, l)
    }
    BAR.store(bar, Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().stack_size(64 * 1024).spawn(move || unsafe {
        // A game that uses the whole processor must not delay this thread: Windows drops a hook that answers late.
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), hinst(), 0);
        let mut m: MSG = std::mem::zeroed();
        PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let _ = tx.send(GetCurrentThreadId());
        // It does so without a word, so set it again once in a while.
        SetTimer(std::ptr::null_mut(), 0, 60_000, None);
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            if m.message != WM_TIMER { continue }
            let n = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), hinst(), 0);
            if !n.is_null() { UnhookWindowsHookEx(h); h = n }
        }
        UnhookWindowsHookEx(h);
    });
    rx.recv().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::same_app;
    #[test]
    fn windows_match_their_pins() {
        assert!(same_app("Discord", "D.lnk", "C:\\U\\Discord\\Update.exe", "C:\\U\\Discord\\app-1.0\\Discord.exe"));
        assert!(same_app("Roblox Studio", "R.lnk", "C:\\x\\RobloxStudioLauncherBeta.exe", "C:\\x\\v1\\RobloxStudioBeta.exe"));
        assert!(same_app("File Explorer", "F.lnk", "C:\\Windows\\explorer.exe", "C:\\WINDOWS\\Explorer.EXE"));
        assert!(!same_app("Discord", "D.lnk", "C:\\Update.exe", "C:\\Firefox\\firefox.exe"));
        assert!(!same_app("Go", "g.lnk", "", "C:\\google.exe"));
    }
}

//! Popups: context menus, tooltips, the start menu and window previews. Each one exists only while it is open.
use crate::anim::out_cubic;
use crate::canvas::*;
use crate::settings::{Cfg, K};
use crate::tray::Icon;
use crate::win::*;
use crate::wins;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

fn font(size: f32) -> Font { Font { face: crate::fonts::menu(), ..crate::canvas::font(size) } }
fn bold(size: f32) -> Font { Font { face: crate::fonts::menu(), ..crate::canvas::bold(size) } }

#[derive(Clone, Debug)]
pub enum Cmd { None, Unbar(usize, usize, String), Divider(usize, usize), Launch(String, String), Activate(H), CloseWin(H), NewWindow(String), Pin(String), Unpin(String), CloseAll(String), EndTask(String), Folder(String), Settings, Set(K, i32), TaskMgr, Desktop, Quit, Power(i32), PinApp(String, String), Widget(u32, WCmd), Page(usize) }
#[derive(Clone, Copy, Debug)]
pub enum WCmd { Style(i32), Lock, Layer, Reset, Remove, Settings, Match, AlignMenu, Align(u32, u32) }

/// Opening animation shared by every popup.
#[derive(Clone, Copy)]
pub struct Reveal { pub t: f32, pub kind: i32, pub dir: (f32, f32) }
impl Reveal {
    pub fn step(&mut self, dt: f32) -> bool { if self.t >= 1. { return false } self.t = if self.kind == 0 { 1. } else { (self.t + dt / 0.17).min(1.) }; true }
    fn present(&self, l: &Layer, s: f32) {
        let k = 1. - out_cubic(self.t);
        let d = if self.kind == 1 { k * 22. * s } else { 0. };
        l.present((self.dir.0 * d) as i32, (self.dir.1 * d) as i32, if self.kind == 0 || self.kind == 3 { 1. } else { 1. - k });
    }
    /// "Unroll" reveals the panel from the bar outwards.
    fn clip(&self, r: R) -> Option<R> {
        if self.kind != 3 || self.t >= 1. { return None }
        let (k, full) = (out_cubic(self.t), r.inset(-40.));
        let (w, h) = (full.w * k, full.h * k);
        Some(match self.dir {
            (_, d) if d > 0. => R::new(full.x, full.y + full.h - h, full.w, h),
            (_, d) if d < 0. => R::new(full.x, full.y, full.w, h),
            (d, _) if d > 0. => R::new(full.x + full.w - w, full.y, w, full.h),
            _ => R::new(full.x, full.y, w, full.h),
        })
    }
}
fn panel(c: &mut Canvas, r: R, cfg: &Cfg, s: f32) {
    let rad = cfg.f(K::MenuRadius) * s;
    c.shadow(r, rad, 16. * s, 0x70000000);
    c.rrect(r, rad, cfg.color(K::MenuBg));
    c.stroke(r, rad, s.max(1.), cfg.color(K::MenuBorder));
}

pub struct Item { pub glyph: &'static str, pub label: String, pub cmd: Cmd }
pub fn item(glyph: &'static str, label: impl Into<String>, cmd: Cmd) -> Item { Item { glyph, label: label.into(), cmd } }
pub fn sep() -> Item { Item { glyph: "", label: String::new(), cmd: Cmd::None } }

pub struct Menu { pub layer: Layer, pub items: Vec<Item>, pub hover: i32, pub rev: Reveal, s: f32 }
const PAD: f32 = 20.;
impl Menu {
    /// `place` turns a content size into a screen position.
    pub fn new(items: Vec<Item>, cfg: &Cfg, s: f32, dir: (f32, f32), place: impl Fn(f32, f32) -> (f32, f32)) -> Menu {
        let w = items.iter().map(|i| text_w(&i.label, font(13. * s))).fold(120. * s, f32::max).min(340. * s) + 62. * s;
        let h = items.iter().map(|i| Self::ih(i) * s).sum::<f32>() + 12. * s;
        let (x, y) = place(w, h);
        let p = PAD * s;
        let layer = Layer::new("PlumePopup", 0, (x - p) as i32, (y - p) as i32, (w + 2. * p) as i32, (h + 2. * p) as i32);
        let mut m = Menu { layer, items, hover: -1, rev: Reveal { t: 0., kind: cfg.get(K::MenuFx), dir }, s };
        if m.rev.kind == 0 { m.rev.t = 1. }
        m.draw(cfg);
        m.layer.show();
        unsafe { SetForegroundWindow(m.layer.h as _); }
        m
    }
    fn ih(i: &Item) -> f32 { if i.label.is_empty() { 9. } else { 32. } }
    pub fn draw(&mut self, cfg: &Cfg) {
        let (s, p) = (self.s, PAD * self.s);
        let c = &mut self.layer.cv;
        c.clear(0);
        let r = R::new(p, p, c.w as f32 - 2. * p, c.h as f32 - 2. * p);
        let clip = self.rev.clip(r);
        c.set_clip(clip);
        panel(c, r, cfg, s);
        let tx = cfg.color(K::MenuText);
        let mut y = p + 6. * s;
        for (i, it) in self.items.iter().enumerate() {
            let h = Self::ih(it) * s;
            if it.label.is_empty() { c.rrect(R::new(p + 12. * s, y + h / 2., r.w - 24. * s, s.max(1.)), 0., with_alpha(tx, 0.14)); y += h; continue }
            let live = !matches!(it.cmd, Cmd::None);
            if i as i32 == self.hover && live { c.rrect(R::new(p + 6. * s, y, r.w - 12. * s, h), (cfg.f(K::MenuRadius) * s - 5. * s).max(3. * s), with_alpha(cfg.color(K::MenuAccent), 0.22)) }
            let col = if live { tx } else { with_alpha(tx, 0.6) };
            c.text(R::new(p + 16. * s, y, 20. * s, h), it.glyph, glyph(14. * s), col, 0, 1);
            c.text(R::new(p + 44. * s, y, r.w - 58. * s, h), &it.label, if live { font(13. * s) } else { bold(13. * s) }, col, 0, 1);
            y += h;
        }
        c.set_clip(None);
        self.rev.present(&self.layer, s);
    }
    pub fn at(&self, y: f32) -> i32 {
        let mut t = (PAD + 6.) * self.s;
        for (i, it) in self.items.iter().enumerate() { let h = Self::ih(it) * self.s; if y >= t && y < t + h { return i as i32 } t += h }
        -1
    }
    pub fn arrow(&mut self, d: i32) {
        let n = self.items.len() as i32;
        for _ in 0..n { self.hover = (self.hover + d).rem_euclid(n); if !matches!(self.items[self.hover as usize].cmd, Cmd::None) { return } }
    }
}

/// The little panel of tray icons behind the arrow.
pub struct Fly { pub layer: Layer, pub icons: Vec<Icon>, pub hover: i32, pub mark: Option<usize>, pub rev: Reveal, cols: usize, s: f32 }
const CELL: f32 = 40.;
impl Fly {
    pub fn new(icons: Vec<Icon>, cfg: &Cfg, s: f32, dir: (f32, f32), place: impl Fn(f32, f32) -> (f32, f32)) -> Fly {
        let mut f = Fly { layer: Layer::new("PlumePopup", 0, 0, 0, 8, 8), icons, hover: -1, mark: None, rev: Reveal { t: 0., kind: cfg.get(K::MenuFx), dir }, cols: 1, s };
        if f.rev.kind == 0 { f.rev.t = 1. }
        f.fit(place);
        f.draw(cfg);
        f.layer.show();
        unsafe { SetForegroundWindow(f.layer.h as _); }
        f
    }
    /// Sizes the panel for its icons.
    pub fn fit(&mut self, place: impl Fn(f32, f32) -> (f32, f32)) {
        let (n, s, p) = (self.icons.len().max(1), self.s, PAD * self.s);
        self.cols = if n <= 3 { n } else { ((n as f32).sqrt().ceil() as usize).clamp(3, 6) };
        let (w, h) = ((self.cols as f32 * CELL + 12.) * s, (n.div_ceil(self.cols) as f32 * CELL + 12.) * s);
        let (x, y) = place(w, h);
        (self.layer.x, self.layer.y) = ((x - p) as i32, (y - p) as i32);
        let (cw, ch) = ((w + 2. * p) as i32, (h + 2. * p) as i32);
        if (self.layer.cv.w, self.layer.cv.h) != (cw, ch) { self.layer.cv = Canvas::new(cw, ch) }
        self.hover = -1;
    }
    pub fn cell(&self, i: usize) -> R {
        let (z, o) = (CELL * self.s, (PAD + 6.) * self.s);
        R::new(o + (i % self.cols) as f32 * z, o + (i / self.cols) as f32 * z, z, z)
    }
    pub fn at(&self, x: f32, y: f32) -> Option<usize> { (0..self.icons.len()).find(|i| self.cell(*i).has(x, y)) }
    /// True inside the visible panel, without its shadow.
    pub fn has(&self, x: f32, y: f32) -> bool { R::new(0., 0., self.layer.cv.w as f32, self.layer.cv.h as f32).inset(PAD * self.s).has(x, y) }
    /// The gap between icons nearest to a point.
    pub fn slot(&self, x: f32, y: f32) -> usize {
        let (z, o) = (CELL * self.s, (PAD + 6.) * self.s);
        let row = ((y - o) / z).floor().max(0.) as usize;
        let col = ((x - o) / z).round().clamp(0., self.cols as f32) as usize;
        (row * self.cols + col).min(self.icons.len())
    }
    pub fn draw(&mut self, cfg: &Cfg) {
        let (s, p) = (self.s, PAD * self.s);
        let cells: Vec<R> = (0..=self.icons.len()).map(|i| self.cell(i)).collect();
        let c = &mut self.layer.cv;
        c.clear(0);
        let r = R::new(p, p, c.w as f32 - 2. * p, c.h as f32 - 2. * p);
        let clip = self.rev.clip(r);
        c.set_clip(clip);
        panel(c, r, cfg, s);
        for (i, ic) in self.icons.iter().enumerate() {
            let q = cells[i];
            if i as i32 == self.hover { c.rrect(q.inset(2. * s), (cfg.f(K::MenuRadius) * s - 6. * s).max(4. * s), with_alpha(cfg.color(K::MenuAccent), 0.22)) }
            if let Some(im) = &ic.img {
                let (w, h) = (im.w as f32, im.h as f32);
                c.image(im, Blit::at((q.x + (q.w - w) / 2.).round() + w / 2., (q.y + (q.h - h) / 2.).round() + h / 2., w, h));
            }
        }
        if let Some(m) = self.mark {
            // At the end of a full row the marker belongs after the last icon, not on a new row.
            let end = m > 0 && m == self.icons.len();
            let q = cells[if end { m - 1 } else { m }];
            c.rrect(R::new(q.x + if end { q.w } else { 0. } - 1.5 * s, q.y + 5. * s, 3. * s, q.h - 10. * s), 1.5 * s, cfg.color(K::MenuAccent));
        }
        c.set_clip(None);
        self.rev.present(&self.layer, s);
    }
}

pub fn tooltip(text: &str, cfg: &Cfg, s: f32, place: impl Fn(f32, f32) -> (f32, f32)) -> Layer {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(6).collect();
    let f = font(12.5 * s);
    let w = lines.iter().map(|l| text_w(l, f)).fold(0., f32::max).min(420. * s) + 24. * s;
    let h = lines.len() as f32 * 18. * s + 12. * s;
    let (x, y) = place(w, h);
    let p = PAD * s;
    let mut l = Layer::new("PlumePopup", WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, (x - p) as i32, (y - p) as i32, (w + 2. * p) as i32, (h + 2. * p) as i32);
    let c = &mut l.cv;
    let r = R::new(p, p, w, h);
    c.shadow(r, 9. * s, 10. * s, 0x60000000);
    c.rrect(r, 9. * s, cfg.color(K::MenuBg));
    c.stroke(r, 9. * s, s.max(1.), cfg.color(K::MenuBorder));
    for (i, t) in lines.iter().enumerate() { c.text(R::new(p + 12. * s, p + 6. * s + i as f32 * 18. * s, w - 22. * s, 18. * s), t, f, cfg.color(K::MenuText), 0, 1) }
    l.present(0, 0, 1.);
    l.show();
    l
}

// ---- start menu ----

pub type Apps = Rc<Vec<(String, String)>>;
enum Load { Apps(Vec<(String, String)>), Icon(String, Option<Image>) }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit { None, Row(usize), Power, PowerItem(i32), Gear }

pub struct Start {
    pub layer: Layer, pub apps: Apps, pub rev: Reveal, q: String, rows: Vec<usize>, sel: usize, pub hover: Hit, scroll: f32, target: f32, power: bool,
    icons: HashMap<String, Option<Rc<Image>>>, rx: Receiver<Load>, tx: Sender<String>, s: f32, caret: f32,
}
const POWER: [(&str, &str); 5] = [("\u{E72E}", "Lock"), ("\u{E708}", "Sleep"), ("\u{F3B1}", "Sign out"), ("\u{E777}", "Restart"), ("\u{E7E8}", "Shut down")];

impl Start {
    pub fn new(cfg: &Cfg, apps: Apps, s: f32, dir: (f32, f32), notify: H, place: impl Fn(f32, f32) -> (f32, f32)) -> Start {
        let (w, h) = (cfg.f(K::StartW) * s, cfg.f(K::StartH) * s);
        let (x, y) = place(w, h);
        let p = PAD * s;
        let layer = Layer::new("PlumePopup", 0, (x - p) as i32, (y - p) as i32, (w + 2. * p) as i32, (h + 2. * p) as i32);
        let (tx, req) = channel::<String>();
        let (out, rx) = channel();
        let size = (Self::icon_px(cfg) * s) as i32;
        // One worker reads the app list and icons, and ends when the menu closes.
        std::thread::spawn(move || {
            crate::com::init();
            let ping = || unsafe { PostMessageW(notify as _, M_APPS, 0, 0); };
            if out.send(Load::Apps(crate::com::all_apps())).is_err() { return }
            ping();
            for id in req { let im = crate::com::icon(&id, size); if out.send(Load::Icon(id, im)).is_err() { return } ping() }
        });
        let mut m = Start { layer, apps, rev: Reveal { t: 0., kind: cfg.get(K::MenuFx), dir }, q: String::new(), rows: vec![], sel: 0, hover: Hit::None, scroll: 0., target: 0., power: false, icons: HashMap::new(), rx, tx, s, caret: 0. };
        if m.rev.kind == 0 { m.rev.t = 1. }
        m.filter();
        m.draw(cfg);
        m.layer.show();
        unsafe { SetForegroundWindow(m.layer.h as _); SetFocus(m.layer.h as _); }
        m
    }
    fn icon_px(cfg: &Cfg) -> f32 { if cfg.get(K::StartView) == 0 { 40. } else { 26. } }
    pub fn loaded(&mut self) {
        while let Ok(l) = self.rx.try_recv() {
            match l {
                Load::Apps(a) => { self.apps = Rc::new(a); self.filter() }
                Load::Icon(k, i) => { self.icons.insert(k, i.map(Rc::new)); }
            }
        }
    }
    fn filter(&mut self) { self.rows = search(&self.apps, &self.q); self.sel = 0; self.scroll = 0.; self.target = 0. }
    /// Searching adds two fallbacks after the matches: run the text, or look it up on the web.
    fn count(&self) -> usize { self.rows.len() + if self.q.trim().is_empty() { 0 } else { 2 } }
    fn grid(&self, cfg: &Cfg) -> bool { cfg.get(K::StartView) == 0 && self.q.is_empty() }

    fn list_area(&self) -> R { let (s, p) = (self.s, PAD * self.s); let c = &self.layer.cv; R::new(p + 14. * s, p + 76. * s, c.w as f32 - 2. * p - 28. * s, c.h as f32 - 2. * p - 76. * s - 62. * s) }
    fn cell(&self, cfg: &Cfg, i: usize) -> R {
        let (a, s) = (self.list_area(), self.s);
        if self.grid(cfg) {
            let n = cfg.get(K::StartCols) as usize;
            let w = a.w / n as f32;
            R::new(a.x + (i % n) as f32 * w, a.y + (i / n) as f32 * 94. * s - self.scroll, w, 94. * s)
        } else { R::new(a.x, a.y + i as f32 * 42. * s - self.scroll, a.w, 42. * s) }
    }
    fn max_scroll(&self, cfg: &Cfg) -> f32 {
        let n = self.count();
        if n == 0 { return 0. }
        let last = self.cell(cfg, n - 1);
        (last.y + last.h + self.scroll - self.list_area().y - self.list_area().h).max(0.)
    }
    fn foot(&self) -> R { let (s, p) = (self.s, PAD * self.s); let c = &self.layer.cv; R::new(p, c.h as f32 - p - 56. * s, c.w as f32 - 2. * p, 56. * s) }
    fn foot_btn(&self, i: i32) -> R { let f = self.foot(); let s = self.s; R::new(f.x + f.w - (54. + 42. * i as f32) * s, f.y + 9. * s, 38. * s, 38. * s) }

    pub fn hit(&self, cfg: &Cfg, x: f32, y: f32) -> Hit {
        if self.foot_btn(0).has(x, y) { return Hit::Power }
        if self.power { for i in 0..5 { if self.foot_btn(i + 1).has(x, y) { return Hit::PowerItem(4 - i) } } }
        else if self.foot_btn(1).has(x, y) { return Hit::Gear }
        if self.list_area().has(x, y) { for i in 0..self.count() { if self.cell(cfg, i).has(x, y) { return Hit::Row(i) } } }
        Hit::None
    }
    pub fn row_cmd(&self, i: usize) -> Cmd {
        let q = self.q.trim();
        match i.checked_sub(self.rows.len()) {
            None => Cmd::Launch(self.apps[self.rows[i]].1.clone(), String::new()),
            Some(0) => { let (f, a) = split_command(q); Cmd::Launch(f, a) }
            Some(_) => Cmd::Launch(format!("https://www.google.com/search?q={}", q.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>()), String::new()),
        }
    }
    pub fn app_at(&self, h: Hit) -> Option<(String, String)> { if let Hit::Row(i) = h { self.rows.get(i).map(|r| self.apps[*r].clone()) } else { None } }
    pub fn click(&mut self, h: Hit) -> Option<Cmd> {
        match h {
            Hit::Row(i) => Some(self.row_cmd(i)),
            Hit::Power => { self.power = !self.power; None }
            Hit::PowerItem(i) => Some(Cmd::Power(i)),
            Hit::Gear => Some(Cmd::Settings),
            Hit::None => None,
        }
    }
    pub fn wheel(&mut self, cfg: &Cfg, d: f32) { self.target = (self.target - d * 100. * self.s).clamp(0., self.max_scroll(cfg)) }
    pub fn chr(&mut self, c: u32) {
        match c { 8 => { self.q.pop(); } 32.. => { if let Some(c) = char::from_u32(c) { if self.q.len() < 120 { self.q.push(c) } } } _ => return }
        self.filter();
    }
    pub fn key(&mut self, cfg: &Cfg, k: u16) -> Option<Cmd> {
        let n = self.count();
        let step = if self.grid(cfg) { cfg.get(K::StartCols) as isize } else { 1 };
        let d = match k { VK_DOWN => step, VK_UP => -step, VK_RIGHT if step > 1 => 1, VK_LEFT if step > 1 => -1, VK_RETURN if n > 0 => return Some(self.row_cmd(self.sel)), _ => return None };
        if n > 0 {
            self.sel = (self.sel as isize + d).clamp(0, n as isize - 1) as usize;
            let (r, a) = (self.cell(cfg, self.sel), self.list_area());
            let y = r.y + self.scroll - a.y;
            if y < self.target { self.target = y } else if y + r.h > self.target + a.h { self.target = y + r.h - a.h }
        }
        None
    }
    pub fn step(&mut self, dt: f32) -> bool {
        self.caret += dt;
        let a = self.rev.step(dt);
        crate::anim::approach(&mut self.scroll, self.target, 22., dt) | a
    }

    pub fn draw(&mut self, cfg: &Cfg) {
        let (s, p) = (self.s, PAD * self.s);
        let (area, foot, n, grid) = (self.list_area(), self.foot(), self.count(), self.grid(cfg));
        let cells: Vec<(usize, R)> = (0..n).map(|i| (i, self.cell(cfg, i))).filter(|(_, r)| r.y + r.h > area.y && r.y < area.y + area.h).collect();
        let btns: Vec<R> = (0..6).map(|i| self.foot_btn(i)).collect();
        let max = self.max_scroll(cfg);
        let c = &mut self.layer.cv;
        c.clear(0);
        let r = R::new(p, p, c.w as f32 - 2. * p, c.h as f32 - 2. * p);
        let clip = self.rev.clip(r);
        c.set_clip(clip);
        panel(c, r, cfg, s);
        let (tx, ac) = (cfg.color(K::MenuText), cfg.color(K::MenuAccent));
        let rad = (cfg.f(K::MenuRadius) * s * 0.7).max(4. * s).min(16. * s);
        let sb = R::new(p + 18. * s, p + 18. * s, r.w - 36. * s, 44. * s);
        c.rrect(sb, rad, with_alpha(tx, 0.08));
        c.stroke(sb, rad, 1.5 * s, with_alpha(ac, 0.7));
        c.text(R::new(sb.x + 14. * s, sb.y, 24. * s, sb.h), "\u{E721}", glyph(16. * s), with_alpha(tx, 0.7), 0, 1);
        let tr = R::new(sb.x + 44. * s, sb.y, sb.w - 58. * s, sb.h);
        if self.q.is_empty() { c.text(tr, "Search apps, or type a command", font(15. * s), with_alpha(tx, 0.5), 0, 1) }
        else { c.text(tr, &self.q, font(15. * s), tx, 0, 1) }
        let cx = tr.x + if self.q.is_empty() { -4. * s } else { text_w(&self.q.replace(' ', "\u{a0}"), font(15. * s)).min(tr.w) + 1. };
        c.rrect(R::new(cx, sb.y + 12. * s, 1.5 * s, 20. * s), 0., ac);

        if clip.is_none() { c.set_clip(Some(area)) }
        for (i, r) in cells {
            let tile = r.inset(3. * s);
            if self.hover == Hit::Row(i) { c.rrect(tile, rad, with_alpha(tx, 0.10)) }
            if i == self.sel && !self.q.is_empty() { c.rrect(tile, rad, with_alpha(ac, 0.24)) }
            let (name, id) = match self.rows.get(i) { Some(a) => self.apps[*a].clone(), None if i == self.rows.len() => (format!("Run \u{201c}{}\u{201d}", self.q.trim()), String::new()), _ => (format!("Search the web for \u{201c}{}\u{201d}", self.q.trim()), String::new()) };
            let isz = Self::icon_px(cfg) * s;
            let isz = if grid { isz } else { isz.min(26. * s) };
            let ic = if grid { (r.x + r.w / 2., r.y + 34. * s) } else { (r.x + 26. * s, r.y + r.h / 2.) };
            if id.is_empty() { c.text(R::new(ic.0 - 12. * s, r.y, 24. * s, r.h), if i == self.rows.len() { "\u{E756}" } else { "\u{E774}" }, glyph(17. * s), with_alpha(tx, 0.8), 1, 1) }
            else {
                match self.icons.get(&id) {
                    Some(Some(im)) => c.image(im, Blit::at(ic.0, ic.1, isz, isz)),
                    Some(None) => {}
                    None => { self.icons.insert(id.clone(), None); let _ = self.tx.send(id); }
                }
            }
            if grid { c.text(R::new(r.x + 6. * s, r.y + 60. * s, r.w - 12. * s, 20. * s), &name, font(12. * s), tx, 1, 1) }
            else { c.text(R::new(r.x + 52. * s, r.y, r.w - 60. * s, r.h), &name, font(14. * s), tx, 0, 1) }
        }
        if clip.is_none() { c.set_clip(None) }
        if max > 1. {
            let h = (area.h * area.h / (area.h + max)).max(24. * s);
            c.rrect(R::new(area.x + area.w + 4. * s, area.y + (area.h - h) * (self.scroll / max), 3. * s, h), 1.5 * s, with_alpha(tx, 0.25));
        }
        c.rrect(R::new(foot.x + s, foot.y, foot.w - 2. * s, s.max(1.)), 0., with_alpha(tx, 0.10));
        let mut btn = |i: usize, g: &str, h: Hit| { if self.hover == h { c.rrect(btns[i], rad, with_alpha(tx, 0.12)) } c.text(btns[i], g, glyph(16. * s), tx, 1, 1) };
        btn(0, "\u{E7E8}", Hit::Power);
        if self.power { for i in 0..5 { btn(i + 1, POWER[4 - i].0, Hit::PowerItem(4 - i as i32)) } } else { btn(1, "\u{E713}", Hit::Gear) }
        let left = match self.hover { Hit::PowerItem(i) => POWER[i as usize].1.to_string(), Hit::Gear => "Plume settings".into(), Hit::Power => "Power".into(), _ => std::env::var("USERNAME").unwrap_or_default() };
        c.text(R::new(foot.x + 22. * s, foot.y, foot.w * 0.4, foot.h), &left, bold(13. * s), with_alpha(tx, 0.85), 0, 1);
        c.set_clip(None);
        self.rev.present(&self.layer, s);
    }
}

pub fn split_command(q: &str) -> (String, String) {
    if let Some(r) = q.strip_prefix('"') { if let Some((a, b)) = r.split_once('"') { return (a.into(), b.trim().into()) } }
    if std::path::Path::new(q).exists() { return (q.into(), String::new()) }
    q.split_once(' ').map_or((q.into(), String::new()), |(a, b)| (a.into(), b.trim().into()))
}

/// Best matches first: name prefix, then word prefix, then initials, then anywhere.
pub fn search(apps: &[(String, String)], q: &str) -> Vec<usize> {
    let q = q.trim().to_lowercase();
    if q.is_empty() { return (0..apps.len()).collect() }
    let mut v: Vec<(u32, usize)> = apps.iter().enumerate().filter_map(|(i, a)| {
        let n = a.0.to_lowercase();
        let ini: String = n.split_whitespace().filter_map(|w| w.chars().next()).collect();
        let k = if n == q { 0 } else if n.starts_with(&q) { 1 } else if n.split([' ', '-']).any(|w| w.starts_with(&q)) { 2 } else if ini.starts_with(&q) { 3 } else if n.contains(&q) { 4 } else { return None };
        Some((k, i))
    }).collect();
    v.sort();
    v.into_iter().map(|x| x.1).take(40).collect()
}

// ---- window previews ----

struct Card { h: H, title: String, thumb: isize, r: R, pic: RECT }
pub struct Preview { pub h: H, pub gid: String, cards: Vec<Card>, cv: Canvas, pub hover: i32, on_x: bool, s: f32 }
impl Preview {
    pub fn new(gid: &str, list: &[H], cfg: &Cfg, s: f32, vertical: bool, place: impl Fn(f32, f32) -> (f32, f32)) -> Option<Preview> {
        let (cw, head, pad) = (cfg.f(K::PreviewW) * s, 30. * s, 8. * s);
        let ph = cw * 0.6;
        let n = list.len().min(8);
        let (w, h) = if vertical { (cw + 2. * pad, n as f32 * (ph + head + pad) + pad) } else { (n as f32 * (cw + pad) + pad, ph + head + 2. * pad) };
        let (x, y) = place(w, h);
        let hw = create("PlumePopup", "", WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, WS_POPUP, [x as i32, y as i32, w as i32, h as i32]);
        wins::attr(hw, DWMWA_WINDOW_CORNER_PREFERENCE, 2);
        let mut cards = vec![];
        for (i, t) in list.iter().take(n).enumerate() {
            let i = i as f32;
            let r = if vertical { R::new(pad, pad + i * (ph + head + pad), cw, ph + head) } else { R::new(pad + i * (cw + pad), pad, cw, ph + head) };
            let (mut id, mut sz) = (0isize, SIZE { cx: 0, cy: 0 });
            let mut pic = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            unsafe {
                if DwmRegisterThumbnail(hw as _, *t as _, &mut id) >= 0 {
                    DwmQueryThumbnailSourceSize(id, &mut sz);
                    let k = ((cw - 8. * s) / sz.cx.max(1) as f32).min((ph - 6. * s) / sz.cy.max(1) as f32);
                    let (tw, th) = (sz.cx as f32 * k, sz.cy as f32 * k);
                    let (l, tp) = (r.x + (cw - tw) / 2., r.y + head + (ph - 4. * s - th) / 2.);
                    pic = RECT { left: l as i32, top: tp as i32, right: (l + tw) as i32, bottom: (tp + th) as i32 };
                    let mut p: DWM_THUMBNAIL_PROPERTIES = std::mem::zeroed();
                    p.dwFlags = DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY;
                    p.rcDestination = pic;
                    p.opacity = 255;
                    p.fVisible = 1;
                    DwmUpdateThumbnailProperties(id, &p);
                }
            }
            cards.push(Card { h: *t, title: wins::title(*t), thumb: id, r, pic });
        }
        let mut p = Preview { h: hw, gid: gid.into(), cards, cv: Canvas::new(w as i32, h as i32), hover: -1, on_x: false, s };
        unsafe { ShowWindow(hw as _, SW_SHOWNOACTIVATE); }
        p.draw(cfg);
        Some(p)
    }
    pub fn draw(&mut self, cfg: &Cfg) {
        let s = self.s;
        let (bg, tx) = (cfg.color(K::MenuBg) | 0xff000000, cfg.color(K::MenuText));
        self.cv.clear(bg);
        for (i, k) in self.cards.iter().enumerate() {
            let hot = i as i32 == self.hover;
            if hot { self.cv.rrect(k.r, 7. * s, with_alpha(tx, 0.10)) }
            self.cv.text(R::new(k.r.x + 10. * s, k.r.y, k.r.w - 44. * s, 30. * s), &k.title, font(12.5 * s), tx, 0, 1);
            if hot {
                let x = Self::x_rect(k, s);
                if self.on_x { self.cv.rrect(x, 5. * s, 0xFFD13438) }
                self.cv.text(x, "\u{E8BB}", glyph(10. * s), if self.on_x { 0xffffffff } else { tx }, 1, 1);
            }
            let _ = k.pic;
        }
        self.blit();
    }
    pub fn blit(&self) { unsafe { let d = GetDC(self.h as _); BitBlt(d, 0, 0, self.cv.w, self.cv.h, self.cv.dc, 0, 0, SRCCOPY); ReleaseDC(self.h as _, d); } }
    fn x_rect(k: &Card, s: f32) -> R { R::new(k.r.x + k.r.w - 30. * s, k.r.y + 3. * s, 26. * s, 24. * s) }
    pub fn mouse(&mut self, cfg: &Cfg, x: f32, y: f32) {
        let h = self.cards.iter().position(|k| k.r.has(x, y)).map_or(-1, |i| i as i32);
        let on = h >= 0 && Self::x_rect(&self.cards[h as usize], self.s).has(x, y);
        if (h, on) != (self.hover, self.on_x) { self.hover = h; self.on_x = on; self.draw(cfg) }
    }
    pub fn click(&self, middle: bool) -> Option<Cmd> { self.cards.get(self.hover as usize).map(|k| if self.on_x || middle { Cmd::CloseWin(k.h) } else { Cmd::Activate(k.h) }) }
    pub fn shows(&self, l: &[H]) -> bool { self.cards.iter().map(|c| c.h).eq(l.iter().take(8).copied()) }
}
impl Drop for Preview { fn drop(&mut self) { unsafe { for c in &self.cards { DwmUnregisterThumbnail(c.thumb); } DestroyWindow(self.h as _); } } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_ranks_sensibly() {
        let a: Vec<_> = ["Paint", "Roblox Studio", "Studio One", "Visual Studio Code", "Notepad"].iter().map(|s| (s.to_string(), String::new())).collect();
        assert_eq!(search(&a, "studio")[0], 2);
        assert_eq!(search(&a, "vsc"), vec![3]);
        assert_eq!(search(&a, "").len(), 5);
        assert!(search(&a, "zzz").is_empty());
    }
    #[test]
    fn commands_split() {
        assert_eq!(split_command("ping 1.1.1.1 -t"), ("ping".into(), "1.1.1.1 -t".into()));
        assert_eq!(split_command("\"C:\\x y\\a.exe\" /q"), ("C:\\x y\\a.exe".into(), "/q".into()));
    }
}

//! Popups: context menus, tooltips, the start menu and window previews. Each one exists only while it is open.
use crate::anim::out_cubic;
use crate::canvas::*;
use crate::settings::{Cfg, Pin, K};
use crate::tray::Icon;
use crate::win::*;
use crate::wins;

pub fn font(size: f32) -> Font { Font { face: crate::fonts::menu(), ..crate::canvas::font(size) } }
pub fn bold(size: f32) -> Font { Font { face: crate::fonts::menu(), ..crate::canvas::bold(size) } }

#[derive(Clone, Debug)]
pub enum Cmd { None, Files(crate::files::Do), Unbar(usize, usize, String), Divider(usize, usize), Launch(String, String), Activate(H), CloseWin(H), NewWindow(String), Pin(String), Unpin(String), CloseAll(String), EndTask(String), Folder(String), Settings, Set(K, i32), TaskMgr, Desktop, Quit, Power(i32), EditIcon(String), PinApp(String, String), Widget(u32, WCmd), Page(usize), Keys(u16), Start(SCmd) }
#[derive(Clone, Copy, Debug)]
pub enum WCmd { Style(i32), Lock, Layer, Reset, Remove, Settings, Match, AlignMenu, Align(u32, u32) }

/// Changes to what is inside the Start menu.
#[derive(Clone, Debug)]
pub enum SCmd { Pin(Pin), Unpin(String), Order(Vec<Pin>), Add(usize), Style(usize, i32), Move(usize, i32), Remove(usize) }

/// Opening animation shared by every popup.
#[derive(Clone, Copy)]
pub struct Reveal { pub t: f32, pub kind: i32, pub dir: (f32, f32) }
impl Reveal {
    pub fn step(&mut self, dt: f32) -> bool { if self.t >= 1. { return false } self.t = if self.kind == 0 { 1. } else { (self.t + dt / 0.17).min(1.) }; true }
    pub fn present(&self, l: &Layer, s: f32) {
        let k = 1. - out_cubic(self.t);
        let d = if self.kind == 1 { k * 22. * s } else { 0. };
        l.present((self.dir.0 * d) as i32, (self.dir.1 * d) as i32, if self.kind == 0 || self.kind == 3 { 1. } else { 1. - k });
    }
    /// "Unroll" reveals the panel from the bar outwards.
    pub fn clip(&self, r: R) -> Option<R> {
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
pub fn panel(c: &mut Canvas, r: R, cfg: &Cfg, s: f32) {
    let rad = cfg.f(K::MenuRadius) * s;
    c.shadow(r, rad, 16. * s, 0x70000000);
    c.rrect(r, rad, cfg.color(K::MenuBg));
    c.stroke(r, rad, s.max(1.), cfg.color(K::MenuBorder));
}

pub struct Item { pub glyph: &'static str, pub label: String, pub cmd: Cmd }
pub fn item(glyph: &'static str, label: impl Into<String>, cmd: Cmd) -> Item { Item { glyph, label: label.into(), cmd } }
pub fn sep() -> Item { Item { glyph: "", label: String::new(), cmd: Cmd::None } }

pub struct Menu { pub layer: Layer, pub items: Vec<Item>, pub hover: i32, pub rev: Reveal, s: f32 }
pub const PAD: f32 = 20.;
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
        wins::take_focus(m.layer.h);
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
        wins::take_focus(f.layer.h);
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

//! The Start menu: search, pinned apps, widgets and the app list, placed the way the user chose.
use crate::canvas::*;
use crate::menus::*;
use crate::menus::{bold, font};
use crate::settings::{wf, Cfg, Pin, Widget, CALENDAR, K, MAX_START_PINS, MEDIA, START_KINDS, WEATHER, WKINDS};
use crate::skin::Skin;
use crate::widgets::{self, Data, Timer};
use crate::win::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

pub type Apps = Rc<Vec<(String, String)>>;
enum Load { Apps(Vec<(String, String)>), Icon(String, Option<Image>) }
/// What is under the pointer. `Row` counts search results, `App` the whole app list.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit { None, Row(usize), App(usize), Pin(usize), Widget(usize), All, Power, PowerItem(i32), Gear, Feather }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Look { Head(&'static str), Hint(&'static str), Grid, List, Card(f32), Button(&'static str) }
/// One thing on the page. The box is where it would be without scrolling.
#[derive(Clone, Copy, Debug)]
struct Slot { pane: usize, r: R, hit: Hit, look: Look }
/// Pane 0 is the main one, pane 1 the app list beside it.
struct View { search: Option<R>, panes: [R; 2], slots: Vec<Slot>, max: [f32; 2] }

struct Drag { from: (f32, f32), at: usize, on: bool }

pub struct Start {
    pub layer: Layer, pub apps: Apps, pub rev: Reveal, q: String, rows: Vec<usize>, sel: Hit, pub hover: Hit, mouse: (f32, f32), scroll: [f32; 2], target: [f32; 2], power: bool, all: bool,
    pins: Vec<Pin>, drag: Option<Drag>, cal: i32, icons: HashMap<String, Option<Rc<Image>>>, rx: Receiver<Load>, tx: Sender<Ask>,
    /// Icons someone chose for pinned apps, by what the pin starts.
    looks: HashMap<String, String>, text: u32, s: f32,
}
const POWER: [(&str, &str); 5] = [("\u{E72E}", "Lock"), ("\u{E708}", "Sleep"), ("\u{F3B1}", "Sign out"), ("\u{E777}", "Restart"), ("\u{E7E8}", "Shut down")];
const GRID_H: f32 = 94.;
const HEAD_H: f32 = 34.;
/// Widgets shrink to share a row, but not below this.
const LEAST: f32 = 0.6;
const MOST: f32 = 0.9;

/// One icon for the worker to fetch.
struct Ask { id: String, exe: String, look: String, text: u32 }
fn looks(cfg: &Cfg) -> HashMap<String, String> { cfg.pins.iter().filter(|p| !p.look.is_empty()).map(|p| (p.launch.clone(), p.look.clone())).collect() }

impl Start {
    pub fn new(cfg: &Cfg, data: &Data, apps: Apps, s: f32, dir: (f32, f32), notify: H, place: impl Fn(f32, f32) -> (f32, f32)) -> Start {
        let (w, h) = (cfg.f(K::StartW) * s, cfg.f(K::StartH) * s);
        let (x, y) = place(w, h);
        let p = PAD * s;
        let layer = Layer::new("PlumePopup", 0, (x - p) as i32, (y - p) as i32, (w + 2. * p) as i32, (h + 2. * p) as i32);
        let (tx, req) = channel::<Ask>();
        let (out, rx) = channel();
        // One worker reads the app list and icons, and ends when the menu closes.
        std::thread::spawn(move || {
            crate::com::init();
            let ping = || unsafe { PostMessageW(notify as _, M_APPS, 0, 0); };
            if out.send(Load::Apps(crate::com::all_apps())).is_err() { return }
            ping();
            for Ask { id, exe, look, text } in req {
                let px = (40. * s) as i32;
                let own = |px: i32| crate::com::icon(&id, px).or_else(|| if exe.is_empty() { None } else { crate::com::icon(&exe, px) });
                let chosen = crate::looks::Look::parse(&look).and_then(|l| crate::looks::render(&l, px, text, (0, 0), own, crate::looks::load));
                let im = chosen.or_else(|| own(px)).map(|i| i.with_sizes(&[(24. * s) as i32]));
                if out.send(Load::Icon(id, im)).is_err() { return }
                ping()
            }
        });
        let mut m = Start {
            layer, apps, rev: Reveal { t: 0., kind: cfg.get(K::MenuFx), dir }, q: String::new(), rows: vec![], sel: Hit::None, hover: Hit::None, mouse: (-1., -1.), scroll: [0.; 2], target: [0.; 2], power: false, all: false,
            pins: cfg.start_apps().to_vec(), drag: None, cal: 0, icons: HashMap::new(), rx, tx, looks: looks(cfg), text: cfg.color(K::MenuText), s,
        };
        if m.rev.kind == 0 { m.rev.t = 1. }
        m.draw(cfg, data);
        m.layer.show();
        m
    }
    pub fn loaded(&mut self) {
        while let Ok(l) = self.rx.try_recv() {
            match l {
                Load::Apps(a) => { self.apps = Rc::new(a); if !self.q.is_empty() { self.rows = search(&self.apps, &self.q) } }
                Load::Icon(k, i) => { self.icons.insert(k, i.map(Rc::new)); }
            }
        }
    }
    /// Takes over what was pinned, moved or removed while the menu is open.
    pub fn refresh(&mut self, cfg: &Cfg) {
        self.pins = cfg.start_apps().to_vec();
        let (new, text) = (looks(cfg), cfg.color(K::MenuText));
        self.icons.retain(|k, _| new.get(k) == self.looks.get(k) && (text == self.text || !new.contains_key(k)));
        (self.looks, self.text) = (new, text);
        self.hover = Hit::None;
        self.settle(cfg);
    }
    fn settle(&mut self, cfg: &Cfg) { let v = self.view(cfg); for i in 0..2 { self.target[i] = self.target[i].min(v.max[i]) } }

    // ---- layout ----
    fn card(&self) -> R { let (c, p) = (&self.layer.cv, PAD * self.s); R::new(p, p, c.w as f32 - 2. * p, c.h as f32 - 2. * p) }
    fn foot(&self) -> R { let (c, s) = (self.card(), self.s); R::new(c.x, c.y + c.h - 56. * s, c.w, 56. * s) }
    fn foot_btn(&self, i: i32) -> R { let (f, s) = (self.foot(), self.s); R::new(f.x + f.w - (54. + 42. * i as f32) * s, f.y + 9. * s, 38. * s, 38. * s) }
    fn view(&self, cfg: &Cfg) -> View { layout(cfg, self.card(), self.s, &self.q, self.rows.len(), self.apps.len(), self.pins.len(), self.all) }
    fn shown(&self, l: &Slot) -> R { R::new(l.r.x, l.r.y - self.scroll[l.pane], l.r.w, l.r.h) }

    // ---- input ----
    pub fn hit(&self, cfg: &Cfg, x: f32, y: f32) -> Hit {
        if self.foot_btn(0).has(x, y) { return Hit::Power }
        if self.power { for i in 0..5 { if self.foot_btn(i + 1).has(x, y) { return Hit::PowerItem(4 - i) } } }
        else if self.foot_btn(1).has(x, y) { return Hit::Gear }
        else if self.foot_btn(2).has(x, y) { return Hit::Feather }
        let v = self.view(cfg);
        v.slots.iter().find(|l| l.hit != Hit::None && v.panes[l.pane].has(x, y) && self.shown(l).has(x, y)).map_or(Hit::None, |l| l.hit)
    }
    /// The app behind a tile, as a pin.
    fn app(&self, h: Hit) -> Option<Pin> {
        let of = |i: usize| self.apps.get(i).map(|a| Pin { name: a.0.clone(), launch: a.1.clone(), exe: String::new(), look: String::new() });
        match h { Hit::Row(i) => self.rows.get(i).and_then(|r| of(*r)), Hit::App(i) => of(i), Hit::Pin(i) => self.pins.get(i).cloned(), _ => None }
    }
    /// Searching adds two fallbacks after the matches: run the text, or look it up on the web.
    fn open(&self, h: Hit) -> Option<Cmd> {
        if let Some(a) = self.app(h) { return Some(Cmd::Launch(a.launch, String::new())) }
        let Hit::Row(i) = h else { return None };
        let q = self.q.trim();
        if q.is_empty() { return None }
        Some(if i == self.rows.len() { let (f, a) = split_command(q); Cmd::Launch(f, a) }
        else { Cmd::Launch(format!("https://www.google.com/search?q={}", q.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>()), String::new()) })
    }
    pub fn press(&mut self, cfg: &Cfg, x: f32, y: f32) { self.drag = if let Hit::Pin(i) = self.hit(cfg, x, y) { Some(Drag { from: (x, y), at: i, on: false }) } else { None } }
    /// Follows the pointer. True when something on screen changed.
    pub fn motion(&mut self, cfg: &Cfg, x: f32, y: f32) -> bool {
        self.mouse = (x, y);
        let h = self.hit(cfg, x, y);
        let new = std::mem::replace(&mut self.hover, h) != h;
        let Some(d) = &mut self.drag else { return new || matches!(h, Hit::Widget(_)) };
        d.on |= (x - d.from.0).hypot(y - d.from.1) > 6. * self.s;
        if !d.on { return new }
        // The others make room while the app is still in the air.
        if let Hit::Pin(to) = h { if to != d.at { let p = self.pins.remove(d.at); self.pins.insert(to, p); d.at = to } }
        true
    }
    pub fn leave(&mut self) { self.hover = Hit::None; self.mouse = (-1., -1.) }
    pub fn release(&mut self, cfg: &Cfg, data: &Data, x: f32, y: f32) -> Option<Cmd> {
        if self.drag.take().is_some_and(|d| d.on) { return Some(Cmd::Start(SCmd::Order(self.pins.clone()))) }
        let h = self.hit(cfg, x, y);
        self.click(cfg, data, h, x, y)
    }
    fn click(&mut self, cfg: &Cfg, data: &Data, h: Hit, x: f32, y: f32) -> Option<Cmd> {
        match h {
            Hit::Power => { self.power = !self.power; None }
            Hit::PowerItem(i) => Some(Cmd::Power(i)),
            Hit::Gear => Some(Cmd::Launch("ms-settings:".into(), String::new())),
            Hit::Feather => Some(Cmd::Settings),
            Hit::All => { self.all = !self.all; self.sel = Hit::None; (self.scroll, self.target) = ([0.; 2], [0.; 2]); None }
            Hit::Widget(i) => {
                let (kind, style) = *cfg.start_widgets.get(i)?;
                match kind {
                    CALENDAR => { self.cal = 0; None }
                    WEATHER if data.city.is_empty() => Some(Cmd::Page(4)),
                    MEDIA if style == 1 => Some(Cmd::Keys(VK_MEDIA_PLAY_PAUSE)),
                    MEDIA => {
                        let v = self.view(cfg);
                        let l = v.slots.iter().find(|l| l.hit == h)?;
                        let Look::Card(k) = l.look else { return None };
                        let n = widgets::media_buttons(inner(&dress(cfg, i)?, self.shown(l), k), k).iter().position(|b| b.has(x, y))?;
                        Some(Cmd::Keys([VK_MEDIA_PREV_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_NEXT_TRACK][n]))
                    }
                    _ => None,
                }
            }
            h => self.open(h),
        }
    }
    pub fn wheel(&mut self, cfg: &Cfg, d: f32) {
        let v = self.view(cfg);
        let p = (v.panes[1].w > 0. && v.panes[1].has(self.mouse.0, self.mouse.1)) as usize;
        if let Hit::Widget(i) = self.hover { if v.max[p] < 1. && cfg.start_widgets.get(i).is_some_and(|w| w.0 == CALENDAR) { self.cal = (self.cal - d.signum() as i32).clamp(-1200, 1200); return } }
        self.target[p] = (self.target[p] - d * 100. * self.s).clamp(0., v.max[p]);
    }
    pub fn chr(&mut self, c: u32) {
        match c { 8 => { self.q.pop(); } 32.. => { if let Some(c) = char::from_u32(c) { if self.q.len() < 120 { self.q.push(c) } } } _ => return }
        self.rows = if self.q.is_empty() { vec![] } else { search(&self.apps, &self.q) };
        self.sel = if self.q.is_empty() { Hit::None } else { Hit::Row(0) };
        (self.scroll, self.target) = ([0.; 2], [0.; 2]);
    }
    pub fn key(&mut self, cfg: &Cfg, data: &Data, k: u16) -> Option<Cmd> {
        let d = match k { VK_DOWN => (0., 1.), VK_UP => (0., -1.), VK_RIGHT => (1., 0.), VK_LEFT => (-1., 0.), VK_RETURN => { let h = self.sel; return self.click(cfg, data, h, -1., -1.) } _ => return None };
        let v = self.view(cfg);
        let go: Vec<&Slot> = v.slots.iter().filter(|l| !matches!(l.hit, Hit::None | Hit::Widget(_))).collect();
        let mid = |l: &Slot| (l.r.x + l.r.w / 2., l.r.y + l.r.h / 2. - self.target[l.pane]);
        let to = match go.iter().find(|l| l.hit == self.sel) {
            // First press: the first pinned app if there is one.
            None => go.iter().find(|l| matches!(l.hit, Hit::Pin(_))).or(go.first()).copied(),
            Some(c) => {
                let (x, y) = mid(c);
                go.iter().filter_map(|l| {
                    let (a, b) = (mid(l).0 - x, mid(l).1 - y);
                    let (on, off) = (a * d.0 + b * d.1, (a * d.1).abs() + (b * d.0).abs());
                    (on > 2. * self.s && l.hit != c.hit && (d.0 == 0. || off < 60. * self.s || l.pane != c.pane)).then_some((on + off * 2.5, *l))
                }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1)
            }
        }.copied()?;
        self.sel = to.hit;
        let (p, y) = (v.panes[to.pane], to.r.y - v.panes[to.pane].y);
        let t = &mut self.target[to.pane];
        if y < *t { *t = y } else if y + to.r.h > *t + p.h { *t = y + to.r.h - p.h }
        // The very top also shows the heading above it.
        if *t < 40. * self.s { *t = 0. }
        None
    }
    pub fn step(&mut self, dt: f32) -> bool {
        let a = self.rev.step(dt);
        let b = crate::anim::approach(&mut self.scroll[0], self.target[0], 22., dt);
        crate::anim::approach(&mut self.scroll[1], self.target[1], 22., dt) | a | b
    }
    /// What a right-click offers.
    pub fn menu(&self, cfg: &Cfg, h: Hit, on_bar: impl Fn(&Pin) -> bool) -> Vec<Item> {
        let mut v = vec![];
        if let Some(a) = self.app(h) {
            v.extend([item("", a.name.clone(), Cmd::None), sep(), item("\u{E8A7}", "Open", Cmd::Launch(a.launch.clone(), String::new()))]);
            if self.pins.iter().any(|p| p.launch.eq_ignore_ascii_case(&a.launch)) { v.push(item("\u{E77A}", "Unpin from Start", Cmd::Start(SCmd::Unpin(a.launch.clone())))) }
            else { v.push(item("\u{E718}", "Pin to Start", Cmd::Start(SCmd::Pin(a.clone())))) }
            if !on_bar(&a) { v.push(item("\u{E90E}", "Pin to the bar", Cmd::PinApp(a.name, a.launch))) }
        } else if let Hit::Widget(i) = h {
            let Some((kind, style)) = cfg.start_widgets.get(i).copied() else { return v };
            v.extend([item("", WKINDS[kind].name, Cmd::None), sep()]);
            for (n, t) in WKINDS[kind].styles.iter().enumerate() { v.push(item(if n as i32 == style { "\u{E73E}" } else { "" }, *t, Cmd::Start(SCmd::Style(i, n as i32)))) }
            v.push(sep());
            if i > 0 { v.push(item("\u{E72B}", "Move earlier", Cmd::Start(SCmd::Move(i, -1)))) }
            if i + 1 < cfg.start_widgets.len() { v.push(item("\u{E72A}", "Move later", Cmd::Start(SCmd::Move(i, 1)))) }
            v.push(item("\u{E74D}", "Remove", Cmd::Start(SCmd::Remove(i))));
        } else {
            v.extend([item("", "Start menu", Cmd::None), sep()]);
            for k in START_KINDS { if !cfg.start_widgets.iter().any(|w| w.0 == k) { v.push(item("\u{E710}", format!("Add {}", WKINDS[k].name.to_lowercase()), Cmd::Start(SCmd::Add(k)))) } }
        }
        if !matches!(v.last(), Some(i) if i.label.is_empty()) { v.push(sep()) }
        v.push(item("\u{E771}", "Customize Start", Cmd::Page(6)));
        v
    }

    // ---- drawing ----
    pub fn draw(&mut self, cfg: &Cfg, data: &Data) {
        let (s, r, foot) = (self.s, self.card(), self.foot());
        let v = self.view(cfg);
        let slots: Vec<(Slot, R)> = v.slots.iter().map(|l| (*l, self.shown(l))).filter(|(l, r)| { let a = v.panes[l.pane]; r.y + r.h > a.y && r.y < a.y + a.h }).collect();
        let btns: Vec<R> = (0..6).map(|i| self.foot_btn(i)).collect();
        let lift = self.drag.as_ref().filter(|d| d.on).map(|d| d.at);
        let c = &mut self.layer.cv;
        c.clear(0);
        let clip = self.rev.clip(r);
        c.set_clip(clip);
        panel(c, r, cfg, s);
        let (tx, ac) = (cfg.color(K::MenuText), cfg.color(K::MenuAccent));
        let rad = (cfg.f(K::MenuRadius) * s * 0.7).max(4. * s).min(16. * s);
        if let Some(sb) = v.search {
            c.rrect(sb, rad, with_alpha(tx, 0.08));
            c.stroke(sb, rad, 1.5 * s, with_alpha(ac, 0.7));
            c.text(R::new(sb.x + 14. * s, sb.y, 24. * s, sb.h), "\u{E721}", glyph(16. * s), with_alpha(tx, 0.7), 0, 1);
            let tr = R::new(sb.x + 44. * s, sb.y, sb.w - 58. * s, sb.h);
            if self.q.is_empty() { c.text(tr, "Search apps, or type a command", font(15. * s), with_alpha(tx, 0.5), 0, 1) }
            else { c.text(tr, &self.q, font(15. * s), tx, 0, 1) }
            let cx = tr.x + if self.q.is_empty() { -4. * s } else { text_w(&self.q.replace(' ', "\u{a0}"), font(15. * s)).min(tr.w) + 1. };
            c.rrect(R::new(cx, sb.y + 12. * s, 1.5 * s, 20. * s), 0., ac);
        }
        if v.panes[1].w > 0. {
            let (a, b) = (v.panes[0], v.panes[1]);
            let x = if b.x < a.x { (b.x + b.w + a.x) / 2. } else { (a.x + a.w + b.x) / 2. };
            c.rrect(R::new(x.round(), a.y + 4. * s, s.max(1.), a.h - 8. * s), 0., with_alpha(tx, 0.10));
        }
        for (l, r) in slots {
            c.set_clip(Some(clip.map_or(v.panes[l.pane], |k| meet(k, v.panes[l.pane]))));
            let tile = r.inset(3. * s);
            let hot = self.hover == l.hit && l.hit != Hit::None && lift.is_none();
            let sel = self.sel == l.hit && l.hit != Hit::None;
            match l.look {
                Look::Head(t) => c.text(R::new(r.x + 8. * s, r.y, r.w - 8. * s, r.h), t, bold(13. * s), with_alpha(tx, 0.7), 0, 1),
                Look::Hint(t) => c.text(R::new(r.x + 8. * s, r.y, r.w - 16. * s, r.h), t, font(13. * s), with_alpha(tx, 0.5), 0, 1),
                Look::Button(t) => { c.rrect(r.inset(4. * s), rad.min(9. * s), if sel { with_alpha(ac, 0.3) } else { with_alpha(tx, if hot { 0.16 } else { 0.08 }) }); c.text(r, t, font(12.5 * s), tx, 1, 1) }
                Look::Card(k) => {
                    let Hit::Widget(i) = l.hit else { continue };
                    let Some(w) = dress(cfg, i) else { continue };
                    c.rrect(r, rad, with_alpha(tx, if hot { 0.09 } else { 0.06 }));
                    widgets::draw(c, inner(&w, r, k), &w, data, &Timer::default(), self.cal, hot.then_some(self.mouse), k, &Skin::of(cfg, s));
                }
                Look::Grid | Look::List => {
                    if sel { c.rrect(tile, rad, with_alpha(ac, 0.24)) } else if hot { c.rrect(tile, rad, with_alpha(tx, 0.10)) }
                    let grid = l.look == Look::Grid;
                    let (name, id, exe) = match l.hit {
                        Hit::Pin(i) => (self.pins[i].name.as_str(), self.pins[i].launch.as_str(), self.pins[i].exe.as_str()),
                        Hit::App(i) => (self.apps[i].0.as_str(), self.apps[i].1.as_str(), ""),
                        Hit::Row(i) if i < self.rows.len() => { let a = &self.apps[self.rows[i]]; (a.0.as_str(), a.1.as_str(), "") }
                        _ => ("", "", ""),
                    };
                    let away = lift.is_some_and(|i| l.hit == Hit::Pin(i));
                    let (isz, ic) = if grid { (40. * s, (r.x + r.w / 2., r.y + 34. * s)) } else { (24. * s, (r.x + 24. * s, r.y + r.h / 2.)) };
                    let other;
                    let name = if id.is_empty() {
                        let run = l.hit == Hit::Row(self.rows.len());
                        c.text(R::new(ic.0 - 12. * s, r.y, 24. * s, r.h), if run { "\u{E756}" } else { "\u{E774}" }, glyph(17. * s), with_alpha(tx, 0.8), 1, 1);
                        other = format!("{} \u{201c}{}\u{201d}", if run { "Run" } else { "Search the web for" }, self.q.trim());
                        other.as_str()
                    } else {
                        match self.icons.get(id) {
                            Some(Some(im)) => c.image(im, Blit { alpha: if away { 0.25 } else { 1. }, ..Blit::at(ic.0.round(), ic.1.round(), isz, isz) }),
                            Some(None) => {}
                            None => { self.icons.insert(id.into(), None); let _ = self.tx.send(Ask { id: id.into(), exe: exe.into(), look: self.looks.get(id).cloned().unwrap_or_default(), text: self.text }); }
                        }
                        name
                    };
                    let col = if away { with_alpha(tx, 0.4) } else { tx };
                    if grid { c.text(R::new(r.x + 6. * s, r.y + 60. * s, r.w - 12. * s, 20. * s), name, font(12. * s), col, 1, 1) }
                    else { c.text(R::new(r.x + 48. * s, r.y, r.w - 56. * s, r.h), name, font(13.5 * s), col, 0, 1) }
                }
            }
        }
        c.set_clip(clip);
        for i in 0..2 {
            let (a, max) = (v.panes[i], v.max[i]);
            if max < 1. { continue }
            let h = (a.h * a.h / (a.h + max)).max(24. * s);
            c.rrect(R::new(a.x + a.w + 3. * s, a.y + (a.h - h) * (self.scroll[i] / max).clamp(0., 1.), 3. * s, h), 1.5 * s, with_alpha(tx, 0.25));
        }
        if let Some(im) = lift.and_then(|i| self.icons.get(&self.pins[i].launch)).and_then(|x| x.as_ref()) { c.image(im, Blit::at(self.mouse.0, self.mouse.1, 46. * s, 46. * s)) }
        c.rrect(R::new(foot.x + s, foot.y, foot.w - 2. * s, s.max(1.)), 0., with_alpha(tx, 0.10));
        let back = |c: &mut Canvas, i: usize, h: Hit| if self.hover == h { c.rrect(btns[i], rad, with_alpha(tx, 0.12)) };
        let btn = |c: &mut Canvas, i: usize, g: &str, h: Hit| { back(c, i, h); c.text(btns[i], g, glyph(16. * s), tx, 1, 1) };
        btn(c, 0, "\u{E7E8}", Hit::Power);
        if self.power { for i in 0..5 { btn(c, i + 1, POWER[4 - i].0, Hit::PowerItem(4 - i as i32)) } }
        else { btn(c, 1, "\u{E713}", Hit::Gear); back(c, 2, Hit::Feather); feather(c, btns[2], 19. * s, tx) }
        let left = match self.hover { Hit::PowerItem(i) => POWER[i as usize].1.to_string(), Hit::Gear => "Windows Settings".into(), Hit::Feather => "Plume settings".into(), Hit::Power => "Power".into(), _ => std::env::var("USERNAME").unwrap_or_default() };
        c.text(R::new(foot.x + 22. * s, foot.y, foot.w * 0.4, foot.h), &left, bold(13. * s), with_alpha(tx, 0.85), 0, 1);
        c.set_clip(None);
        self.rev.present(&self.layer, s);
    }
}

fn meet(a: R, b: R) -> R {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    R::new(x, y, ((a.x + a.w).min(b.x + b.w) - x).max(0.), ((a.y + a.h).min(b.y + b.h) - y).max(0.))
}
/// A widget in the colors of the menu. The card behind it is drawn by the menu itself.
fn dress(cfg: &Cfg, i: usize) -> Option<Widget> {
    let (kind, style) = *cfg.start_widgets.get(i)?;
    let mut w = Widget::new(0, kind, 0, 0);
    for (f, v) in [(wf::STYLE, style), (wf::BG, 0), (wf::ACCENT, cfg.get(K::MenuAccent)), (wf::TEXT, cfg.get(K::MenuText)), (wf::FONT, cfg.get(K::MenuFont))] { w.set(f, v) }
    Some(w)
}
/// Where a widget sits inside its card, at its own proportions.
fn inner(w: &Widget, r: R, k: f32) -> R { let b = widgets::base(w); R::new(r.x + (r.w - b.0 * k) / 2., r.y + (r.h - b.1 * k) / 2., b.0 * k, b.1 * k) }

/// Shares a width among widgets, row by row. Gives each one its card and scale, and the height of all rows.
fn pack(sizes: &[(f32, f32)], w: f32, gap: f32, s: f32) -> (Vec<(R, f32)>, f32) {
    let (mut out, mut y, mut i) = (vec![], 0., 0);
    while i < sizes.len() {
        let (mut n, mut sum) = (1, sizes[i].0);
        while let Some(z) = sizes.get(i + n) { if (sum + z.0) * s * LEAST + gap * n as f32 > w { break } sum += z.0; n += 1 }
        let room = w - gap * (n - 1) as f32;
        let k = (room / sum).min(MOST * s);
        let h = sizes[i..i + n].iter().map(|z| z.1).fold(0., f32::max) * k;
        let mut x = 0.;
        for z in &sizes[i..i + n] { let cw = room * z.0 / sum; out.push((R::new(x, y, cw, h), k)); x += cw + gap }
        y += h + gap;
        i += n;
    }
    (out, y)
}

#[allow(clippy::too_many_arguments)]
fn layout(cfg: &Cfg, card: R, s: f32, q: &str, rows: usize, apps: usize, pins: usize, all: bool) -> View {
    let foot = card.y + card.h - 56. * s;
    let typing = !q.is_empty();
    let place = cfg.get(K::StartSearch);
    let bottom = place == 1;
    let show = place != 2 || typing;
    let search = show.then(|| R::new(card.x + 18. * s, if bottom { foot - 60. * s } else { card.y + 18. * s }, card.w - 36. * s, 44. * s));
    let top = card.y + if show && !bottom { 72. } else { 14. } * s;
    let end = foot - if bottom { 68. } else { 6. } * s;
    let area = R::new(card.x + 14. * s, top, card.w - 28. * s, end - top);
    let mut v = View { search, panes: [area, R::new(0., 0., 0., 0.)], slots: vec![], max: [0.; 2] };
    let cols = |w: f32| ((cfg.f(K::StartCols) * w / area.w).round() as usize).max(2);
    // Every part starts at `y` and leaves it below itself.
    let tiles = |v: &mut View, pane: usize, y: &mut f32, n: usize, grid: bool, hit: &dyn Fn(usize) -> Hit| {
        let a = v.panes[pane];
        let (c, h) = if grid { (cols(a.w), GRID_H * s) } else { (1, if pane == 1 { 38. } else { 42. } * s) };
        let w = a.w / c as f32;
        for i in 0..n { v.slots.push(Slot { pane, r: R::new(a.x + (i % c) as f32 * w, *y + (i / c) as f32 * h, w, h), hit: hit(i), look: if grid { Look::Grid } else { Look::List } }) }
        *y += n.div_ceil(c) as f32 * h;
    };
    let head = |v: &mut View, pane: usize, y: &mut f32, t: &'static str, button: Option<&'static str>| {
        let a = v.panes[pane];
        if !t.is_empty() { v.slots.push(Slot { pane, r: R::new(a.x, *y, a.w, HEAD_H * s), hit: Hit::None, look: Look::Head(t) }) }
        if let Some(b) = button { v.slots.push(Slot { pane, r: R::new(a.x + a.w - 98. * s, *y, 96. * s, HEAD_H * s), hit: Hit::All, look: Look::Button(b) }) }
        *y += HEAD_H * s;
    };
    let mut y = area.y;
    if typing { tiles(&mut v, 0, &mut y, rows + if q.trim().is_empty() { 0 } else { 2 }, false, &Hit::Row) }
    else {
        let (on_pins, wids) = (cfg.on(K::StartPins), cfg.on(K::StartWids) && !cfg.start_widgets.is_empty());
        let (list, main, grid) = (cfg.get(K::StartList), on_pins || wids, cfg.get(K::StartView) == 0);
        if list < 2 && main {
            let (sw, gap) = ((area.w * 0.4).clamp(190. * s, 300. * s), 20. * s);
            let rest = R::new(area.x + if list == 0 { sw + gap } else { 0. }, area.y, area.w - sw - gap, area.h);
            v.panes = [rest, R::new(if list == 0 { area.x } else { area.x + area.w - sw }, area.y, sw, area.h)];
            let mut y = area.y;
            head(&mut v, 1, &mut y, "All apps", None);
            tiles(&mut v, 1, &mut y, apps, false, &Hit::App);
            v.max[1] = (y - area.y - area.h).max(0.);
        }
        let behind = list == 3 && main;
        if !(behind && all) {
            let mut button = behind.then_some("All apps  \u{203a}");
            let first = cfg.get(K::StartWidAt);
            for part in [first, 1 - first] {
                if part == 0 && wids {
                    let a = v.panes[0];
                    let sizes: Vec<_> = (0..cfg.start_widgets.len()).filter_map(|i| dress(cfg, i)).map(|w| widgets::base(&w)).collect();
                    let (cards, h) = pack(&sizes, a.w, 8. * s, s);
                    if first == 1 && on_pins { y += 8. * s }
                    for (i, (r, k)) in cards.into_iter().enumerate() { v.slots.push(Slot { pane: 0, r: R::new(a.x + r.x, y + r.y, r.w, r.h), hit: Hit::Widget(i), look: Look::Card(k) }) }
                    y += h;
                }
                if part == 1 && on_pins {
                    head(&mut v, 0, &mut y, "Pinned", button.take());
                    if pins == 0 { let a = v.panes[0]; v.slots.push(Slot { pane: 0, r: R::new(a.x, y, a.w, 44. * s), hit: Hit::None, look: Look::Hint("Right-click an app to pin it here") }); y += 44. * s }
                    tiles(&mut v, 0, &mut y, pins, true, &Hit::Pin);
                }
            }
            if button.is_some() { head(&mut v, 0, &mut y, "", button) }
        }
        if list == 2 || (behind && all) || !main {
            if main { head(&mut v, 0, &mut y, "All apps", behind.then_some("\u{2039}  Back")) }
            tiles(&mut v, 0, &mut y, apps, grid, &Hit::App);
        }
    }
    v.max[0] = (y - area.y - area.h).max(0.);
    v
}

/// Changes the pinned apps and widgets inside the Start menu.
pub fn edit(cfg: &mut Cfg, c: SCmd) {
    if matches!(c, SCmd::Pin(_) | SCmd::Unpin(_) | SCmd::Order(_)) && !cfg.has_start_pins { (cfg.start_pins, cfg.has_start_pins) = (cfg.pins.clone(), true) }
    let (p, w) = (&mut cfg.start_pins, &mut cfg.start_widgets);
    match c {
        SCmd::Pin(a) => if p.len() < MAX_START_PINS && !p.iter().any(|o| o.launch.eq_ignore_ascii_case(&a.launch)) { p.push(a) },
        SCmd::Unpin(l) => p.retain(|o| !o.launch.eq_ignore_ascii_case(&l)),
        SCmd::Order(v) => *p = v,
        SCmd::Add(k) => if START_KINDS.contains(&k) && !w.iter().any(|x| x.0 == k) { w.push((k, 0)); cfg.set(K::StartWids, 1) },
        SCmd::Style(i, st) => if let Some(x) = w.get_mut(i) { x.1 = st.clamp(0, WKINDS[x.0].styles.len() as i32 - 1) },
        SCmd::Move(i, d) => { let to = i as i32 + d; if i < w.len() && (0..w.len() as i32).contains(&to) { w.swap(i, to as usize) } }
        SCmd::Remove(i) => if i < w.len() { w.remove(i); },
    }
}

/// Plume's own mark: a quill. `z` is its size.
pub fn feather(c: &mut Canvas, r: R, z: f32, col: u32) {
    let (k, t) = (z / 24., z / 24. * 1.7);
    let at = |p: (f32, f32)| (r.x + r.w / 2. + (p.0 - 12.) * k, r.y + r.h / 2. + (p.1 - 12.) * k);
    let (tip, base) = ((21.5, 2.5), (7., 17.));
    // The two edges of the vane.
    for side in [((9., 2.), (5., 9.)), ((22., 15.), (15., 19.))] {
        let on = |u: f32| { let v = 1. - u; let f = |a: f32, b: f32, c: f32, d: f32| v * v * v * a + 3. * v * v * u * b + 3. * v * u * u * c + u * u * u * d; at((f(tip.0, side.0.0, side.1.0, base.0), f(tip.1, side.0.1, side.1.1, base.1))) };
        for i in 0..12 { c.line(on(i as f32 / 12.), on((i + 1) as f32 / 12.), t, col) }
    }
    for (a, b) in [((2.5, 21.5), (16., 8.)), ((12.2, 11.8), (17.4, 11.8)), ((9.4, 14.6), (15., 14.6))] { c.line(at(a), at(b), t, col) }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{CLOCK, SYSTEM};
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
    /// Every mix of options, at the smallest and largest size, keeps all parts inside the menu, apart, and reachable.
    #[test]
    fn every_layout_fits() {
        let mut n = 0;
        for (w, h, s) in [(360., 360., 1.), (600., 680., 1.), (1000., 1000., 1.5)] {
            let card = R::new(20., 20., w * s, h * s);
            for bits in 0..(3 * 4 * 2 * 2 * 2 * 2 * 2 * 2) {
                let mut b = bits;
                let mut take = |k: i32| { let v = b % k; b /= k; v };
                let mut c = Cfg::default();
                for (k, z) in [(K::StartSearch, 3), (K::StartList, 4), (K::StartPins, 2), (K::StartWids, 2), (K::StartWidAt, 2), (K::StartView, 2)] { let v = take(z); c.set(k, v) }
                let (all, q) = (take(2) == 1, if take(2) == 1 { "ab" } else { "" });
                c.start_widgets = START_KINDS.iter().map(|k| (*k, 0)).collect();
                let v = layout(&c, card, s, q, 3, 120, 9, all);
                n += 1;
                let inside = |r: R| r.x >= card.x && r.x + r.w <= card.x + card.w + 0.1 && r.y >= card.y && r.y + r.h <= card.y + card.h - 56. * s + 0.1;
                assert!(v.search.is_none_or(inside) && (v.search.is_some() || (c.get(K::StartSearch) == 2 && q.is_empty())));
                for p in v.panes.iter().filter(|p| p.w > 0.) { assert!(inside(*p) && p.w >= 100. * s && v.search.is_none_or(|q| meet(q, *p).h <= 0.), "{bits}") }
                assert!(meet(v.panes[0], v.panes[1]).w <= 0.);
                for (i, l) in v.slots.iter().enumerate() {
                    let p = v.panes[l.pane];
                    assert!(l.r.x >= p.x - 0.1 && l.r.x + l.r.w <= p.x + p.w + 0.1 && l.r.y + l.r.h <= p.y + p.h + v.max[l.pane] + 0.1, "{bits} {l:?}");
                    if l.hit != Hit::None { for o in &v.slots[..i] { let m = meet(o.r, l.r); assert!(o.hit == Hit::None || m.w < 0.5 || m.h < 0.5, "{bits} {l:?} {o:?}") } }
                }
                let count = |f: fn(Hit) -> bool| v.slots.iter().filter(|l| f(l.hit)).count();
                if q.is_empty() {
                    let behind = c.get(K::StartList) == 3 && (c.on(K::StartPins) || c.on(K::StartWids));
                    assert_eq!(count(|h| h == Hit::All), behind as usize);
                    assert_eq!(count(|h| matches!(h, Hit::App(_))), if behind && !all { 0 } else { 120 });
                    assert_eq!(count(|h| matches!(h, Hit::Pin(_))), if c.on(K::StartPins) && !(behind && all) { 9 } else { 0 });
                    assert_eq!(count(|h| matches!(h, Hit::Widget(_))), if c.on(K::StartWids) && !(behind && all) { 5 } else { 0 });
                } else { assert_eq!((count(|h| matches!(h, Hit::Row(_))), v.slots.len()), (5, 5)) }
            }
        }
        assert_eq!(n, 3 * 768);
    }
    #[test]
    fn edits_keep_the_bar_out_of_it() {
        let pin = |n: &str| Pin { name: n.into(), launch: n.into(), exe: String::new(), look: String::new() };
        let names = |c: &Cfg| c.start_apps().iter().map(|p| p.name.clone()).collect::<String>();
        let mut c = Cfg::default();
        c.pins = vec![pin("A"), pin("B")];
        edit(&mut c, SCmd::Pin(pin("C")));
        edit(&mut c, SCmd::Pin(pin("c")));
        edit(&mut c, SCmd::Unpin("a".into()));
        assert_eq!((names(&c), c.pins.len()), ("BC".into(), 2));
        edit(&mut c, SCmd::Order(vec![pin("C"), pin("B")]));
        assert_eq!(names(&c), "CB");
        for x in [SCmd::Add(SYSTEM), SCmd::Add(SYSTEM), SCmd::Add(0), SCmd::Style(1, 99), SCmd::Move(1, -1), SCmd::Move(0, -1), SCmd::Move(9, 1), SCmd::Remove(9)] { edit(&mut c, x) }
        assert_eq!(c.start_widgets, vec![(SYSTEM, 2), (CLOCK, 0)]);
        edit(&mut c, SCmd::Remove(1));
        assert_eq!(c.start_widgets, vec![(SYSTEM, 2)]);
    }
}

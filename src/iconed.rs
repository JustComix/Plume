//! The icon editor. A process of its own, like the settings window: whatever a damaged or huge picture does to it, the bar keeps running.
use crate::canvas::*;
use crate::looks::{self, Look, Src, SYMBOLS};
use crate::settings::{hold, Cfg, Kind, K, META};
use crate::ui::{to_hsv, AC, BG, DIM, FIELD, LINE, SIDE, TX};
use crate::win::*;
use crate::{com, wins};
use std::collections::HashMap;
use std::path::Path;

/// Most icons offered from one app or file.
const MOST: usize = 40;
const TABS: [&str; 3] = ["App's icons", "Symbols", "Picture"];
const SWATCHES: [u32; 10] = [0xFFFFFF, 0x8AB4FF, 0x5CCB8B, 0xF7D46B, 0xF2A65A, 0xFF5D5D, 0xFF3FA4, 0xB18CFF, 0x1A1B22, 0x000000];

#[derive(Clone, PartialEq, Debug)]
enum What { App(String), Start, Files }
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act { Tab(usize), Own, Sym(usize), Pic(usize), File, Color(usize), Plate(usize), Size, Edit(bool), Sv, Hue, Swatch(u32), Save, Cancel, Original }

struct Shot { look: Look, big: Option<Image>, real: Option<Image> }
struct Ed {
    h: H, cv: Canvas, cfg: Cfg, s: f32, what: What, name: String, launch: String, exe: String,
    look: Look, first: Look, tab: usize, zones: Vec<(R, Act)>, mouse: (f32, f32), drag: Option<Act>, scroll: f32, target: f32, max: f32,
    /// The colors being mixed: the background's, or else the icon's.
    back: bool, hsv: (f32, f32, f32), own: Option<Image>,
    /// Pictures to choose from, each with its name and the tab it is shown in. They are only stored once one is saved.
    pics: Vec<(String, Image, usize)>, syms: HashMap<usize, Image>, shot: Option<Shot>, note: String, bad: bool, loading: bool, dirty: bool, quit: bool,
    /// The app's own icon was asked for. That counts even when it looks like what the editor began with, such as for an older Start symbol.
    plain: bool,
}

fn title(name: &str) -> String { format!("{name} icon") }
/// Each editor window carries a number that stands for what it edits.
const MARK: &str = "PlumeIconOf";
fn mark(t: &str) -> usize { (t.to_lowercase().bytes().fold(0x811c9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193)) >> 1 | 1) as usize }
/// Finds what an argument stands for: "start", "files" or what a pin starts.
fn target(cfg: &Cfg, t: &str) -> Option<(What, String, String, String, String)> {
    Some(match t {
        "start" => (What::Start, "Start button".into(), String::new(), String::new(), cfg.start_pic.clone()),
        "files" => (What::Files, "Plume Files".into(), String::new(), String::new(), cfg.files_pic.clone()),
        _ => { let p = cfg.pins.iter().find(|p| p.launch.eq_ignore_ascii_case(t))?; (What::App(p.launch.clone()), p.name.clone(), p.launch.clone(), p.exe.clone(), p.look.clone()) }
    })
}
/// Opens the editor, or brings the one for this icon to the front.
pub fn open(t: &str) {
    if target(&Cfg::load(), t).is_none() { return }
    let mut h = std::ptr::null_mut();
    // Two apps can have the same name, so the window's title does not tell.
    for _ in 0..200 { unsafe {
        h = FindWindowExW(std::ptr::null_mut(), h, wide(ICON).as_ptr(), std::ptr::null());
        if h.is_null() { break }
        if GetPropW(h, wide(MARK).as_ptr()) as usize == mark(t) { return wins::activate(h as H) }
    } }
    if let Ok(e) = std::env::current_exe() { let _ = std::process::Command::new(e).args(["--icon", t]).spawn(); }
}

fn custom() -> i32 { match META[K::StartIcon as usize].kind { Kind::Choice(c) => c.len() as i32 - 1, _ => 0 } }
/// What the editor begins with. A built-in Start symbol can be colored from here on.
fn opening(cfg: &Cfg, what: &What, line: &str) -> Look {
    let d = Look::default();
    if *what != What::Start { return Look::parse(line).unwrap_or(d) }
    let Kind::Choice(c) = META[K::StartIcon as usize].kind else { return d };
    let n = cfg.get(K::StartIcon);
    if n == custom() { return Look::parse(line).unwrap_or(d) }
    match SYMBOLS.iter().find(|s| s.0 == c[n as usize]) { Some(s) => Look { src: Src::Sym(s.0.into()), size: looks::START_SIZE, ..d }, None => d }
}
/// Whether there is anything to save.
fn changed(look: &Look, first: &Look, plain: bool) -> bool { look != first || plain && *look == Look::default() }
/// Writes a choice into the settings. False when the app is no longer pinned.
fn put(c: &mut Cfg, what: &What, name: &str, l: &Look) -> bool {
    let line = l.line();
    match what {
        What::Start => { c.set(K::StartIcon, if line.is_empty() { 0 } else { custom() }); c.start_pic = line }
        What::Files => c.files_pic = line,
        // An update may have moved the app while the editor was open. Its name stays, but only counts when no other app shares it.
        What::App(l) => {
            let Some(i) = c.pins.iter().position(|p| p.launch.eq_ignore_ascii_case(l)).or_else(|| { let mut v = c.pins.iter().enumerate().filter(|p| p.1.name == name); v.next().filter(|_| v.next().is_none()).map(|p| p.0) }) else { return false };
            c.pins[i].look = line;
        }
    }
    true
}

pub fn run_icon(t: &str) {
    com::init();
    let cfg = Cfg::load();
    let Some((what, name, launch, exe, line)) = target(&cfg, t) else { return };
    register(ICON, Some(wndproc));
    let (_, work, s) = work_area(0);
    let (w, h) = ((880. * s) as i32, ((660. * s) as i32).min(work.bottom - work.top - 20));
    set_min_size((850. * s) as i32, (560. * s) as i32);
    let hw = create(ICON, &title(&name), 0, WS_OVERLAPPEDWINDOW, [(work.left + work.right - w) / 2, (work.top + work.bottom - h) / 2, w, h]);
    unsafe { SetPropW(hw as _, wide(MARK).as_ptr(), mark(t) as _); }
    wins::attr(hw, DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    wins::attr(hw, DWMWA_CAPTION_COLOR, 0x00171312);
    unsafe { windows_sys::Win32::UI::Shell::DragAcceptFiles(hw as _, 1); }
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hw as _, &mut r); }
    let look = opening(&cfg, &what, &line);
    let mut e = Ed {
        h: hw, cv: Canvas::new(r.right, r.bottom), cfg, s, what, name, launch, exe, first: look.clone(), tab: matches!(look.src, Src::Sym(_)) as usize, look, zones: vec![], mouse: (-1., -1.), drag: None, scroll: 0., target: 0., max: 0.,
        back: false, hsv: (0., 0., 0.), own: None, pics: vec![], syms: HashMap::new(), shot: None, note: String::new(), bad: false, loading: true, dirty: true, quit: false, plain: false,
    };
    e.back = e.look.plate > 0 && !e.inked();
    e.hsv = to_hsv(if e.back { e.look.back } else { e.look.ink });
    e.draw();
    unsafe {
        ShowWindow(hw as _, if cfg!(feature = "test-input") && std::env::var_os("PLUME_NOFOCUS").is_some() { SW_SHOWNOACTIVATE } else { SW_SHOWNORMAL });
        if std::env::var_os("PLUME_NOFOCUS").is_none() { SetForegroundWindow(hw as _); }
        // Looking through the app's files can take a moment, so the window comes first.
        SetTimer(hw as _, 1, 30, None);
    }
    run(&mut e);
}

/// Lets someone choose a picture, or a file with icons in it.
fn choose(owner: H) -> Option<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    unsafe {
        let mut b = vec![0u16; 2000];
        let filter = wide("Pictures and icons\0*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.tif;*.tiff;*.heic;*.avif;*.ico;*.exe;*.dll\0All files\0*.*\0");
        let title = wide("Choose a picture");
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = owner as _;
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = b.as_mut_ptr();
        o.nMaxFile = b.len() as u32;
        o.lpstrTitle = title.as_ptr();
        o.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;
        (GetOpenFileNameW(&mut o) != 0).then(|| unwide(&b))
    }
}
fn ext(p: &str) -> String { Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() }

/// True when two pictures look alike, also when one of them was enlarged.
fn same(a: &Image, b: &Image) -> bool {
    if a.w != b.w || a.h != b.h { return false }
    let far: u64 = a.px.iter().zip(&b.px).map(|(p, q)| (0..4).map(|i| (p >> (i * 8) & 255).abs_diff(q >> (i * 8) & 255) as u64).sum::<u64>()).sum();
    far / (a.px.len().max(1) as u64 * 4) < 4
}

impl Ed {
    fn hot(&self, r: R) -> bool { r.has(self.mouse.0, self.mouse.1) }
    /// True when the icon is drawn in a color that can be picked.
    fn inked(&self) -> bool { match self.look.src { Src::Sym(_) => self.look.color > 0, _ => self.look.color > 1 } }
    fn own_at(&self, px: i32) -> Option<Image> {
        match self.what {
            What::Start => Some(looks::panes(px, self.cfg.color(K::Text))),
            What::Files => crate::fshell::folder_image(px),
            What::App(_) => com::icon(&self.launch, px).or_else(|| com::icon(&self.exe, px)),
        }
    }
    fn pic(&self, id: &str) -> Option<Image> { self.pics.iter().find(|p| p.0 == id).map(|p| p.1.clone()).or_else(|| looks::load(id)) }
    fn render(&self, l: &Look, px: i32) -> Option<Image> {
        let tint = if self.what == What::Start { (0, 0) } else { (self.cfg.get(K::IconTint), self.cfg.color(K::TintColor)) };
        looks::render(l, px, self.cfg.color(K::Text), tint, |z| self.own_at(z), |n| self.pic(n))
    }
    /// Adds a picture to a tab and returns its name.
    fn add(&mut self, im: Image, tab: usize) -> String {
        let id = looks::id(&im);
        if !self.pics.iter().any(|p| p.0 == id) { self.pics.push((id.clone(), im, tab)) }
        id
    }
    fn load(&mut self) {
        self.loading = false;
        self.own = self.own_at((44. * self.s) as i32);
        if let Src::Pic(n) = self.look.src.clone() { if let Some(im) = looks::load(&n) { self.pics.push((n, im, 2)); self.tab = 2 } else { self.say("The picture of this icon is gone. Choose another one", true) } }
        if !matches!(self.what, What::App(_)) { return }
        let mut files = vec![];
        for f in [&self.exe, &self.launch] { if ["exe", "ico"].contains(&ext(f).as_str()) && !files.contains(f) { files.push(f.clone()) } }
        // Many apps keep other versions of their icon beside the program.
        if let Some(d) = Path::new(&self.exe).parent().filter(|d| d.is_absolute()) { files.extend(std::fs::read_dir(d).into_iter().flatten().flatten().take(4000).map(|f| f.path().to_string_lossy().into_owned()).filter(|f| ext(f) == "ico").take(12)) }
        // The app's present icon is there already.
        let own = self.own_at(looks::SIDE);
        for f in files {
            let room = MOST.saturating_sub(self.pics.len());
            if room > 0 { for im in com::file_icons(&f, room) { if !own.as_ref().is_some_and(|o| same(o, &im)) { self.add(im, 0); } } }
        }
    }
    fn say(&mut self, t: impl Into<String>, bad: bool) { self.note = t.into(); self.bad = bad; self.dirty = true }
    fn open_file(&mut self, p: &str) {
        let p = if ext(p) == "lnk" { com::lnk_target(p).unwrap_or_default() } else { p.to_string() };
        self.tab = 2;
        self.say("", false);
        unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_WAIT)); }
        let icons = if ["exe", "dll", "ico", "icl", "cpl", "scr"].contains(&ext(&p).as_str()) { com::file_icons(&p, MOST) } else { vec![] };
        let r = match icons.len() {
            0 if ["exe", "dll", "icl", "cpl", "scr"].contains(&ext(&p).as_str()) => Err("There are no icons in that file"),
            0 if ["svg", "svgz"].contains(&ext(&p).as_str()) => Err("SVG drawings do not work here. Save it as PNG first"),
            0 => com::picture(&p, looks::SIDE).map(|i| vec![i]),
            _ => Ok(icons),
        };
        unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW)); }
        match r {
            Err(t) => self.say(t, true),
            Ok(v) => {
                let n = v.len();
                let ids: Vec<String> = v.into_iter().map(|i| self.add(i, 2)).collect();
                // What was just opened belongs where it can be seen, also when the app has the same icon.
                for p in &mut self.pics { if ids.contains(&p.0) { p.2 = 2 } }
                self.pick(Src::Pic(ids[0].clone()));
                if n > 1 { self.say(format!("{n} icons found. Pick one"), false) }
            }
        }
    }
    /// Another picture keeps the colors and background, as far as they mean the same for it.
    fn pick(&mut self, src: Src) {
        let was = matches!(self.look.src, Src::Sym(_));
        let sym = matches!(src, Src::Sym(_));
        if sym != was {
            self.look.color = match (sym, self.look.color) { (true, 0 | 1) => 0, (true, _) => 3, (false, _) => 0 };
            let start = self.what == What::Start;
            self.look.size = if self.look.plate > 0 { 64 } else if sym && start { looks::START_SIZE } else if sym { 90 } else { 100 };
        }
        self.plain = src == Src::Own;
        self.look.src = src;
        self.dirty = true;
    }
    fn save(&mut self) {
        if !changed(&self.look, &self.first, self.plain) { return self.close() }
        // From here on no other window of Plume may save, or clear away a picture that is not in the settings yet.
        let _held = hold();
        // The bar may have changed something since the editor opened.
        let mut c = Cfg::load();
        if c.stuck { return self.say("Plume's settings are in use by another program, so nothing was changed. Try again in a moment.", true) }
        if let Src::Pic(n) = &self.look.src {
            match self.pics.iter().find(|p| p.0 == *n) {
                Some(p) => if looks::store(&p.1).is_err() { return self.say("The picture could not be saved. Is the disk full, or Plume's folder read-only?", true) },
                None => if looks::load(n).is_none() { return self.say("The picture of this icon is missing. Choose another one.", true) },
            }
        }
        if !put(&mut c, &self.what, &self.name, &self.look) { return self.say(format!("{} is no longer pinned to the bar", self.name), true) }
        if !c.save() { return self.say("The icon could not be saved. Is the disk full, or Plume's folder read-only?", true) }
        let d = Cfg::load();
        if d.stuck || (&d.start_pic, &d.files_pic) != (&c.start_pic, &c.files_pic) || d.pins != c.pins || d.get(K::StartIcon) != c.get(K::StartIcon) { return self.say("The icon could not be saved. Is the disk full, or Plume's folder read-only?", true) }
        looks::sweep(&d);
        unsafe {
            PostMessageW(crate::ui::bar() as _, M_RELOAD, 0, 0);
            let h = FindWindowW(wide(SETTINGS).as_ptr(), std::ptr::null());
            if !h.is_null() { PostMessageW(h, M_RELOAD, 0, 0); }
        }
        self.close()
    }
    fn close(&mut self) { self.quit = true; unsafe { DestroyWindow(self.h as _); PostQuitMessage(0) } }

    // ---- drawing ----
    fn chip(&mut self, cv: &mut Canvas, r: R, t: &str, on: bool, a: Act) {
        cv.rrect(r, 7. * self.s, if on { AC } else if self.hot(r) { 0xFF3A3F4A } else { FIELD });
        cv.text(r, t, font(12.5 * self.s), if on { 0xFF15181F } else { TX }, 1, 1);
        self.zones.push((r, a));
    }
    /// A row of chips with a caption. Returns where the next row starts.
    fn chips(&mut self, cv: &mut Canvas, x: f32, y: f32, head: &str, list: &[(&str, bool, Act)]) -> f32 {
        let s = self.s;
        cv.text(R::new(x, y, 82. * s, 30. * s), head, font(12.5 * s), DIM, 0, 1);
        let mut at = x + 84. * s;
        for (t, on, a) in list { let w = text_w(t, font(12.5 * s)) + 22. * s; self.chip(cv, R::new(at, y, w, 30. * s), t, *on, *a); at += w + 6. * s }
        y + 40. * s
    }
    fn draw(&mut self) {
        let mut cv = std::mem::replace(&mut self.cv, Canvas::new(1, 1));
        self.paint(&mut cv);
        self.cv = cv;
        self.blit();
    }
    fn blit(&self) { unsafe { let d = GetDC(self.h as _); BitBlt(d, 0, 0, self.cv.w, self.cv.h, self.cv.dc, 0, 0, SRCCOPY); ReleaseDC(self.h as _, d); } }
    fn paint(&mut self, cv: &mut Canvas) {
        let (s, w, h) = (self.s, cv.w as f32, cv.h as f32);
        self.zones.clear();
        cv.clear(BG);
        self.side(cv, h);
        let (x, w) = (264. * s, w - 264. * s - 20. * s);
        // Which pictures to choose from.
        let mut at = x;
        for (i, t) in TABS.iter().enumerate() {
            let t = match (i, &self.what) { (0, What::Start) => "Windows symbol", (0, What::Files) => "Folder", _ => t };
            let cw = text_w(t, font(12.5 * s)) + 30. * s;
            self.chip(cv, R::new(at, 18. * s, cw, 32. * s), t, self.tab == i, Act::Tab(i));
            at += cw + 8. * s;
        }
        let low = 206. * s;
        let area = R::new(x, 62. * s, w, (h - low - 74. * s).max(60. * s));
        cv.rrect(area, 10. * s, SIDE);
        self.grid(cv, area);
        self.options(cv, x, w, area.y + area.h + 12. * s);
    }
    fn side(&mut self, cv: &mut Canvas, h: f32) {
        let s = self.s;
        cv.rrect(R::new(0., 0., 244. * s, h), 0., SIDE);
        let (big, real) = ((128. * s) as i32, self.cfg.f(K::IconSize) * s);
        if self.shot.as_ref().is_none_or(|x| x.look != self.look) && !self.loading { self.shot = Some(Shot { look: self.look.clone(), big: self.render(&self.look, big), real: self.render(&self.look, real.round() as i32) }) }
        // Both on the bar's own color, since that is where the icon will be.
        let bar = mix(0xFF3A3F4A, self.cfg.color(K::Bg) | 0xFF000000, (self.cfg.color(K::Bg) >> 24) as f32 / 255.);
        let c = R::new(22. * s, 22. * s, 200. * s, 200. * s);
        cv.rrect(c, 14. * s, bar);
        let b = R::new(22. * s, 234. * s, 200. * s, real.max(24. * s) + 20. * s);
        cv.rrect(b, 12. * s, bar);
        if let Some(x) = &self.shot {
            for (im, r) in [(&x.big, c), (&x.real, b)] { if let Some(im) = im { cv.image(im, Blit::at((r.x + (r.w - im.w as f32) / 2.).round() + im.w as f32 / 2., (r.y + (r.h - im.h as f32) / 2.).round() + im.h as f32 / 2., im.w as f32, im.h as f32)) } }
            if x.big.is_none() { cv.text(c, "No icon found", font(12.5 * s), DIM, 1, 1) }
        }
        cv.text(R::new(22. * s, b.y + b.h + 6. * s, 200. * s, 18. * s), "Size on your bar", font(11.5 * s), DIM, 1, 1);
        cv.text(R::new(22. * s, b.y + b.h + 30. * s, 200. * s, 22. * s), &self.name.clone(), bold(14. * s), TX, 1, 1);
        // Messages wrap inside the panel.
        let mut y = b.y + b.h + 60. * s;
        let (mut line, col) = (String::new(), if self.bad { 0xFFFF8A80 } else { AC });
        for word in self.note.split(' ').chain(["\n"]) {
            let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if word == "\n" || text_w(&next, font(12.5 * s)) > 200. * s { if y + 18. * s < h - 150. * s { cv.text(R::new(22. * s, y, 200. * s, 18. * s), &line, font(12.5 * s), col, 1, 1) } y += 18. * s; line = word.into() } else { line = next }
        }
        let r = |k: f32| R::new(22. * s, h - (18. + 42. * k) * s - 34. * s, 200. * s, 34. * s);
        self.chip(cv, r(2.), "Back to the original", false, Act::Original);
        self.chip(cv, r(1.), "Cancel", false, Act::Cancel);
        self.chip(cv, r(0.), "Save", true, Act::Save);
    }
    fn grid(&mut self, cv: &mut Canvas, a: R) {
        let s = self.s;
        let mut tiles: Vec<Act> = match self.tab { 0 => vec![Act::Own], 1 => (0..SYMBOLS.len()).map(Act::Sym).collect(), _ => vec![Act::File] };
        if self.tab != 1 { tiles.extend(self.pics.iter().enumerate().filter(|p| p.1 .2 == self.tab).map(|p| Act::Pic(p.0))) }
        let t = if self.tab == 1 { 52. * s } else { 68. * s };
        let inner = a.inset(10. * s);
        let n = ((inner.w - 8. * s) / t).floor().max(1.) as usize;
        self.max = (tiles.len().div_ceil(n) as f32 * t - inner.h).max(0.);
        self.scroll = self.scroll.min(self.max);
        cv.set_clip(Some(inner));
        for (i, act) in tiles.iter().enumerate() {
            let r = R::new(inner.x + (i % n) as f32 * t, inner.y + (i / n) as f32 * t - self.scroll, t, t).inset(3. * s);
            if r.y > inner.y + inner.h || r.y + r.h < inner.y { continue }
            let on = match (*act, &self.look.src) { (Act::Own, Src::Own) => true, (Act::Sym(k), Src::Sym(n)) => SYMBOLS[k].0 == n, (Act::Pic(k), Src::Pic(n)) => self.pics[k].0 == *n, _ => false };
            let hot = self.hot(r) && self.hot(inner);
            if on || hot || *act == Act::File { cv.rrect(r, 9. * s, if on { 0x308AB4FF } else if hot { 0x1CFFFFFF } else { 0x0CFFFFFF }) }
            if on { cv.stroke(r, 9. * s, 1.5 * s, AC) }
            let mid = ((r.x + r.w / 2.).round(), (r.y + r.h / 2.).round());
            match *act {
                Act::Own => if let Some(im) = &self.own { cv.image(im, Blit::at(mid.0, mid.1, 44. * s, 44. * s)) },
                Act::Pic(k) => {
                    let p = &mut self.pics[k].1;
                    if p.small.is_empty() { *p = p.clone().with_sizes(&[(44. * s) as i32]) }
                    cv.image(p, Blit::at(mid.0, mid.1, 44. * s, 44. * s));
                }
                Act::Sym(k) => {
                    let px = (30. * s).round() as i32;
                    if let Some(im) = self.syms.get(&k).or(None) { cv.image(im, Blit { ink: TX, ..Blit::at(mid.0, mid.1, px as f32, px as f32) }) }
                    else if let Some(im) = looks::symbol(SYMBOLS[k].0, px) { cv.image(&im, Blit { ink: TX, ..Blit::at(mid.0, mid.1, px as f32, px as f32) }); self.syms.insert(k, im); }
                }
                _ => { cv.text(R::new(r.x, r.y + 6. * s, r.w, 28. * s), "\u{E710}", glyph(16. * s), AC, 1, 1); cv.text(R::new(r.x, r.y + 34. * s, r.w, 18. * s), "Open", font(11.5 * s), TX, 1, 1) }
            }
            // Only the part that can be seen can be clicked.
            let y0 = r.y.max(inner.y);
            self.zones.push((R::new(r.x, y0, r.w, (r.y + r.h).min(inner.y + inner.h) - y0), *act));
            if hot { if let Act::Sym(k) = act { let n = SYMBOLS[*k].0; let f = font(11.5 * s); let w = text_w(n, f); cv.text(R::new((r.x + (r.w - w) / 2.).max(inner.x).min(inner.x + inner.w - w - 8. * s), r.y + r.h - 13. * s, w + 4. * s, 14. * s), n, f, AC, 0, 1) } }
        }
        let hint = match (self.tab, tiles.len()) {
            _ if self.loading => "Looking for icons...",
            (0, 1) if matches!(self.what, What::App(_)) => "This app has no other icons",
            (2, 1) => "Open a picture or a program from this PC, or drop one here",
            _ => "",
        };
        if !hint.is_empty() { cv.text(R::new(inner.x + 78. * s, inner.y, inner.w - 84. * s, 68. * s), hint, font(12.5 * s), DIM, 0, 1) }
        cv.set_clip(None);
        if self.max > 0. {
            let k = inner.h / (inner.h + self.max);
            cv.rrect(R::new(a.x + a.w - 8. * s, inner.y + (inner.h * (1. - k)) * self.scroll / self.max, 4. * s, inner.h * k), 2. * s, 0x50FFFFFF);
        }
    }
    fn options(&mut self, cv: &mut Canvas, x: f32, w: f32, y: f32) {
        let s = self.s;
        let c = self.look.color;
        let sym = matches!(self.look.src, Src::Sym(_));
        let y1 = if sym { self.chips(cv, x, y, "Color", &[("Bar's text", c == 0, Act::Color(0)), ("Own color", c > 0, Act::Color(3))]) }
            else { self.chips(cv, x, y, "Color", &[("Original", c == 0, Act::Color(0)), ("Gray", c == 1, Act::Color(1)), ("Tint", c == 2, Act::Color(2)), ("Solid", c == 3, Act::Color(3))]) };
        let p = self.look.plate;
        let y2 = self.chips(cv, x, y1, "Background", &[("None", p == 0, Act::Plate(0)), ("Rounded", p == 1, Act::Plate(1)), ("Circle", p == 2, Act::Plate(2))]);
        cv.text(R::new(x, y2, 82. * s, 30. * s), "Size", font(12.5 * s), DIM, 0, 1);
        let t = R::new(x + 88. * s, y2 + 13. * s, 160. * s, 4. * s);
        let k = (self.look.size - 30) as f32 / 70.;
        cv.rrect(t, 2. * s, 0xFF3A3E48);
        cv.rrect(R::new(t.x, t.y, t.w * k, t.h), 2. * s, AC);
        cv.circle(t.x + t.w * k, t.y + 2. * s, if self.drag == Some(Act::Size) { 8.5 } else { 7. } * s, 0xFFFFFFFF);
        cv.text(R::new(t.x + t.w + 12. * s, y2, 50. * s, 30. * s), &format!("{}%", self.look.size), font(12.5 * s), DIM, 0, 1);
        self.zones.push((R::new(t.x, y2, t.w, 30. * s), Act::Size));

        // The color mixer, for the icon or its background.
        let (ink, plate) = (self.inked(), p > 0);
        let px = x + 356. * s;
        let pw = (x + w - px).min(260. * s);
        cv.rrect(R::new(px - 14. * s, y, s, 180. * s), 0., LINE);
        if !ink && !plate { return cv.text(R::new(px, y, pw, 60. * s), "Colors appear here", font(12.5 * s), DIM, 0, 1) }
        if self.back && !plate || !self.back && !ink { self.back = plate && !ink; self.mix() }
        if ink && plate {
            let half = (pw - 6. * s) / 2.;
            self.chip(cv, R::new(px, y, half, 26. * s), "Icon", !self.back, Act::Edit(false));
            self.chip(cv, R::new(px + half + 6. * s, y, half, 26. * s), "Background", self.back, Act::Edit(true));
        } else { cv.text(R::new(px, y, pw, 26. * s), if plate { "Background color" } else { "Icon color" }, font(12.5 * s), DIM, 0, 1) }
        let (hh, sat, val) = self.hsv;
        let sv = R::new(px, y + 34. * s, pw, 84. * s);
        let n = 48;
        for k in 0..n { let bw = sv.w / n as f32; cv.grad(R::new((sv.x + k as f32 * bw).floor(), sv.y, bw.ceil(), sv.h), 0., wins::hsv(hh, k as f32 / (n - 1) as f32, 1.), 0xFF000000, false) }
        let q = (sv.x + sat * sv.w, sv.y + (1. - val) * sv.h);
        cv.circle(q.0, q.1, 7. * s, 0xFFFFFFFF);
        cv.circle(q.0, q.1, 5. * s, wins::hsv(hh, sat, val));
        self.zones.push((sv, Act::Sv));
        let hu = R::new(px, sv.y + sv.h + 12. * s, pw, 12. * s);
        for k in 0..n { let bw = hu.w / n as f32; cv.rrect(R::new((hu.x + k as f32 * bw).floor(), hu.y, bw.ceil(), hu.h), 0., wins::hsv(k as f32 / n as f32, 1., 1.)) }
        cv.circle(hu.x + hh * hu.w, hu.y + hu.h / 2., 8. * s, 0xFFFFFFFF);
        cv.circle(hu.x + hh * hu.w, hu.y + hu.h / 2., 6. * s, wins::hsv(hh, 1., 1.));
        self.zones.push((R::new(hu.x, hu.y - 5. * s, hu.w, hu.h + 10. * s), Act::Hue));
        let step = (pw - 18. * s) / (SWATCHES.len() - 1) as f32;
        for (k, c) in SWATCHES.iter().enumerate() {
            let q = (px + 9. * s + step * k as f32, hu.y + 32. * s);
            cv.circle(q.0, q.1, 9. * s, 0x60FFFFFF);
            cv.circle(q.0, q.1, 8. * s, c | 0xff000000);
            self.zones.push((R::new(q.0 - 11. * s, q.1 - 11. * s, 22. * s, 22. * s), Act::Swatch(*c)));
        }
    }

    // ---- input ----
    /// Shows the color in use in the mixer.
    fn mix(&mut self) { self.hsv = to_hsv(if self.back { self.look.back } else { self.look.ink }) }
    fn paint_with(&mut self, c: u32) { if self.back { self.look.back = c | 0xFF000000 } else { self.look.ink = c | 0xFF000000 } }
    fn drag_to(&mut self) {
        let Some(a) = self.drag else { return };
        let Some(r) = self.zones.iter().find(|z| z.1 == a).map(|z| z.0) else { return };
        let k = ((self.mouse.0 - r.x) / r.w).clamp(0., 1.);
        match a {
            Act::Size => return self.look.size = 30 + (k * 70.).round() as i32,
            Act::Sv => { self.hsv.1 = k; self.hsv.2 = 1. - ((self.mouse.1 - r.y) / r.h).clamp(0., 1.) }
            Act::Hue => self.hsv.0 = k.min(0.999),
            _ => return,
        }
        let (h, s, v) = self.hsv;
        self.paint_with(wins::hsv(h, s, v));
    }
    fn down(&mut self) {
        let Some(a) = self.zones.iter().rev().find(|z| self.hot(z.0)).map(|z| z.1) else { return };
        self.dirty = true;
        self.say("", false);
        match a {
            Act::Tab(i) => { self.tab = i; self.scroll = 0.; self.target = 0. }
            Act::Own => self.pick(Src::Own),
            Act::Sym(i) => self.pick(Src::Sym(SYMBOLS[i].0.into())),
            Act::Pic(i) => self.pick(Src::Pic(self.pics[i].0.clone())),
            Act::File => if let Some(p) = choose(self.h) { self.open_file(&p) },
            Act::Color(i) => { self.look.color = i; if self.inked() { self.back = false; self.mix() } }
            Act::Plate(i) => {
                // An icon needs some room around it on a background.
                if self.look.plate == 0 && i > 0 && self.look.size > 80 { self.look.size = 64 } else if i == 0 && self.look.plate > 0 && self.look.size == 64 { self.look.size = if matches!(self.look.src, Src::Sym(_)) { 90 } else { 100 } }
                self.look.plate = i;
                if i > 0 { self.back = true; self.mix() }
            }
            Act::Edit(b) => { self.back = b; self.mix() }
            Act::Swatch(c) => { self.paint_with(c); self.mix() }
            Act::Size | Act::Sv | Act::Hue => { self.drag = Some(a); unsafe { SetCapture(self.h as _); } self.drag_to() }
            Act::Save => self.save(),
            Act::Cancel => self.close(),
            Act::Original => { self.look = Look::default(); self.plain = true; self.tab = 0; self.say("Press Save to go back to the original", false) }
        }
    }
}

impl Handler for Ed {
    fn event(&mut self, e: Ev) {
        if e.h != self.h || self.quit { return }
        match e.msg {
            WM_MOUSEMOVE => { self.mouse = e.xy(); self.drag_to(); self.dirty = true }
            WM_MOUSELEAVE => { if self.drag.is_none() { self.mouse = (-1., -1.) } self.dirty = true }
            WM_LBUTTONDOWN => { self.mouse = e.xy(); self.down() }
            WM_LBUTTONUP => { if self.drag.take().is_some() { unsafe { ReleaseCapture(); } } self.dirty = true }
            WM_CAPTURECHANGED => { self.drag = None; self.dirty = true }
            WM_MOUSEWHEEL => { self.target = (self.target - e.wheel() * 110. * self.s).clamp(0., self.max); self.dirty = true }
            WM_KEYDOWN => match e.wp as u16 { VK_ESCAPE => self.close(), VK_RETURN => self.save(), _ => {} },
            WM_DROPFILES => unsafe {
                use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW};
                let mut b = [0u16; 2000];
                DragQueryFileW(e.wp as _, 0, b.as_mut_ptr(), b.len() as u32);
                DragFinish(e.wp as _);
                self.open_file(&unwide(&b));
            },
            WM_TIMER => { unsafe { KillTimer(self.h as _, e.wp); } if self.loading { self.load() } self.dirty = true }
            WM_SIZE => { let (w, h) = ((e.lp & 0xffff) as i32, (e.lp >> 16 & 0xffff) as i32); if w > 0 && h > 0 { self.cv = Canvas::new(w, h); self.draw() } }
            WM_PAINT => self.blit(),
            WM_CLOSE => self.close(),
            _ => {}
        }
    }
    fn busy(&self) -> bool { !self.quit && (self.dirty || self.scroll != self.target) }
    fn fps(&self) -> f32 { 60. }
    fn frame(&mut self, dt: f32) {
        self.dirty = false;
        self.target = self.target.min(self.max);
        crate::anim::approach(&mut self.scroll, self.target, 20., dt);
        if (self.scroll - self.target).abs() < 0.5 { self.scroll = self.target }
        self.draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Pin;
    fn cfg() -> Cfg { let mut c = Cfg::default(); c.pins = ["A", "B"].map(|n| Pin { name: n.into(), launch: format!("C:\\{n}.lnk"), exe: String::new(), look: String::new() }).to_vec(); c }

    #[test]
    fn a_choice_lands_on_its_app_and_can_be_undone() {
        let mut c = cfg();
        let l = Look { src: Src::Sym("Rocket".into()), ..Look::default() };
        let b = What::App("c:\\b.LNK".into());
        assert!(put(&mut c, &b, "B", &l));
        assert_eq!((c.pins[0].look.as_str(), Look::parse(&c.pins[1].look)), ("", Some(l.clone())));
        // The pin was repaired after an app update in the meantime.
        c.pins[1].launch = "D:\\new.lnk".into();
        assert!(put(&mut c, &b, "B", &Look::default()));
        assert!(c.pins[1].look.is_empty());
        assert!(!put(&mut c, &What::App("x".into()), "X", &l));
        // Two apps with one name: better no icon than one on the wrong app.
        c.pins[0].name = "B".into();
        assert!(!put(&mut c, &b, "B", &l) && c.pins.iter().all(|p| p.look.is_empty()));
        assert!(put(&mut c, &What::App("d:\\NEW.lnk".into()), "B", &l) && c.pins[0].look.is_empty() && !c.pins[1].look.is_empty());
        assert!(mark("C:\\A.lnk") == mark("c:\\a.LNK") && mark("C:\\A.lnk") != mark("C:\\B.lnk") && mark("") != 0);
        assert!(put(&mut c, &What::Files, "", &l) && !c.files_pic.is_empty());
    }
    #[test]
    fn the_start_button_takes_a_picture_and_goes_back() {
        let mut c = cfg();
        c.apply("start_icon = Rocket");
        assert_eq!(opening(&c, &What::Start, "").src, Src::Sym("Rocket".into()));
        // Older symbols cannot be edited, but the way back has to work for them too.
        for n in ["Grid", "Heart"] {
            c.apply(&format!("start_icon = {n}"));
            let first = opening(&c, &What::Start, "");
            assert!(first == Look::default() && !changed(&first, &first, false) && changed(&Look::default(), &first, true), "{n}");
        }
        let l = Look { color: 3, ink: 0xFF00FF00, ..Look::default() };
        assert!(put(&mut c, &What::Start, "", &l));
        let mut d = Cfg::default();
        d.apply(&c.to_ini());
        assert_eq!(opening(&d, &What::Start, &d.start_pic), l);
        let im = looks::start(&d, 48).unwrap();
        assert!(im.px.contains(&0xFF00FF00));
        put(&mut d, &What::Start, "", &Look::default());
        assert_eq!((d.get(K::StartIcon), d.start_pic.as_str(), looks::start(&d, 48).is_none()), (0, "", true));
        // "Custom" without a picture falls back to the Windows symbol.
        d.set(K::StartIcon, custom());
        assert!(looks::start(&d, 48).is_none());
        d.apply("start_icon = Rocket");
        assert_eq!(looks::start(&d, 48).unwrap().w, 48);
    }

    fn file(name: &str, b: &[u8]) -> String { let p = std::env::temp_dir().join(format!("plume-{}-{name}", std::process::id())); std::fs::write(&p, b).unwrap(); p.to_string_lossy().into_owned() }
    /// A plain 32 bit bitmap that claims to be `w` by `h`.
    fn bmp(w: i32, h: i32, px: &[u32]) -> Vec<u8> {
        let mut b = b"BM".to_vec();
        for v in [54 + px.len() as u32 * 4, 0, 54, 40, w as u32, h as u32, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] { b.extend(v.to_le_bytes()) }
        // Rows of 24 bit pixels are filled up to four bytes, so tests use widths of four.
        for p in px { b.extend(&p.to_le_bytes()[..3]) }
        b
    }
    #[test]
    fn pictures_are_read_and_bad_ones_refused() {
        com::init();
        let good = file("good.bmp", &bmp(4, 2, &[0x112233; 8]));
        let im = com::picture(&good, 256).unwrap();
        assert_eq!((im.w, im.h, im.px[0], im.px[4], im.px[8]), (4, 4, 0, 0xFF112233, 0xFF112233));
        // Reduced to fit, and still a square.
        assert_eq!(com::picture(&good, 2).unwrap().px.len(), 4);
        let mut names = vec![good];
        let mut bad = |n: &str, b: &[u8]| { let f = file(n, b); let r = com::picture(&f, 256); names.push(f); r.err().unwrap_or_else(|| panic!("{n} was read")) };
        for (n, b) in [("empty.png", &b""[..]), ("text.png", b"hello, not a picture"), ("cut.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0"), ("cut.jpg", b"\xFF\xD8\xFF\xE0\0\x10JFIF\0"), ("cut.gif", b"GIF89a\xff\xff\xff\xff"), ("cut.ico", b"\0\0\x01\0\xff\xff")] { bad(n, b); }
        // Headers that promise far more than there is.
        bad("huge.bmp", &bmp(60_000, 60_000, &[0; 4]));
        // One bit for each pixel: a small file that would need 260 MB once opened.
        let mut area = bmp(8_096, 8_000, &[]);
        area.splice(28..30, [1, 0]);
        area[10] = 62;
        area.extend([0, 0, 0, 0, 255, 255, 255, 0]);
        area.resize(62 + 1012 * 8000, 0xAA);
        assert!(bad("area.bmp", &area).contains("too large"));
        assert!(bad("wide.bmp", &bmp(20_000, 4, &[0; 80_000])).contains("too large"));
        bad("minus.bmp", &bmp(-5, 4, &[0; 4]));
        bad("zero.bmp", &bmp(0, 0, &[]));
        let big = file("big.png", b"");
        std::fs::File::options().write(true).open(&big).unwrap().set_len(5 << 30).unwrap();
        let t = std::time::Instant::now();
        assert!(com::picture(&big, 256).err().unwrap().contains("32 MB") && t.elapsed().as_secs() < 2);
        assert!(com::picture(&std::env::temp_dir().to_string_lossy(), 256).is_err());
        assert!(com::picture("C:\\nothing\\here.png", 256).is_err());
        assert!(com::file_icons(&big, 9).is_empty() && com::file_icons(&names[2], 9).is_empty() && com::file_icons(&"x".repeat(400), 9).is_empty());
        names.push(big);
        for n in names { let _ = std::fs::remove_file(n); }
        // A program's own icons.
        let v = com::file_icons("C:\\Windows\\explorer.exe", 5);
        assert!((2..=5).contains(&v.len()) && v.iter().all(|i| i.w == i.h && i.w <= 256));
    }
}

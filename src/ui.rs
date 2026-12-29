//! The settings window. It runs as its own process, so it costs nothing once closed.
//! Drawing and hit-testing happen together: each control records its rectangle and what it does.
use crate::skin::{apply_look, Skin, FAMILIES, LOOKS};
use crate::canvas::*;
use crate::menus::SCmd;
use crate::settings::*;
use crate::win::*;
use crate::widgets::{self, Data, Timer};
use crate::{com, online, wins};

#[derive(Clone, Copy, PartialEq, Debug)]
enum StartOp { Add, Style(i32), Move(i32), Remove }
#[derive(Clone, PartialEq, Debug)]
enum Act { StartLook(usize), StartWid(StartOp, usize), StartOpen, Tab(usize), Theme(usize), Look(usize), Undo, File(String), SaveTheme, Slider(usize), Toggle(usize), Pick(usize), PickBar, FindEnd, Default(usize), ThemeName(String), ThemeDel(String), Licenses, Option(usize, i32), Color(usize), Sv, Hue, Alpha, Swatch(u32), Chip(Option<(usize, usize)>, String), Unchip(usize, usize), Update, Play(usize), Sys(usize), Reset, Bar, Folder, Block, Add(usize), Sel(u32), Del(u32), City, Search, Place(usize), Pace(usize, i32), TrayAt(usize, usize), TrayUp(usize, bool), AlignTo(u32), Align(u32), RunAdd, RunDel(usize), Name(usize), EditStart, EditFiles }

const TABS: &[(&str, &str)] = &[("\u{E790}", "Themes"), ("\u{E75A}", "Bar"), ("\u{E71D}", "Icons"), ("\u{E80A}", "Layout"), ("\u{F158}", "Widgets"), ("\u{E805}", "Animations"), ("\u{E700}", "Start and menus"), ("\u{E737}", "Windows"), ("\u{E713}", "Behavior"), ("\u{E8B7}", "Files")];
/// The page about the file explorer.
pub const FILES_TAB: usize = 9;
const PAGES: [Option<Page>; 10] = [None, Some(Page::Bar), Some(Page::Icons), None, Some(Page::Widgets), Some(Page::Anim), Some(Page::Menus), Some(Page::Windows), Some(Page::Behavior), Some(Page::Files)];
/// Rows from here on belong to the selected desktop widget instead of the main option table.
const W0: usize = 10_000;
/// Names in a list of fonts are drawn in the font they stand for.
fn in_face(list: &[&str], i: usize, size: f32) -> Font { Font { face: if list.len() == crate::fonts::NAMES.len() { i as u8 } else { 0 }, ..font(size) } }
pub const BG: u32 = 0xFF17181D;
pub const SIDE: u32 = 0xFF121317;
pub const CARD: u32 = 0xFF1F2127;
pub const LINE: u32 = 0x14FFFFFF;
pub const TX: u32 = 0xFFECEDF1;
pub const DIM: u32 = 0xFF9A9DA8;
pub const AC: u32 = 0xFF8AB4FF;
pub const FIELD: u32 = 0xFF2B2E36;

const PERS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const ADV: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const CTX: &str = "Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}";
/// Windows' own switches. These read and write the real Windows setting.
const SYS: &[(&str, &str, bool)] = &[
    ("Dark mode for apps", "", false),
    ("Dark mode for Windows", "", false),
    ("Transparency effects", "", false),
    ("Classic right-click menu", "Takes effect after you sign out and back in", false),
    ("Show file extensions", "New Explorer windows pick this up", false),
    ("Start Plume when you sign in", "", true),
];

struct Ui {
    h: H, cv: Canvas, cfg: Cfg, s: f32, tab: usize, zones: Vec<(R, Act)>, mouse: (f32, f32), scroll: f32, target: f32, max: f32,
    drag: Option<Act>, pick: Option<usize>, pick_top: usize, color: Option<usize>, hsv: (f32, f32, f32), chip: Option<(Option<(usize, usize)>, String)>, grab: (f32, f32), drops: Vec<(R, i32, usize)>, dirty: bool, pending: bool, themes: Vec<String>, quit: bool, note: String,
    sel: Option<u32>, light: bool, city: Option<String>, searching: bool, places: Vec<online::Place>, demo: Data, align_to: u32, undo: Option<Cfg>, known: Option<String>, naming: Option<(usize, String)>, theme: Option<(String, String)>, find: String, faces: std::collections::HashMap<String, Option<Image>>,
}

pub fn run_settings() {
    com::init();
    register(SETTINGS, Some(wndproc));
    let (_, work, s) = work_area(0);
    let (w, h) = ((980. * s) as i32, ((760. * s) as i32).min(work.bottom - work.top - 40));
    set_min_size((760. * s) as i32, (480. * s) as i32);
    let hw = create(SETTINGS, "Plume settings", 0, WS_OVERLAPPEDWINDOW, [(work.left + work.right - w) / 2, (work.top + work.bottom - h) / 2, w, h]);
    wins::attr(hw, DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    wins::attr(hw, DWMWA_CAPTION_COLOR, 0x00171312);
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hw as _, &mut r); }
    let mut u = Ui {
        h: hw, cv: Canvas::new(r.right, r.bottom), cfg: Cfg::load(), s, tab: 0, zones: vec![], mouse: (-1., -1.), scroll: 0., target: 0., max: 0., drag: None, pick: None, pick_top: 0, color: None, hsv: (0., 0., 0.), chip: None, grab: (0., 0.),
        drops: vec![], dirty: true, pending: false, themes: vec![], quit: false, note: String::new(), undo: None, known: crate::update::known(),
        sel: None, light: true, city: None, searching: false, places: vec![], demo: Data::new(), align_to: 1, naming: None, theme: None, find: String::new(), faces: Default::default(),
    };
    u.demo = Data::demo(&u.cfg);
    if let Some(t) = std::env::args().nth(2).and_then(|t| t.parse::<usize>().ok()) { u.tab = t.min(TABS.len() - 1) }
    u.scan();
    u.draw();
    unsafe { ShowWindow(hw as _, SW_SHOWNORMAL); SetForegroundWindow(hw as _); }
    run(&mut u);
}

pub fn bar() -> H { unsafe { FindWindowW(wide(BAR).as_ptr(), std::ptr::null()) as H } }

// Asked on every redraw, so remember the answer.
thread_local! { static STARTS: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) }; }
fn sys_get(i: usize) -> bool {
    match i {
        0 => reg_get(PERS, "AppsUseLightTheme") == Some(0),
        1 => reg_get(PERS, "SystemUsesLightTheme") == Some(0),
        2 => reg_get(PERS, "EnableTransparency") != Some(0),
        3 => unsafe { let mut k = std::ptr::null_mut(); let ok = RegOpenKeyExW(HKEY_CURRENT_USER, wide(&format!("{CTX}\\InprocServer32")).as_ptr(), 0, KEY_READ, &mut k) == 0; if ok { RegCloseKey(k); } ok },
        4 => reg_get(ADV, "HideFileExt") == Some(0),
        _ => { let v = STARTS.get().unwrap_or_else(crate::setup::starts); STARTS.set(Some(v)); v },
    }
}
fn sys_set(i: usize, on: bool) {
    unsafe {
        let set_str = |path: &str, name: *const u16, v: &str| { let v = wide(v); RegSetKeyValueW(HKEY_CURRENT_USER, wide(path).as_ptr(), name, REG_SZ, v.as_ptr() as _, v.len() as u32 * 2); };
        match i {
            0 => { reg_set(PERS, "AppsUseLightTheme", !on as u32); }
            1 => { reg_set(PERS, "SystemUsesLightTheme", !on as u32); }
            2 => { reg_set(PERS, "EnableTransparency", on as u32); }
            3 => if on { set_str(&format!("{CTX}\\InprocServer32"), std::ptr::null(), "") } else { RegDeleteTreeW(HKEY_CURRENT_USER, wide(CTX).as_ptr()); },
            4 => { reg_set(ADV, "HideFileExt", !on as u32); }
            _ => { crate::setup::set_start(on); STARTS.set(None) }
        }
        let mut r = 0usize;
        if i < 5 { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, wide("ImmersiveColorSet").as_ptr() as _, SMTO_ABORTIFHUNG, 200, &mut r); }
    }
}

pub fn to_hsv(c: u32) -> (f32, f32, f32) {
    let f = |s: u32| ((c >> s) & 255) as f32 / 255.;
    let (r, g, b) = (f(16), f(8), f(0));
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let d = mx - mn;
    let h = if d == 0. { 0. } else if mx == r { ((g - b) / d).rem_euclid(6.) } else if mx == g { (b - r) / d + 2. } else { (r - g) / d + 4. };
    (h / 6., if mx > 0. { d / mx } else { 0. }, mx)
}

impl Ui {
    fn hot(&self, r: R) -> bool { r.has(self.mouse.0, self.mouse.1) }
    fn scan(&mut self) {
        self.themes = std::fs::read_dir(dir().join("themes")).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "txt")).filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())).collect();
    }
    /// Saves and tells the bar. The bar owns the pins, so take those from disk first.
    fn commit(&mut self) {
        self.cfg.tie_files(false);
        let _held = hold();
        let mut disk = Cfg::load();
        if disk.stuck || self.cfg.stuck { return self.unsaved() }
        self.cfg.take_pins(&mut disk);
        // The bar also adds tray icons as it meets them.
        for t in disk.tray { if !self.cfg.tray.iter().any(|o| o.id == t.id) { self.cfg.tray.push(t) } }
        // Widgets may have been dragged since this window last looked.
        for w in &mut self.cfg.widgets { if let Some(d) = disk.widgets.iter().find(|d| d.id == w.id) { (w.x, w.y) = (d.x, d.y) } }
        if !self.cfg.save() { return self.unsaved() }
        // Widget-only changes skip the full rebuild of the bar.
        unsafe { PostMessageW(bar() as _, M_RELOAD, self.light as usize, 0); }
        crate::files::reload();
        self.light = true;
        self.pending = false;
    }
    fn unsaved(&mut self) {
        self.pending = false;
        self.note = "Not saved: Plume's settings file is in use or read-only".into();
        self.dirty = true;
    }
    fn change(&mut self, i: usize, v: i32) {
        if self.val(i) != v {
            if i >= W0 { if let Some(w) = self.widget() { w.set(i - W0, v) } } else { self.cfg.set_at(i, v); self.light = false }
            self.pending = true;
            self.undo = None;
        }
        self.dirty = true;
    }
    fn widget(&mut self) -> Option<&mut Widget> { let s = self.sel; self.cfg.widgets.iter_mut().find(|w| Some(w.id) == s) }
    fn picked(&self) -> Option<&Widget> { self.cfg.widgets.iter().find(|w| Some(w.id) == self.sel) }
    fn meta(&self, i: usize) -> Meta { if i >= W0 { self.picked().and_then(|w| w.meta(i - W0)).unwrap_or(WMETA[i - W0]) } else { META[i] } }
    fn val(&self, i: usize) -> i32 { if i >= W0 { self.picked().map_or(0, |w| w.v[i - W0]) } else { self.cfg.at(i) } }
    /// For edits that touch more than sliders and switches.
    fn commit_all(&mut self) { self.light = false; self.commit() }

    // ---- drawing ----
    fn draw(&mut self) {
        let mut cv = std::mem::replace(&mut self.cv, Canvas::new(1, 1));
        self.zones.clear();
        self.drops.clear();
        let (s, w, h) = (self.s, cv.w as f32, cv.h as f32);
        cv.clear(BG);
        cv.rrect(R::new(0., 0., 212. * s, h), 0., SIDE);
        cv.text(R::new(26. * s, 18. * s, 160. * s, 34. * s), "Plume", bold(20. * s), TX, 0, 1);
        if let Some(v) = &self.known {
            let r = R::new(96. * s, 24. * s, 104. * s, 26. * s);
            cv.rrect(r, 13. * s, if self.hot(r) { mix(AC, 0xffffffff, 0.2) } else { AC });
            cv.text(r, &format!("Get {v}"), bold(11.5 * s), 0xFF101218, 1, 1);
            self.zones.push((r, Act::Update));
        } else { cv.text(R::new(110. * s, 21. * s, 86. * s, 34. * s), concat!("Version ", env!("CARGO_PKG_VERSION")), font(11.5 * s), DIM, 2, 1) }
        for (i, (g, n)) in TABS.iter().enumerate() {
            let r = R::new(12. * s, (66. + 40. * i as f32) * s, 188. * s, 36. * s);
            if i == self.tab { cv.rrect(r, 7. * s, 0x22FFFFFF) } else if self.hot(r) { cv.rrect(r, 7. * s, 0x10FFFFFF) }
            let c = if i == self.tab { TX } else { DIM };
            cv.text(R::new(r.x + 13. * s, r.y, 20. * s, r.h), g, glyph(15. * s), if i == self.tab { AC } else { c }, 0, 1);
            cv.text(R::new(r.x + 42. * s, r.y, 140. * s, r.h), n, font(13.5 * s), c, 0, 1);
            self.zones.push((r, Act::Tab(i)));
        }
        let on = bar() != 0;
        let b = R::new(12. * s, h - 52. * s, 188. * s, 38. * s);
        cv.rrect(b, 7. * s, if self.hot(b) { 0xFF343842 } else { FIELD });
        cv.circle(b.x + 18. * s, b.y + b.h / 2., 4. * s, if on { 0xFF5CCB8B } else { 0xFF7A7D88 });
        cv.text(R::new(b.x + 34. * s, b.y, 150. * s, b.h), if on { "Running. Click to quit" } else { "Start the bar" }, font(12.5 * s), TX, 0, 1);
        self.zones.push((b, Act::Bar));

        let (x, cw) = (212. * s + 32. * s, (w - 212. * s - 64. * s).min(760. * s));
        cv.text(R::new(x, 18. * s, cw, 36. * s), if self.find.is_empty() { TABS[self.tab].1 } else { "Search" }, bold(20. * s), TX, 0, 1);
        let f = R::new(x + cw - 210. * s, 20. * s, 210. * s, 32. * s);
        cv.rrect(f, 7. * s, FIELD);
        if !self.find.is_empty() || self.hot(f) { cv.stroke(f, 7. * s, s.max(1.), if self.find.is_empty() { 0x40FFFFFF } else { AC }) }
        cv.text(R::new(f.x + 10. * s, f.y, 18. * s, f.h), "\u{E721}", glyph(12. * s), DIM, 0, 1);
        if self.find.is_empty() { cv.text(R::new(f.x + 34. * s, f.y, f.w - 40. * s, f.h), "Type to find a setting", font(12.5 * s), DIM, 0, 1) } else {
            cv.text(R::new(f.x + 34. * s, f.y, f.w - 66. * s, f.h), &format!("{}|", self.find), font(12.5 * s), TX, 0, 1);
            let c = R::new(f.x + f.w - 30. * s, f.y, 30. * s, f.h);
            cv.text(c, "\u{E711}", glyph(10. * s), if self.hot(c) { TX } else { DIM }, 1, 1);
            self.zones.push((c, Act::FindEnd));
        }
        if !self.note.is_empty() { cv.text(R::new(x + 170. * s, 18. * s, cw - 392. * s, 36. * s), &self.note, font(12.5 * s), DIM, 2, 1) }
        let top = 66. * s;
        cv.set_clip(Some(R::new(212. * s, top, w - 212. * s, h - top)));
        let start = self.zones.len();
        let mut y = top - self.scroll;
        match self.tab {
            _ if !self.find.is_empty() => self.found(&mut cv, x, cw, &mut y),
            0 => self.themes_page(&mut cv, x, cw, &mut y),
            3 => self.layout_page(&mut cv, x, cw, &mut y),
            t => {
                let p = PAGES[t].unwrap();
                if p == Page::Widgets { self.widgets_page(&mut cv, x, cw, &mut y) }
                if p == Page::Menus { self.start_card(&mut cv, x, cw, &mut y) }
                self.page(&mut cv, p, x, cw, &mut y);
                if p == Page::Behavior {
                    self.button(&mut cv, R::new(x, y - 4. * s, 190. * s, 34. * s), &self.known.as_ref().map_or("Check for updates".to_string(), |v| format!("Update to {v}")), Act::Update);
                    cv.text(R::new(x + 204. * s, y - 4. * s, cw - 204. * s, 34. * s), concat!("You have version ", env!("CARGO_PKG_VERSION")), font(12.5 * s), DIM, 0, 1);
                    y += 50. * s;
                }
                if p == Page::Windows || p == Page::Behavior { self.sys_card(&mut cv, p == Page::Behavior, x, cw, &mut y) }
                if p == Page::Files { self.para(&mut cv, "A quick file explorer with tabs. It has its own button on the bar and uses nothing until you open it. Windows File Explorer stays available as always.", x, cw, &mut y) }
                if p == Page::Windows { self.para(&mut cv, "Borders and corners apply to app windows while Plume runs, and return to normal when it quits.", x, cw, &mut y) }
            }
        }
        // Content scrolled under the header must not take clicks.
        for z in &mut self.zones[start..] { let y2 = z.0.y + z.0.h; z.0.y = z.0.y.max(top); z.0.h = y2 - z.0.y }
        self.max = (y + self.scroll + 24. * s - h).max(0.);
        if self.max > 0. { let vh = h - top; let bh = (vh * vh / (vh + self.max)).max(30. * s); cv.rrect(R::new(w - 8. * s, top + (vh - bh) * (self.scroll / self.max).min(1.), 4. * s, bh), 2. * s, 0x38FFFFFF) }
        cv.set_clip(None);
        self.popup(&mut cv, w, h);
        self.cv = cv;
        self.blit();
    }
    fn blit(&self) { unsafe { let d = GetDC(self.h as _); BitBlt(d, 0, 0, self.cv.w, self.cv.h, self.cv.dc, 0, 0, SRCCOPY); ReleaseDC(self.h as _, d); } }

    fn para(&self, cv: &mut Canvas, t: &str, x: f32, w: f32, y: &mut f32) {
        let f = font(12.5 * self.s);
        let mut line = String::new();
        for word in t.split(' ').chain(["\n"]) {
            if word == "\n" || text_w(&format!("{line} {word}"), f) > w { cv.text(R::new(x, *y, w, 20. * self.s), &line, f, DIM, 0, 1); *y += 20. * self.s; line.clear() }
            if !line.is_empty() { line.push(' ') }
            line += word;
        }
        *y += 12. * self.s;
    }
    fn button(&mut self, cv: &mut Canvas, r: R, t: &str, a: Act) {
        cv.rrect(r, 7. * self.s, if self.hot(r) { 0xFF3A3F4A } else { FIELD });
        cv.text(r, t, font(13. * self.s), TX, 1, 1);
        self.zones.push((r, a));
    }

    fn page(&mut self, cv: &mut Canvas, p: Page, x: f32, w: f32, y: &mut f32) {
        let rows: Vec<usize> = META.iter().enumerate().filter(|(_, m)| m.page == p).map(|(i, _)| i).collect();
        self.groups(cv, &rows, false, x, w, y);
    }
    /// Every option with all the typed words in its name, its place or its choices.
    fn found(&mut self, cv: &mut Canvas, x: f32, w: f32, y: &mut f32) {
        let q = self.find.to_lowercase().replace("colour", "color");
        let place = |p: Page| PAGES.iter().position(|q| *q == Some(p)).map_or("", |i| TABS[i].1);
        let rows: Vec<usize> = META.iter().enumerate().filter(|(_, m)| {
            let mut t = format!("{} {} {}", m.label, m.group, place(m.page)).to_lowercase();
            if let Kind::Choice(c) = m.kind { for n in c { t.push(' '); t += &n.to_lowercase() } }
            if m.key == "files" { t += " icon color" }
            q.split_whitespace().all(|k| t.contains(k))
        }).map(|(i, _)| i).collect();
        if rows.is_empty() { return self.para(cv, "No setting matches. Items on the bar are on the Layout page, and ready-made looks are on the Themes page.", x, w, y) }
        self.groups(cv, &rows, true, x, w, y);
    }
    fn groups(&mut self, cv: &mut Canvas, rows: &[usize], place: bool, x: f32, w: f32, y: &mut f32) {
        let s = self.s;
        let mut k = 0;
        while k < rows.len() {
            let (g, p) = (META[rows[k]].group, META[rows[k]].page);
            let n = rows[k..].iter().take_while(|i| META[**i].group == g && META[**i].page == p).count();
            let head = if place { format!("{} > {g}", PAGES.iter().position(|q| *q == Some(p)).map_or("", |i| TABS[i].1)) } else { g.to_string() };
            cv.text(R::new(x, *y, w, 24. * s), &head, bold(13. * s), DIM, 0, 1);
            *y += 30. * s;
            let paced = rows[k..k + n].iter().filter(|i| Self::paced(**i)).count();
            cv.rrect(R::new(x, *y, w, (n as f32 * 46. + paced as f32 * 40.) * s), 10. * s, CARD);
            for j in 0..n {
                let r = R::new(x, *y, w, 46. * s);
                if j > 0 { cv.rrect(R::new(x + 16. * s, *y, w - 32. * s, s.max(1.)), 0., LINE) }
                self.row(cv, rows[k + j], r);
                *y += 46. * s;
                if Self::paced(rows[k + j]) { self.paces(cv, rows[k + j], x, w, *y); *y += 40. * s }
            }
            *y += 20. * s;
            k += n;
        }
    }

    fn paced(i: usize) -> bool { i == K::MinMs as usize || i == K::OpenMs as usize }
    /// Ready-made lengths under a duration slider.
    fn paces(&mut self, cv: &mut Canvas, i: usize, x: f32, w: f32, y: f32) {
        let s = self.s;
        let cw = (w - 32. * s - 8. * s * (PACES.len() - 1) as f32) / PACES.len() as f32;
        for (k, (n, ms)) in PACES.iter().enumerate() { self.chip_button(cv, R::new(x + 16. * s + k as f32 * (cw + 8. * s), y - 4. * s, cw, 30. * s), n, self.val(i) == *ms, Act::Pace(i, *ms)) }
    }
    fn chip_button(&mut self, cv: &mut Canvas, r: R, t: &str, on: bool, a: Act) {
        cv.rrect(r, 7. * self.s, if on { AC } else if self.hot(r) { 0xFF3A3F4A } else { FIELD });
        cv.text(r, t, font(12.5 * self.s), if on { 0xFF15181F } else { TX }, 1, 1);
        self.zones.push((r, a));
    }

    fn row(&mut self, cv: &mut Canvas, i: usize, r: R) {
        let (s, m, v) = (self.s, self.meta(i), self.val(i));
        cv.text(R::new(r.x + 16. * s, r.y, r.w * 0.5, r.h), m.label, font(13.5 * s), TX, 0, 1);
        let right = r.x + r.w - 16. * s;
        match m.kind {
            Kind::Toggle => { self.switch(cv, right, r, v != 0); self.zones.push((r, Act::Toggle(i)));
                if i == K::FilesOn as usize && v != 0 { self.button(cv, R::new(right - 156. * s, r.y + 7. * s, 100. * s, 32. * s), "Icon color", Act::EditFiles) }
            }
            Kind::Slider(a, b, u) => {
                let t = R::new(right - 250. * s, r.y + r.h / 2. - 2. * s, 184. * s, 4. * s);
                let k = (v - a) as f32 / (b - a) as f32;
                cv.rrect(t, 2. * s, 0xFF3A3E48);
                cv.rrect(R::new(t.x, t.y, t.w * k, t.h), 2. * s, AC);
                let z = R::new(t.x - 10. * s, r.y, t.w + 20. * s, r.h);
                let act = self.drag == Some(Act::Slider(i)) || self.hot(z);
                cv.circle(t.x + t.w * k, t.y + 2. * s, if act { 8.5 } else { 7. } * s, 0xFFFFFFFF);
                let g = if u == "px" || u == "ms" || u == "icons" || u == "min" { " " } else { "" };
                cv.text(R::new(right - 54. * s, r.y, 54. * s, r.h), &format!("{v}{g}{u}"), font(12.5 * s), DIM, 2, 1);
                self.zones.push((z, Act::Slider(i)));
            }
            Kind::Choice(c) => {
                let b = R::new(right - 190. * s, r.y + 7. * s, 190. * s, 32. * s);
                cv.rrect(b, 7. * s, if self.hot(b) || self.pick == Some(i) { 0xFF363A45 } else { FIELD });
                cv.text(R::new(b.x + 12. * s, b.y, b.w - 40. * s, b.h), c[v as usize], in_face(c, v as usize, 13. * s), TX, 0, 1);
                cv.text(R::new(b.x + b.w - 28. * s, b.y, 16. * s, b.h), "\u{E70D}", glyph(10. * s), DIM, 1, 1);
                self.zones.push((b, Act::Pick(i)));
                if i == K::StartIcon as usize { self.button(cv, R::new(b.x - 66. * s, b.y, 58. * s, 32. * s), "Edit", Act::EditStart) }
                if m.page == Page::Anim && m.group == "Icons" && m.key != "hover_fx" || matches!(m.key, "bar_fx" | "minimize_fx") {
                    let p = R::new(b.x - 40. * s, b.y, 32. * s, 32. * s);
                    cv.rrect(p, 7. * s, if self.hot(p) { 0xFF363A45 } else { FIELD });
                    cv.text(p, "\u{E768}", glyph(12. * s), AC, 1, 1);
                    self.zones.push((p, Act::Play(i)));
                }
            }
            Kind::Color => {
                let b = R::new(right - 44. * s, r.y + 10. * s, 44. * s, 26. * s);
                checker(cv, b, s);
                cv.rrect(b, 6. * s, v as u32);
                cv.stroke(b, 6. * s, s.max(1.), if self.hot(b) || self.color == Some(i) { 0xFFFFFFFF } else { 0x50FFFFFF });
                cv.text(R::new(b.x - 110. * s, r.y, 98. * s, r.h), &format!("#{:06X}  {}%", v as u32 & 0xffffff, (v as u32 >> 24) * 100 / 255), font(12. * s), DIM, 2, 1);
                self.zones.push((b, Act::Color(i)));
            }
        }
        // Something that was changed can go back to how it came, without resetting the rest.
        if i < W0 && v != META[i].default && self.hot(r) && self.drag.is_none() && self.pick.is_none() && self.color.is_none() {
            let b = R::new(right - 300. * s, r.y + 9. * s, 28. * s, 28. * s);
            if self.hot(b) { cv.rrect(b, 7. * s, 0xFF363A45) }
            cv.text(b, "\u{E7A7}", glyph(12. * s), if self.hot(b) { TX } else { DIM }, 1, 1);
            self.zones.push((b, Act::Default(i)));
        }
    }
    fn switch(&self, cv: &mut Canvas, right: f32, r: R, on: bool) {
        let s = self.s;
        let b = R::new(right - 42. * s, r.y + r.h / 2. - 11. * s, 42. * s, 22. * s);
        cv.rrect(b, 11. * s, if on { AC } else { 0xFF3A3E48 });
        cv.circle(if on { b.x + b.w - 11. * s } else { b.x + 11. * s }, b.y + 11. * s, 7.5 * s, if on { 0xFF15181F } else { 0xFFC6C8D0 });
    }

    fn sys_card(&mut self, cv: &mut Canvas, startup: bool, x: f32, w: f32, y: &mut f32) {
        let s = self.s;
        let rows: Vec<usize> = (0..SYS.len()).filter(|i| SYS[*i].2 == startup).collect();
        cv.text(R::new(x, *y, w, 24. * s), if startup { "Startup" } else { "Windows settings" }, bold(13. * s), DIM, 0, 1);
        *y += 30. * s;
        cv.rrect(R::new(x, *y, w, rows.len() as f32 * 50. * s), 10. * s, CARD);
        for (j, i) in rows.iter().enumerate() {
            let r = R::new(x, *y, w, 50. * s);
            if j > 0 { cv.rrect(R::new(x + 16. * s, *y, w - 32. * s, s.max(1.)), 0., LINE) }
            let sub = SYS[*i].1;
            let d = if sub.is_empty() { 0. } else { 9. * s };
            cv.text(R::new(x + 16. * s, r.y - d, w * 0.7, r.h), SYS[*i].0, font(13.5 * s), TX, 0, 1);
            if d > 0. { cv.text(R::new(x + 16. * s, r.y + d, w * 0.7, r.h), sub, font(12. * s), DIM, 0, 1) }
            self.switch(cv, x + w - 16. * s, r, sys_get(*i));
            self.zones.push((r, Act::Sys(*i)));
            *y += 50. * s;
        }
        *y += 20. * s;
        if startup {
            self.button(cv, R::new(x, *y, 190. * s, 34. * s), "Reset all settings", Act::Reset);
            self.button(cv, R::new(x + 202. * s, *y, 190. * s, 34. * s), "Open Plume folder", Act::Folder);
            self.button(cv, R::new(x + 404. * s, *y, 150. * s, 34. * s), "Licenses", Act::Licenses);
            *y += 54. * s;
        }
    }

    fn themes_page(&mut self, cv: &mut Canvas, x: f32, w: f32, y: &mut f32) {
        let s = self.s;
        self.para(cv, "A look recolors the bar, menus and widgets and changes what they are made of. Size, shape and layout stay as they are.", x, w, y);
        if self.undo.is_some() { self.button(cv, R::new(x, *y, 210. * s, 34. * s), "Undo last change of look", Act::Undo); *y += 48. * s }
        cv.text(R::new(x, *y, w, 24. * s), "Your themes", bold(13. * s), DIM, 0, 1);
        *y += 30. * s;
        for t in self.themes.clone() {
            let r = R::new(x, *y, w, 42. * s);
            cv.rrect(r, 8. * s, if self.hot(r) { 0xFF292C35 } else { CARD });
            let edit = self.theme.as_ref().filter(|n| n.0 == t).map(|n| format!("{}|", n.1));
            if edit.is_some() { cv.stroke(r, 8. * s, s.max(1.), AC) }
            cv.text(R::new(r.x + 16. * s, r.y, r.w - 220. * s, r.h), edit.as_deref().unwrap_or(&t), font(13.5 * s), TX, 0, 1);
            self.zones.push((r, if edit.is_some() { Act::Block } else { Act::File(t.clone()) }));
            self.button(cv, R::new(r.x + r.w - 178. * s, r.y + 6. * s, 82. * s, 30. * s), if edit.is_some() { "Done" } else { "Rename" }, Act::ThemeName(t.clone()));
            self.button(cv, R::new(r.x + r.w - 90. * s, r.y + 6. * s, 82. * s, 30. * s), "Delete", Act::ThemeDel(t));
            *y += 48. * s;
        }
        self.button(cv, R::new(x, *y, 210. * s, 34. * s), "Save current look as a theme", Act::SaveTheme);
        *y += 48. * s;
        self.para(cv, "Themes are plain text files in Plume's themes folder. They hold only option values and never run code, so sharing them is safe.", x, w, y);
        let (n, gap) = (3, 14. * s);
        let (lw, lh) = ((w - gap * 2.) / 3., 106. * s);
        for (f, fam) in FAMILIES.iter().enumerate() {
            cv.text(R::new(x, *y, w, 24. * s), fam, bold(13. * s), DIM, 0, 1);
            *y += 30. * s;
            let of: Vec<usize> = (0..LOOKS.len()).filter(|i| LOOKS[*i].1 == f).collect();
            for (j, i) in of.iter().enumerate() {
                let r = R::new(x + (j % n) as f32 * (lw + gap), *y + (j / n) as f32 * (lh + gap), lw, lh);
                self.zones.push((r, Act::Look(*i)));
                if r.y > cv.h as f32 || r.y + r.h < 0. { continue }
                cv.rrect(r, 10. * s, if self.hot(r) { 0xFF292C35 } else { CARD });
                look_preview(cv, R::new(r.x + 8. * s, r.y + 8. * s, r.w - 16. * s, 62. * s), *i, s);
                cv.text(R::new(r.x + 14. * s, r.y + 71. * s, r.w - 28. * s, 32. * s), LOOKS[*i].0, font(13.5 * s), TX, 0, 1);
            }
            *y += of.len().div_ceil(n) as f32 * (lh + gap) + 10. * s;
        }
        self.head(cv, "Full themes", x, w, y);
        self.para(cv, "A full theme also changes shape, icon size and animations. Your apps, layout and behavior stay as they are.", x, w, y);
        let cw = (w - gap * (n - 1) as f32) / n as f32;
        let ch = 128. * s;
        for (i, (name, t)) in THEMES.iter().enumerate() {
            let r = R::new(x + (i % n) as f32 * (cw + gap), *y + (i / n) as f32 * (ch + gap), cw, ch);
            let mut c = Cfg::default();
            c.apply(t);
            cv.rrect(r, 10. * s, if self.hot(r) { 0xFF292C35 } else { CARD });
            theme_preview(cv, R::new(r.x + 8. * s, r.y + 8. * s, r.w - 16. * s, 80. * s), &c, s);
            cv.text(R::new(r.x + 14. * s, r.y + 90. * s, r.w - 28. * s, 34. * s), name, font(13.5 * s), TX, 0, 1);
            self.zones.push((r, Act::Theme(i)));
        }
        *y += ((THEMES.len() + n - 1) / n) as f32 * (ch + gap) + 10. * s;
    }

    fn head(&self, cv: &mut Canvas, t: &str, x: f32, w: f32, y: &mut f32) { cv.text(R::new(x, *y, w, 24. * self.s), t, bold(13. * self.s), DIM, 0, 1); *y += 30. * self.s }

    fn widgets_page(&mut self, cv: &mut Canvas, x: f32, w: f32, y: &mut f32) {
        let s = self.s;
        self.para(cv, "Widgets sit on your desktop. Drag one to move it (it snaps to the grid, the taskbar and other widgets; hold Shift to move freely), right-click it for quick options, and hold Ctrl while scrolling over it to resize. To put small versions on the bar, use the Layout page.", x, w, y);
        if !self.cfg.widgets.is_empty() {
            self.head(cv, "On your desktop", x, w, y);
            for q in self.cfg.widgets.clone() {
                let on = self.sel == Some(q.id);
                let r = R::new(x, *y, w, 44. * s);
                cv.rrect(r, 9. * s, if on { 0xFF2C3340 } else if self.hot(r) { 0xFF292C35 } else { CARD });
                let k = &WKINDS[q.kind];
                cv.text(R::new(r.x + 16. * s, r.y, 200. * s, r.h), k.name, font(13.5 * s), TX, 0, 1);
                cv.text(R::new(r.x + 170. * s, r.y, 200. * s, r.h), k.styles[q.style() as usize], font(13. * s), DIM, 0, 1);
                cv.text(R::new(r.x + r.w - 36. * s, r.y, 20. * s, r.h), if on { "\u{E70E}" } else { "\u{E70D}" }, glyph(11. * s), DIM, 1, 1);
                self.zones.push((r, Act::Sel(q.id)));
                let b = R::new(r.x + r.w - 118. * s, r.y + 7. * s, 74. * s, 30. * s);
                self.button(cv, b, "Remove", Act::Del(q.id));
                *y += 50. * s;
                if on {
                    if q.kind == LAUNCH { self.script_card(cv, &q, x, w, y) }
                    let rows: Vec<usize> = (0..WMETA.len()).filter(|f| q.meta(*f).is_some()).collect();
                    cv.rrect(R::new(x, *y, w, rows.len() as f32 * 46. * s), 10. * s, CARD);
                    for (j, f) in rows.iter().enumerate() {
                        if j > 0 { cv.rrect(R::new(x + 16. * s, *y, w - 32. * s, s.max(1.)), 0., LINE) }
                        self.row(cv, W0 + f, R::new(x, *y, w, 46. * s));
                        *y += 46. * s;
                    }
                    *y += 12. * s;
                    self.align_card(cv, &q, x, w, y);
                }
            }
            *y += 12. * s;
        }
        self.head(cv, "Add a widget", x, w, y);
        let (n, gap) = (3, 14. * s);
        let cw = (w - gap * (n - 1) as f32) / n as f32;
        let ch = 142. * s;
        self.demo.now = widgets::local_time();
        // The newest kind comes first, where it is seen without scrolling.
        for (at, i) in [LAUNCH].into_iter().chain((0..WKINDS.len()).filter(|i| *i != LAUNCH)).enumerate() {
            let kind = &WKINDS[i];
            let r = R::new(x + (at % n) as f32 * (cw + gap), *y + (at / n) as f32 * (ch + gap), cw, ch);
            cv.rrect(r, 10. * s, if self.hot(r) { 0xFF292C35 } else { CARD });
            let stage = R::new(r.x + 8. * s, r.y + 8. * s, r.w - 16. * s, 96. * s);
            cv.grad(stage, 7. * s, 0xFF4B6A8F, 0xFF8A6E8E, false);
            let q = widgets::sample_of(i);
            let b = widgets::base(&q);
            let k = ((stage.w - 16. * s) / b.0).min((stage.h - 12. * s) / b.1);
            let at = R::new(stage.x + (stage.w - b.0 * k) / 2., stage.y + (stage.h - b.1 * k) / 2., b.0 * k, b.1 * k);
            widgets::draw(cv, at, &q, &self.demo, &Timer::default(), 0, None, k, &Skin::of(&self.cfg, k));
            cv.text(R::new(r.x + 14. * s, r.y + 106. * s, r.w - 28. * s, 34. * s), kind.name, font(13.5 * s), TX, 0, 1);
            cv.text(R::new(r.x + r.w - 40. * s, r.y + 106. * s, 24. * s, 34. * s), "\u{E710}", glyph(12. * s), AC, 1, 1);
            self.zones.push((r, Act::Add(i)));
        }
        *y += ((WKINDS.len() + n - 1) / n) as f32 * (ch + gap) + 10. * s;

        self.head(cv, "Weather location", x, w, y);
        let r = R::new(x, *y, w, 58. * s);
        cv.rrect(r, 10. * s, CARD);
        let f = R::new(x + 14. * s, *y + 12. * s, w - 132. * s, 34. * s);
        cv.rrect(f, 7. * s, FIELD);
        let edit = self.city.is_some();
        if edit || self.hot(f) { cv.stroke(f, 7. * s, s.max(1.), if edit { AC } else { 0x40FFFFFF }) }
        let shown = match &self.city { Some(c) => format!("{c}|"), None if self.cfg.city.is_empty() => "Type your city".into(), None => self.cfg.city.clone() };
        cv.text(R::new(f.x + 12. * s, f.y, f.w - 24. * s, f.h), &shown, font(13.5 * s), if edit || !self.cfg.city.is_empty() { TX } else { DIM }, 0, 1);
        self.zones.push((f, Act::City));
        self.button(cv, R::new(x + w - 106. * s, f.y, 92. * s, f.h), if self.searching { "Searching" } else { "Search" }, Act::Search);
        *y += 64. * s;
        for (i, p) in self.places.clone().iter().enumerate() {
            let r = R::new(x, *y, w, 38. * s);
            let ok = !p.name.is_empty();
            cv.rrect(r, 8. * s, if ok && self.hot(r) { 0xFF2C3340 } else { CARD });
            let nw = if ok { text_w(&p.name, font(13.5 * s)).min(w * 0.5) + 14. * s } else { 0. };
            cv.text(R::new(r.x + 16. * s, r.y, w * 0.5, r.h), &p.name, font(13.5 * s), TX, 0, 1);
            cv.text(R::new(r.x + 16. * s + nw, r.y, w - nw - 32. * s, r.h), &p.region, font(12.5 * s), DIM, 0, 1);
            if ok { self.zones.push((r, Act::Place(i))) }
            *y += 42. * s;
        }
        *y += 4. * s;
        self.para(cv, "Weather data by Open-Meteo.com. Plume contacts it only when you search here, or while a weather widget is in use. It sends the city you typed or its approximate position, and nothing else about you.", x, w, y);
    }

    /// The scripts of a launcher: names to type in, and buttons to add and remove.
    fn script_card(&mut self, cv: &mut Canvas, q: &Widget, x: f32, w: f32, y: &mut f32) {
        let s = self.s;
        let (title, names) = q.labels();
        self.head(cv, "Scripts", x, w, y);
        cv.rrect(R::new(x, *y, w, (q.runs.len() as f32 + 2.) * 46. * s), 10. * s, CARD);
        for i in 0..=q.runs.len() {
            if i > 0 { cv.rrect(R::new(x + 16. * s, *y, w - 32. * s, s.max(1.)), 0., LINE) }
            let f = R::new(x + 14. * s, *y + 7. * s, 170. * s, 32. * s);
            let edit = self.naming.as_ref().filter(|n| n.0 == i).map(|n| format!("{}|", n.1));
            cv.rrect(f, 7. * s, FIELD);
            if edit.is_some() || self.hot(f) { cv.stroke(f, 7. * s, s.max(1.), if edit.is_some() { AC } else { 0x40FFFFFF }) }
            cv.text(R::new(f.x + 10. * s, f.y, f.w - 20. * s, f.h), edit.as_deref().unwrap_or(if i == 0 { &title } else { &names[i - 1] }), font(13.5 * s), TX, 0, 1);
            self.zones.push((f, Act::Name(i)));
            let side = R::new(x + 198. * s, *y, w - 198. * s - 104. * s, 46. * s);
            if i == 0 { cv.text(side, "Title. Click a name to change it.", font(12.5 * s), DIM, 0, 1) } else {
                let p = &q.runs[i - 1].path;
                let there = std::path::Path::new(p).exists();
                cv.text(side, &if there { p.rsplit('\\').next().unwrap_or(p).to_string() } else { "This file is no longer there".into() }, font(12.5 * s), if there { DIM } else { 0xFFFF8A8A }, 0, 1);
                self.button(cv, R::new(x + w - 88. * s, *y + 8. * s, 74. * s, 30. * s), "Remove", Act::RunDel(i - 1));
            }
            *y += 46. * s;
        }
        cv.rrect(R::new(x + 16. * s, *y, w - 32. * s, s.max(1.)), 0., LINE);
        if q.runs.len() < MAX_RUNS { self.button(cv, R::new(x + 14. * s, *y + 8. * s, 130. * s, 30. * s), "Add scripts...", Act::RunAdd) }
        *y += 54. * s;
        self.para(cv, "Each script gets a button that starts and stops it. Only one runs at a time: starting one stops the others in this widget. If one stops while starting, turn on \"Show the script's own window\" to read why.", x, w, y);
    }
    /// Keeps the name being typed. An empty one goes back to the automatic name.
    fn end_name(&mut self) {
        if let Some((old, t)) = self.theme.take() {
            let t = t.trim().trim_end_matches('.').to_string();
            let at = |n: &str| dir().join("themes").join(format!("{n}.txt"));
            if t.is_empty() || t == old { return }
            // Only the case changed: that is the same file, not one in the way.
            self.note = if t.to_lowercase() != old.to_lowercase() && at(&t).exists() { "There is already a theme with that name".into() }
                else if std::fs::rename(at(&old), at(&t)).is_ok() { format!("Renamed to {t}") } else { "That name cannot be used".into() };
            return self.scan();
        }
        let Some((i, t)) = self.naming.take() else { return };
        let t = t.trim().to_string();
        let Some(w) = self.widget() else { return };
        if i == 0 { w.title = t } else if let Some(r) = w.runs.get_mut(i - 1) { r.name = t }
        self.commit();
    }

    /// Buttons that line the open widget up with the screen, the bar or another widget.
    fn align_card(&mut self, cv: &mut Canvas, q: &Widget, x: f32, w: f32, y: &mut f32) {
        let s = self.s;
        let mut to: Vec<(u32, String)> = vec![(1, "Taskbar".into()), (0, "Screen".into())];
        for o in self.cfg.widgets.iter().filter(|o| o.id != q.id) {
            let (name, same) = (WKINDS[o.kind].name, self.cfg.widgets.iter().filter(|p| p.kind == o.kind && p.id <= o.id).count());
            to.push((o.id + 2, if self.cfg.widgets.iter().filter(|p| p.kind == o.kind).count() > 1 { format!("{name} {same}") } else { name.into() }));
        }
        if !to.iter().any(|t| t.0 == self.align_to) { self.align_to = 1 }
        // Place the names in rows first, so the card can be drawn behind them.
        let (left, f) = (x + 16. * s, font(12.5 * s));
        let (mut cx, mut row, mut spots) = (left + 92. * s, 0, vec![]);
        for (id, n) in &to {
            let bw = text_w(n, f) + 24. * s;
            if cx + bw > x + w - 16. * s { cx = left + 92. * s; row += 1 }
            spots.push((R::new(cx, *y + (12. + 36. * row as f32) * s, bw, 30. * s), *id));
            cx += bw + 8. * s;
        }
        let h = (12. + 36. * (row + 1) as f32 + 6. + 34. + 12.) * s;
        cv.rrect(R::new(x, *y, w, h), 10. * s, CARD);
        cv.text(R::new(left, *y + 12. * s, 90. * s, 30. * s), "Line up with", font(13. * s), DIM, 0, 1);
        for ((r, id), (_, n)) in spots.into_iter().zip(&to) { self.chip_button(cv, r, n, self.align_to == id, Act::AlignTo(id)) }
        let mut ops = vec![(0, "Left"), (1, "Center"), (2, "Right"), (3, "Top"), (4, "Middle"), (5, "Bottom")];
        if self.align_to != 0 { ops.push((6, "Rest against")) }
        let last = if self.align_to != 0 { 112. * s } else { 0. };
        let bw = (w - 32. * s - 8. * s * (ops.len() - 1) as f32 - last) / 6.;
        let mut bx = left;
        for (op, n) in ops {
            let r = R::new(bx, *y + h - 46. * s, if op == 6 { last } else { bw }, 34. * s);
            self.button(cv, r, n, Act::Align(op));
            bx += r.w + 8. * s;
        }
        *y += h + 14. * s;
    }

    /// Ready-made Start menus and the widgets inside it.
    fn start_card(&mut self, cv: &mut Canvas, x: f32, w: f32, y: &mut f32) {
        let s = self.s;
        self.head(cv, "Start menu layouts", x, w, y);
        let (n, gap) = (START_LOOKS.len(), 12. * s);
        let (lw, lh) = ((w - gap * (n - 1) as f32) / n as f32, 146. * s);
        for (i, (name, about, set)) in START_LOOKS.iter().enumerate() {
            let r = R::new(x + i as f32 * (lw + gap), *y, lw, lh);
            let on = self.cfg.get(K::StartMenu) == 0 && set.iter().all(|(k, v)| self.cfg.get(*k) == *v);
            cv.rrect(r, 10. * s, if self.hot(r) { 0xFF292C35 } else { CARD });
            if on { cv.stroke(r, 10. * s, 2. * s, AC) }
            start_preview(cv, R::new(r.x + 10. * s, r.y + 10. * s, r.w - 20. * s, 72. * s), i, s);
            cv.text(R::new(r.x + 12. * s, r.y + 86. * s, r.w - 24. * s, 24. * s), name, bold(13. * s), TX, 0, 1);
            let (a, b) = about.split_at(about.find(", ").map_or(about.len(), |c| c + 1));
            for (k, t) in [a, b.trim()].iter().enumerate() { cv.text(R::new(r.x + 12. * s, r.y + (107. + 16. * k as f32) * s, r.w - 18. * s, 18. * s), t, font(11. * s), DIM, 0, 1) }
            self.zones.push((r, Act::StartLook(i)));
        }
        *y += lh + 14. * s;
        self.button(cv, R::new(x, *y, 190. * s, 34. * s), "Open the Start menu", Act::StartOpen);
        cv.text(R::new(x + 204. * s, *y, w - 204. * s, 34. * s), "Right-click in it to pin apps and add widgets. Drag pins to reorder.", font(12.5 * s), DIM, 0, 1);
        *y += 54. * s;

        self.head(cv, "Start menu widgets", x, w, y);
        let all = self.cfg.start_widgets.clone();
        if !all.is_empty() { cv.rrect(R::new(x, *y, w, all.len() as f32 * 46. * s), 10. * s, CARD) }
        for (i, (kind, style)) in all.iter().enumerate() {
            let r = R::new(x, *y, w, 46. * s);
            if i > 0 { cv.rrect(R::new(x + 16. * s, *y, w - 32. * s, s.max(1.)), 0., LINE) }
            cv.text(R::new(r.x + 16. * s, r.y, 140. * s, r.h), WKINDS[*kind].name, font(13.5 * s), TX, 0, 1);
            let mut bx = r.x + 160. * s;
            for (k, t) in WKINDS[*kind].styles.iter().enumerate() {
                self.chip_button(cv, R::new(bx, r.y + 8. * s, 84. * s, 30. * s), t, *style == k as i32, Act::StartWid(StartOp::Style(k as i32), i));
                bx += 90. * s;
            }
            for (k, (g, op)) in [("\u{E70E}", StartOp::Move(-1)), ("\u{E70D}", StartOp::Move(1)), ("\u{E74D}", StartOp::Remove)].iter().enumerate() {
                let live = match op { StartOp::Move(d) => (0..all.len() as i32).contains(&(i as i32 + d)), _ => true };
                let b = R::new(r.x + r.w - (106. - 32. * k as f32) * s, r.y + 8. * s, 30. * s, 30. * s);
                if live && self.hot(b) { cv.rrect(b, 6. * s, FIELD) }
                cv.text(b, g, glyph(11. * s), if live { TX } else { with_alpha(DIM, 0.4) }, 1, 1);
                if live { self.zones.push((b, Act::StartWid(*op, i))) }
            }
            *y += 46. * s;
        }
        if !all.is_empty() { *y += 10. * s }
        let mut bx = x;
        for k in START_KINDS {
            if all.iter().any(|w| w.0 == k) { continue }
            let t = format!("+ {}", WKINDS[k].name);
            let bw = text_w(&t, font(12.5 * s)) + 26. * s;
            self.chip_button(cv, R::new(bx, *y, bw, 32. * s), &t, false, Act::StartWid(StartOp::Add, k));
            bx += bw + 8. * s;
        }
        if bx > x { *y += 42. * s }
        if self.cfg.city.is_empty() && all.iter().any(|w| w.0 == WEATHER) { self.para(cv, "The weather widget needs a city. Set it on the Widgets page.", x, w, y) }
        *y += 10. * s;
    }

    /// Every tray icon the bar has met, with its place.
    fn tray_card(&mut self, cv: &mut Canvas, x: f32, w: f32, y: &mut f32) {
        let s = self.s;
        self.head(cv, "Tray icons", x, w, y);
        self.para(cv, "Choose where each icon goes: on the bar, in the pop-up behind the arrow, or nowhere. You can also drag icons between the bar and the pop-up.", x, w, y);
        let list = self.cfg.tray.clone();
        if list.is_empty() { return self.para(cv, "Icons appear here once the bar has seen them.", x, w, y) }
        cv.rrect(R::new(x, *y, w, list.len() as f32 * 44. * s), 10. * s, CARD);
        for (i, t) in list.iter().enumerate() {
            let r = R::new(x, *y, w, 44. * s);
            if i > 0 { cv.rrect(R::new(x + 16. * s, *y, w - 32. * s, s.max(1.)), 0., LINE) }
            let z = (20. * s).round();
            let face = self.faces.entry(t.exe.clone()).or_insert_with(|| if t.exe.is_empty() { None } else { com::icon(&t.exe, z as i32) });
            let a = if t.at == T_OFF { 0.4 } else { 1. };
            if let Some(im) = face { let mut b = Blit::at((r.x + 16. * s).round() + z / 2., (r.y + 12. * s).round() + z / 2., z, z); b.alpha = a; cv.image(im, b) }
            let name = if t.label.is_empty() { &t.id } else { &t.label };
            let right = r.x + r.w - 16. * s;
            cv.text(R::new(r.x + 48. * s, r.y, w - 370. * s, r.h), name, font(13.5 * s), with_alpha(TX, a), 0, 1);
            for (k, (g, up)) in [("\u{E70E}", true), ("\u{E70D}", false)].iter().enumerate() {
                let b = R::new(right - 296. * s + k as f32 * 30. * s, r.y + 8. * s, 28. * s, 28. * s);
                if self.hot(b) { cv.rrect(b, 6. * s, FIELD) }
                cv.text(b, g, glyph(10. * s), DIM, 1, 1);
                self.zones.push((b, Act::TrayUp(i, *up)));
            }
            for (k, (n, at)) in [("Bar", T_BAR), ("Pop-up", T_MENU), ("Off", T_OFF)].iter().enumerate() {
                self.chip_button(cv, R::new(right - (76. * (3 - k) as f32 - 4.) * s, r.y + 7. * s, 72. * s, 30. * s), n, t.at == *at, Act::TrayAt(i, *at));
            }
            *y += 44. * s;
        }
        *y += 20. * s;
    }

    fn add_widget(&mut self, kind: usize) {
        if self.cfg.widgets.len() >= 40 { self.note = "That is the limit of 40 widgets".into(); return }
        let (_, a, s) = work_area(0);
        let id = self.cfg.next_id();
        let mut w = Widget::new(id, kind, 0, 0);
        // Start in the colors the menus already use.
        for (f, k) in [(wf::ACCENT, K::MenuAccent), (wf::TEXT, K::MenuText)] { w.v[f] = self.cfg.get(k) }
        if kind != VISUAL { w.v[wf::BG] = ((self.cfg.color(K::MenuBg) & 0xffffff) | 0xD0000000) as i32 }
        let b = widgets::base(&w);
        let step = (self.cfg.widgets.len() % 8) as i32 * (34. * s) as i32;
        w.x = a.left + (40. * s) as i32 + step;
        w.y = (a.top + (40. * s) as i32 + step).min(a.bottom - (b.1 * s) as i32);
        self.cfg.widgets.push(w);
        self.sel = Some(id);
        self.target = 0.;
        self.note = format!("{} added at the top left", WKINDS[kind].name);
        self.pending = true;
        self.commit();
    }
    fn find_city(&mut self) {
        let Some(q) = self.city.clone().filter(|c| c.trim().len() > 1 && !self.searching) else { return };
        self.searching = true;
        self.places.clear();
        online::search(q, self.h);
    }

    fn layout_page(&mut self, cv: &mut Canvas, x: f32, w: f32, y: &mut f32) {
        let s = self.s;
        self.para(cv, "Drag items between the sections, or add more from the list below. The same item can be used more than once. You can also drag them directly on the bar. App icons reorder there too, and dragging a pinned app off the bar unpins it.", x, w, y);
        let gap = 12. * s;
        let cw = (w - gap * 2.) / 3.;
        let box_h = (52. + 42. * self.cfg.zones.iter().map(|z| z.len()).max().unwrap_or(0).max(6) as f32) * s;
        let vertical = self.cfg.get(K::Position) >= 2;
        for z in 0..3 {
            let r = R::new(x + z as f32 * (cw + gap), *y, cw, box_h);
            cv.rrect(r, 10. * s, if self.chip.is_some() && self.hot(r) { 0xFF262A33 } else { CARD });
            cv.text(R::new(r.x + 14. * s, r.y + 6. * s, cw, 28. * s), [["Left", "Center", "Right"], ["Top", "Middle", "Bottom"]][vertical as usize][z], bold(13. * s), DIM, 0, 1);
            self.drops.push((r, z as i32, self.cfg.zones[z].len()));
            for (i, id) in self.cfg.zones[z].clone().iter().enumerate() {
                let c = R::new(r.x + 10. * s, r.y + (40. + 42. * i as f32) * s, cw - 20. * s, 36. * s);
                self.drops.push((R::new(c.x, c.y - 3. * s, c.w, 42. * s), z as i32, i));
                self.chip_at(cv, id, c, Some((z, i)));
                let b = R::new(c.x + c.w - 30. * s, c.y + 5. * s, 26. * s, 26. * s);
                let on = self.hot(b) && self.chip.is_none();
                if on { cv.rrect(b, 6. * s, 0x24FFFFFF) }
                cv.text(b, "\u{E711}", glyph(9.5 * s), if on { TX } else { DIM }, 1, 1);
                self.zones.push((b, Act::Unchip(z, i)));
            }
        }
        *y += box_h + 20. * s;
        cv.text(R::new(x, *y, w, 24. * s), if self.chip.as_ref().is_some_and(|c| c.0.is_some()) { "Drop here to remove" } else { "Add an item: drag it to a section, or click to put it at the end" }, bold(13. * s), DIM, 0, 1);
        *y += 30. * s;
        let free: Vec<&str> = WIDGETS.iter().map(|w| w.0).collect();
        let r = R::new(x, *y, w, (18. + 42. * ((free.len() + 2) / 3).max(1) as f32) * s);
        cv.rrect(r, 10. * s, if self.chip.is_some() && self.hot(r) { 0xFF262A33 } else { CARD });
        self.drops.push((r, -1, 0));
        for (i, id) in free.iter().enumerate() { self.chip_at(cv, id, R::new(x + 10. * s + (i % 3) as f32 * (w - 20. * s) / 3., *y + (11. + 42. * (i / 3) as f32) * s, (w - 20. * s) / 3. - 8. * s, 36. * s), None) }
        *y += r.h + 20. * s;
        self.tray_card(cv, x, w, y);
        if let Some((_, c)) = self.chip.clone().filter(|_| self.moved()) {
            if let Some((z, d)) = self.drop_at() { if z >= 0 { let b = R::new(x + z as f32 * (cw + gap) + 10. * s, 0., cw - 20. * s, 0.); let ty = r.y - 50. * s - box_h + (38. + 42. * d as f32) * s; cv.rrect(R::new(b.x, ty - s, b.w, 3. * s), 1.5 * s, AC) } }
            let r = R::new(self.mouse.0 - 80. * s, self.mouse.1 - 18. * s, 170. * s, 36. * s);
            cv.shadow(r, 8. * s, 12. * s, 0x80000000);
            self.chip_draw(cv, &c, r, 0xFF3D4350);
        }
    }
    fn chip_draw(&self, cv: &mut Canvas, id: &str, r: R, bg: u32) {
        let s = self.s;
        cv.rrect(r, 7. * s, bg);
        cv.text(R::new(r.x + 10. * s, r.y, 16. * s, r.h), "\u{E76F}", glyph(12. * s), DIM, 0, 1);
        cv.text(R::new(r.x + 34. * s, r.y, r.w - 40. * s, r.h), WIDGETS.iter().find(|w| w.0 == id).map_or(id, |w| w.1), font(13. * s), TX, 0, 1);
    }
    /// Has the pointer left the spot where it picked something up?
    fn moved(&self) -> bool { (self.mouse.0 - self.grab.0).hypot(self.mouse.1 - self.grab.1) > 6. * self.s }
    fn chip_at(&mut self, cv: &mut Canvas, id: &str, r: R, from: Option<(usize, usize)>) {
        let held = from.is_some() && self.chip.as_ref().is_some_and(|c| c.0 == from);
        self.chip_draw(cv, id, r, if held { 0xFF22252C } else if self.hot(r) { 0xFF363A45 } else { FIELD });
        self.zones.push((r, Act::Chip(from, id.into())));
    }
    fn drop_at(&self) -> Option<(i32, usize)> { self.drops.iter().rev().find(|d| self.hot(d.0)).map(|d| (d.1, d.2 + (self.mouse.1 > d.0.y + d.0.h / 2. && d.0.h < 60. * self.s) as usize)) }

    /// Dropdown list or color picker, drawn over the page.
    fn popup(&mut self, cv: &mut Canvas, w: f32, h: f32) {
        let s = self.s;
        let all = R::new(0., 0., w, h);
        if let Some(i) = self.pick {
            let Kind::Choice(c) = self.meta(i).kind else { return };
            let Some(a) = self.zones.iter().find(|z| z.1 == Act::Pick(i)).map(|z| z.0) else { return };
            // A long list shows a part at a time, and the wheel or its scroll bar moves through it.
            let rows = c.len().min(12).min(((h - 24. * s) / (32. * s)) as usize).max(1);
            self.pick_top = self.pick_top.min(c.len() - rows);
            let (top, long) = (self.pick_top, rows < c.len());
            let ph = rows as f32 * 32. * s + 10. * s;
            let y = if a.y + a.h + 4. * s + ph <= h - 4. * s { a.y + a.h + 4. * s } else if a.y - ph - 4. * s >= 4. * s { a.y - ph - 4. * s } else { h - ph - 6. * s };
            let r = R::new(a.x, y, a.w, ph);
            self.zones.push((all, Act::Block));
            cv.shadow(r, 9. * s, 16. * s, 0x90000000);
            cv.rrect(r, 9. * s, 0xFF2B2E37);
            cv.stroke(r, 9. * s, s.max(1.), 0x28FFFFFF);
            if long {
                let t = R::new(r.x + r.w - 14. * s, r.y + 6. * s, 14. * s, r.h - 12. * s);
                let bh = (t.h * rows as f32 / c.len() as f32).max(26. * s);
                cv.rrect(R::new(t.x + 5. * s, t.y + (t.h - bh) * top as f32 / (c.len() - rows) as f32, 4. * s, bh), 2. * s, if self.hot(t) || self.drag == Some(Act::PickBar) { 0x90FFFFFF } else { 0x50FFFFFF });
                self.zones.push((r, Act::Block));
                self.zones.push((t, Act::PickBar));
            }
            for (k, t) in c.iter().enumerate().skip(top).take(rows) {
                let q = R::new(r.x + 5. * s, r.y + (5. + 32. * (k - top) as f32) * s, r.w - if long { 20. } else { 10. } * s, 32. * s);
                if self.hot(q) { cv.rrect(q, 6. * s, 0x1CFFFFFF) }
                let mut left = 10. * s;
                if i == K::StartIcon as usize {
                    // Each symbol beside its name.
                    let (at, z, col) = ((q.x + 18. * s, q.y + q.h / 2.), 18. * s, TX);
                    if k < 6 { crate::looks::classic(cv, k as i32, at, z * 0.78, z * 0.78, 0., s * 0.6, col) }
                    else if let Some(im) = crate::looks::symbol(t, z.round() as i32) { cv.image(&im, Blit { ink: col, ..Blit::at(at.0.round(), at.1.round(), im.w as f32, im.h as f32) }) }
                    else { cv.text(R::new(at.0 - z, q.y, z * 2., q.h), "\u{E70F}", glyph(13. * s), col, 1, 1) }
                    left = 36. * s;
                }
                cv.text(R::new(q.x + left, q.y, q.w - left - 24. * s, q.h), t, in_face(c, k, 13. * s), if self.val(i) == k as i32 { AC } else { TX }, 0, 1);
                if self.val(i) == k as i32 { cv.text(R::new(q.x + q.w - 24. * s, q.y, 16. * s, q.h), "\u{E73E}", glyph(12. * s), AC, 1, 1) }
                self.zones.push((q, Act::Option(i, k as i32)));
            }
        }
        if let Some(i) = self.color {
            let Some(a) = self.zones.iter().find(|z| z.1 == Act::Color(i)).map(|z| z.0) else { return };
            let (pw, ph) = (256. * s, 262. * s);
            let r = R::new((a.x + a.w - pw).max(8.), (a.y + a.h + 6. * s).min(h - ph - 8. * s).max(8.), pw, ph);
            self.zones.push((all, Act::Block));
            self.zones.push((r, Act::Block));
            cv.shadow(r, 11. * s, 18. * s, 0x90000000);
            cv.rrect(r, 11. * s, 0xFF2B2E37);
            cv.stroke(r, 11. * s, s.max(1.), 0x28FFFFFF);
            let (hh, sat, val) = self.hsv;
            let sv = self.sv_rect(r);
            let n = 48;
            for k in 0..n { let q = k as f32 / (n - 1) as f32; let bw = sv.w / n as f32; cv.grad(R::new((sv.x + k as f32 * bw).floor(), sv.y, bw.ceil() + 1., sv.h), 0., wins::hsv(hh, q, 1.), 0xFF000000, false) }
            let p = (sv.x + sat * sv.w, sv.y + (1. - val) * sv.h);
            cv.circle(p.0, p.1, 7. * s, 0xFFFFFFFF);
            cv.circle(p.0, p.1, 5. * s, wins::hsv(hh, sat, val));
            self.zones.push((sv, Act::Sv));
            let hu = R::new(sv.x, sv.y + sv.h + 12. * s, sv.w, 14. * s);
            for k in 0..n { let bw = hu.w / n as f32; cv.rrect(R::new((hu.x + k as f32 * bw).floor(), hu.y, bw.ceil(), hu.h), 0., wins::hsv(k as f32 / n as f32, 1., 1.)) }
            cv.circle(hu.x + hh * hu.w, hu.y + hu.h / 2., 8. * s, 0xFFFFFFFF);
            cv.circle(hu.x + hh * hu.w, hu.y + hu.h / 2., 6. * s, wins::hsv(hh, 1., 1.));
            self.zones.push((hu, Act::Hue));
            let al = R::new(sv.x, hu.y + 24. * s, sv.w, 14. * s);
            let c = self.val(i) as u32;
            checker(cv, al, s);
            cv.grad(al, 0., c & 0xffffff, c | 0xff000000, true);
            let k = (c >> 24) as f32 / 255.;
            cv.circle(al.x + k * al.w, al.y + al.h / 2., 8. * s, 0xFFFFFFFF);
            self.zones.push((al, Act::Alpha));
            for (k, c) in [0xFFFFFFu32, 0x8AB4FF, 0x5CCB8B, 0xF7D46B, 0xF2A65A, 0xFF5D5D, 0xFF3FA4, 0xB18CFF, 0x1A1B22, 0x000000].iter().enumerate() {
                let q = (sv.x + (11. + 23.6 * k as f32) * s, al.y + 34. * s);
                cv.circle(q.0, q.1, 9. * s, 0x60FFFFFF);
                cv.circle(q.0, q.1, 8. * s, c | 0xff000000);
                self.zones.push((R::new(q.0 - 11. * s, q.1 - 11. * s, 22. * s, 22. * s), Act::Swatch(*c)));
            }
        }
    }
    fn sv_rect(&self, r: R) -> R { let s = self.s; R::new(r.x + 12. * s, r.y + 12. * s, r.w - 24. * s, 146. * s) }

    // ---- input ----
    fn drag_to(&mut self) {
        let Some(a) = self.drag.clone() else { return };
        let (mx, my) = self.mouse;
        let s = self.s;
        let zone = |z: &[(R, Act)]| z.iter().rev().find(|z| z.1 == a).map(|z| z.0);
        let Some(r) = zone(&self.zones) else { return };
        let k = ((mx - r.x) / r.w).clamp(0., 1.);
        match a {
            Act::Slider(i) => if let Kind::Slider(lo, hi, _) = self.meta(i).kind { let k = ((mx - r.x - 10. * s) / (r.w - 20. * s)).clamp(0., 1.); self.change(i, lo + (k * (hi - lo) as f32).round() as i32) },
            Act::PickBar => if let Some(Kind::Choice(c)) = self.pick.map(|i| self.meta(i).kind) { self.pick_top = (((my - r.y) / r.h).clamp(0., 1.) * c.len() as f32 - 6.).max(0.) as usize },
            Act::Sv => { self.hsv.1 = k; self.hsv.2 = 1. - ((my - r.y) / r.h).clamp(0., 1.); self.apply_hsv() }
            Act::Hue => { self.hsv.0 = k.min(0.999); self.apply_hsv() }
            Act::Alpha => if let Some(i) = self.color { let c = self.val(i) as u32; self.change(i, ((c & 0xffffff) | ((k * 255.) as u32) << 24) as i32) },
            _ => {}
        }
    }
    fn apply_hsv(&mut self) { if let Some(i) = self.color { let a = self.val(i) as u32 & 0xff000000; let (h, s, v) = self.hsv; self.change(i, ((wins::hsv(h, s, v) & 0xffffff) | a) as i32) } }

    fn down(&mut self) {
        let Some(a) = self.zones.iter().rev().find(|z| self.hot(z.0)).map(|z| z.1.clone()) else { self.pick = None; self.color = None; self.end_name(); self.dirty = true; return };
        self.dirty = true;
        self.note.clear();
        let renamed = matches!(&a, Act::ThemeName(n) if self.theme.as_ref().is_some_and(|t| t.0 == *n));
        if matches!(&a, Act::ThemeDel(_)) { self.theme = None }
        self.end_name();
        if !matches!(a, Act::City | Act::Search) { self.city = None }
        match a {
            Act::StartLook(i) => {
                for (k, v) in START_LOOKS[i].2 { self.cfg.set(k, v) }
                self.cfg.set(K::StartMenu, 0);
                self.note = format!("{} layout applied", START_LOOKS[i].0);
                self.commit();
            }
            Act::StartWid(op, i) => {
                crate::start::edit(&mut self.cfg, match op { StartOp::Add => SCmd::Add(i), StartOp::Style(v) => SCmd::Style(i, v), StartOp::Move(d) => SCmd::Move(i, d), StartOp::Remove => SCmd::Remove(i) });
                self.commit();
            }
            Act::StartOpen => {
                let b = bar();
                if b == 0 { self.note = "Start the bar first".into() }
                // This window has the keyboard, so it has to say who may take it next.
                unsafe { AllowSetForegroundWindow(wins::pid(b)); PostMessageW(b as _, M_START, 0, 0); }
            }
            Act::Block => { let inside = self.zones.iter().filter(|z| z.1 == Act::Block).skip(1).any(|z| self.hot(z.0)); if !inside { self.pick = None; self.color = None } }
            Act::Add(k) => self.add_widget(k),
            Act::Sel(id) => self.sel = if self.sel == Some(id) { None } else { Some(id) },
            Act::Del(id) => { self.cfg.widgets.retain(|w| w.id != id); self.commit() }
            Act::Name(i) => {
                let now = self.picked().map(|w| if i == 0 { w.title.clone() } else { w.runs.get(i - 1).map(|r| r.name.clone()).unwrap_or_default() });
                self.naming = now.map(|n| (i, n));
            }
            Act::RunDel(i) => { if let Some(w) = self.widget() { if i < w.runs.len() { w.runs.remove(i); } } self.commit() }
            Act::RunAdd => {
                let f = crate::run::pick(self.h);
                if let Some(w) = self.widget() { for p in f { w.add_script("", &p) } }
                self.commit();
            }
            Act::City => { if self.city.is_none() { self.city = Some(String::new()) } return }
            Act::Search => { self.find_city(); return }
            Act::Place(i) => {
                let p = self.places[i].clone();
                self.cfg.city = p.name.clone();
                self.cfg.loc = Some((p.lat, p.lon));
                self.places.clear();
                self.note = format!("Weather set to {}", p.name);
                self.commit();
            }
            Act::Pace(i, v) => { self.change(i, v); if self.pending { self.commit() } self.play(i) }
            Act::TrayAt(i, at) => { self.cfg.tray[i].at = at; self.commit_all() }
            Act::TrayUp(i, up) => { let j = if up { i.wrapping_sub(1) } else { i + 1 }; if j < self.cfg.tray.len() { self.cfg.tray.swap(i, j); self.commit_all() } }
            Act::AlignTo(t) => self.align_to = t,
            Act::Align(op) => if let Some(id) = self.sel { unsafe { PostMessageW(bar() as _, M_ALIGN, id as usize, (self.align_to << 8 | op) as isize); } },
            Act::FindEnd => { self.find.clear(); self.scroll = 0.; self.target = 0. }
            Act::Default(i) => { self.change(i, META[i].default); self.commit() }
            Act::Tab(i) => { self.find.clear(); self.tab = i; self.scroll = 0.; self.target = 0.; self.known = crate::update::known(); self.scan() }
            Act::Slider(_) | Act::Sv | Act::Hue | Act::Alpha | Act::PickBar => { self.drag = Some(a); unsafe { SetCapture(self.h as _); } self.drag_to() }
            Act::Toggle(i) => { self.change(i, 1 - self.val(i)); self.commit() }
            Act::Pick(i) => { self.pick = Some(i); self.pick_top = (self.val(i).max(0) as usize).saturating_sub(5) }
            Act::EditStart => crate::iconed::open("start"),
            Act::EditFiles => crate::iconed::open("files"),
            // The editor picks "Custom" itself once there is a picture.
            Act::Option(i, v) if i == K::StartIcon as usize && matches!(META[i].kind, Kind::Choice(c) if c[v as usize] == crate::looks::CUSTOM) && self.cfg.start_pic.is_empty() => { self.pick = None; crate::iconed::open("start") }
            Act::Option(i, v) => { self.pick = None; self.change(i, v); self.commit(); if self.meta(i).page == Page::Anim { self.play(i) } }
            Act::Color(i) => { self.color = Some(i); self.hsv = to_hsv(self.val(i) as u32) }
            Act::Swatch(c) => if let Some(i) = self.color { let a = match self.val(i) as u32 >> 24 { 0 => 0xff000000, a => a << 24 }; self.change(i, (c | a) as i32); self.hsv = to_hsv(c); self.commit() },
            Act::Unchip(z, i) => if i < self.cfg.zones[z].len() { self.cfg.zones[z].remove(i); self.cfg.tie_files(true); self.commit_all() },
            Act::Chip(f, c) => { self.chip = Some((f, c)); self.grab = self.mouse; unsafe { SetCapture(self.h as _); } }
            Act::Play(i) => self.play(i),
            Act::Look(i) => { self.undo = Some(self.cfg.clone()); apply_look(&mut self.cfg, i); self.commit_all(); self.note = format!("{} applied", LOOKS[i].0) }
            Act::Undo => if let Some(o) = self.undo.take() { self.cfg.revert(o); self.commit_all(); self.note = "Previous look restored".into() },
            Act::Theme(i) => { self.undo = Some(self.cfg.clone()); apply_theme(&mut self.cfg, THEMES[i].1); self.commit_all(); self.note = format!("{} applied", THEMES[i].0) }
            Act::File(n) => if let Ok(t) = std::fs::read_to_string(dir().join("themes").join(format!("{n}.txt"))) { self.undo = Some(self.cfg.clone()); apply_theme(&mut self.cfg, &t); self.commit_all(); self.note = format!("{n} applied") },
            Act::SaveTheme => {
                let d = dir().join("themes");
                let _ = std::fs::create_dir_all(&d);
                let n = (1..).find(|n| !d.join(format!("My theme {n}.txt")).exists()).unwrap();
                self.note = if std::fs::write(d.join(format!("My theme {n}.txt")), self.cfg.to_theme()).is_ok() { format!("Saved as My theme {n}") } else { "Could not write to the themes folder".into() };
                self.scan();
            }
            Act::ThemeName(n) => if !renamed { self.theme = Some((n.clone(), n)) },
            Act::ThemeDel(n) => {
                let q = unsafe { MessageBoxW(self.h as _, wide(&format!("Delete the theme \"{n}\"? The look you have now stays as it is.")).as_ptr(), wide("Delete theme").as_ptr(), MB_OKCANCEL | MB_DEFBUTTON2) };
                if q == IDOK { self.note = if std::fs::remove_file(dir().join("themes").join(format!("{n}.txt"))).is_ok() { format!("{n} deleted") } else { "Could not delete the theme".into() }; self.scan() }
            }
            Act::Licenses => {
                let f = std::env::temp_dir().join("Plume licenses.txt");
                if std::fs::write(&f, format!("{}\n\n{}\n\n{}", crate::fonts::LICENSES, crate::looks::LICENSE, crate::zipdir::LICENSES)).is_ok() { launch(&f.to_string_lossy(), ""); }
            }
            Act::Sys(i) => sys_set(i, !sys_get(i)),
            Act::Reset => {
                let q = unsafe { MessageBoxW(self.h as _, wide("Reset every Plume setting to its default? Your pinned apps, widgets and saved themes are kept.").as_ptr(), wide("Reset settings").as_ptr(), MB_OKCANCEL | MB_DEFBUTTON2) };
                if q == IDOK { let old = std::mem::take(&mut self.cfg); (self.cfg.widgets, self.cfg.city, self.cfg.loc, self.cfg.tray, self.cfg.start_widgets) = (old.widgets, old.city, old.loc, old.tray, old.start_widgets); self.commit_all(); self.note = "Settings reset".into() }
            }
            Act::Update => crate::update::open(false),
            Act::Folder => { let d = dir(); if self.cfg.on(K::FilesOn) { crate::files::open(&d.to_string_lossy()) } else { launch(&d.to_string_lossy(), ""); } }
            Act::Bar => {
                let b = bar();
                if b != 0 { unsafe { PostMessageW(b as _, M_QUIT, 0, 0); } } else if let Ok(e) = std::env::current_exe() { let _ = std::process::Command::new(e).spawn(); }
                unsafe { SetTimer(self.h as _, 2, 700, None); }
            }
        }
    }
    fn play(&self, i: usize) { unsafe { PostMessageW(bar() as _, M_DEMO, i, self.h); } }

    fn up(&mut self) {
        unsafe { ReleaseCapture(); }
        self.drag = None;
        if let Some((from, c)) = self.chip.take() {
            // A click on an item in the list adds it. A click on one that is on the bar already does nothing.
            let to = if self.moved() { self.drop_at() } else if from.is_none() { Some((2, usize::MAX)) } else { None };
            if let Some((z, mut at)) = to {
                if let Some((k, p)) = from { self.cfg.zones[k].remove(p); if k as i32 == z && p < at { at -= 1 } }
                if from.is_none() && z >= 0 && self.cfg.zones.iter().flatten().filter(|w| **w == c).count() >= MAX_SAME {
                    self.note = format!("That is the limit of {MAX_SAME}");
                } else {
                    if z >= 0 { let l = &mut self.cfg.zones[z as usize]; l.insert(at.min(l.len()), c) }
                    self.cfg.tie_files(true);
                    self.commit_all();
                }
            }
        }
        if self.pending { self.commit() }
        self.dirty = true;
    }
}

fn checker(cv: &mut Canvas, r: R, s: f32) {
    cv.rrect(r, 4. * s, 0xFFB8B8B8);
    let q = 7. * s;
    let (nx, ny) = ((r.w / q) as i32, (r.h / q) as i32);
    for y in 0..=ny { for x in 0..=nx { if (x + y) % 2 == 0 { let c = R::new(r.x + x as f32 * q, r.y + y as f32 * q, q.min(r.w - x as f32 * q), q.min(r.h - y as f32 * q)); cv.rrect(c, 0., 0xFF7C7C7C) } } }
}

/// A Start menu in miniature: blue for search, light tiles for pinned apps, a warm card for widgets, dim rows for the app list.
fn start_preview(cv: &mut Canvas, r: R, i: usize, s: f32) {
    let get = |k: K| START_LOOKS[i].2.iter().find(|x| x.0 == k).map_or(0, |x| x.1);
    let (list, pins, wids, low) = (get(K::StartList), get(K::StartPins) == 1, get(K::StartWids) == 1, get(K::StartSearch) == 1);
    cv.rrect(r, 6. * s, 0xFF121317);
    let g = 5. * s;
    let q = r.inset(g);
    let find = R::new(q.x, if low { q.y + q.h - 7. * s } else { q.y }, q.w, 7. * s);
    cv.rrect(find, 3.5 * s, with_alpha(AC, 0.75));
    let mut m = R::new(q.x, if low { q.y } else { q.y + 7. * s + g }, q.w, q.h - 7. * s - g);
    let rows = |cv: &mut Canvas, a: R| { let mut y = a.y; while y + 4. * s <= a.y + a.h { cv.rrect(R::new(a.x, y, 4. * s, 4. * s), s, 0xFF6A6E7A); cv.rrect(R::new(a.x + 7. * s, y + s, (a.w - 7. * s) * 0.8, 2. * s), s, 0xFF4A4D57); y += 8. * s } };
    if list == 0 { let a = R::new(m.x, m.y, m.w * 0.36, m.h); rows(cv, a); m.x += a.w + g; m.w -= a.w + g }
    let mut parts: Vec<u8> = match (wids, get(K::StartWidAt) == 0) { (true, true) => vec![0, 1], (true, false) => vec![1, 0], _ => vec![1] };
    if !pins { parts.retain(|p| *p != 1) }
    for p in parts {
        if p == 0 { cv.rrect(R::new(m.x, m.y, m.w, 13. * s), 3. * s, 0xFFC98A4B); m.y += 13. * s + g; m.h -= 13. * s + g; continue }
        let (cols, z) = (((m.w + 4. * s) / (13. * s)) as usize, 9. * s);
        let step = (m.w - z) / (cols.max(2) - 1) as f32;
        let lines = if list == 2 { 1 } else { 2 };
        for k in 0..cols * lines { cv.rrect(R::new(m.x + (k % cols) as f32 * step, m.y + (k / cols) as f32 * 13. * s, z, z), 2.5 * s, 0xFFB9BECC) }
        let h = lines as f32 * 13. * s + 2. * s;
        m.y += h; m.h -= h;
    }
    if list == 2 { rows(cv, m) }
}

/// A miniature bar drawn from the theme's real values.
/// The same small bar and widget for every look, so only the material differs.
fn look_preview(cv: &mut Canvas, r: R, i: usize, s: f32) {
    let mut c = Cfg::default();
    apply_look(&mut c, i);
    cv.grad(r, 7. * s, 0xFF3F6FA8, 0xFFB0708E, false);
    let (skin, l) = (Skin::of(&c, 0.8 * s), &LOOKS[i]);
    let card = R::new(r.x + 8. * s, r.y + 7. * s, 40. * s, 20. * s);
    skin.paint(cv, card, 5. * s);
    cv.text(card, "9:41", bold(11. * s), l.7, 1, 1);
    for (q, h) in [6., 12., 8., 15., 10., 5.].iter().enumerate() { cv.rrect(R::new(r.x + r.w - (52. - 7. * q as f32) * s, r.y + (26. - h) * s, 4. * s, h * s), 2. * s, mix(l.8, l.9, q as f32 / 5.)) }
    let b = R::new(r.x + 14. * s, r.y + r.h - 28. * s, r.w - 28. * s, 24. * s);
    cv.shadow(b, 8. * s, 6. * s, 0x60000000);
    skin.paint(cv, b, 8. * s);
    for q in 0..5 {
        let x = b.x + b.w / 2. + (q as f32 - 2.) * 20. * s;
        cv.rrect(R::new(x - 6.5 * s, b.y + 4. * s, 13. * s, 13. * s), 3.5 * s, [0xFF5B8DEF, 0xFFF2A65A, 0xFF5CCB8B, 0xFFE76A8A, 0xFFB18CFF][q]);
        if q % 2 == 0 { let w = if l.10 == 1 { 2.6 } else { 8. } * s; cv.rrect(R::new(x - w / 2., b.y + 19. * s, w, 2.4 * s), 1.2 * s, l.11) }
    }
}

fn theme_preview(cv: &mut Canvas, r: R, c: &Cfg, s: f32) {
    cv.grad(r, 7. * s, 0xFF4B6A8F, 0xFF8A6E8E, false);
    let k = 0.42 * s;
    let (i, p) = (c.f(K::IconSize) * k, c.f(K::PadCross) * k + 2. * s);
    let (t, m) = (i + 2. * p, c.f(K::Margin) * k + if c.f(K::Margin) > 0. { 4. * s } else { 0. });
    let y = r.y + r.h - m - t;
    let n = 4;
    let w = n as f32 * (i + 6. * s) + 2. * p;
    let bars = match c.get(K::Style) { 0 => vec![R::new(r.x + (r.w - w) / 2., y, w, t)], 1 => vec![R::new(r.x, y, r.w, t)], _ => vec![R::new(r.x + 6. * s, y, t, t), R::new(r.x + (r.w - w) / 2., y, w, t), R::new(r.x + r.w - 6. * s - t * 1.3, y, t * 1.3, t)] };
    let rad = c.f(K::Radius) * k;
    for b in bars {
        cv.shadow(b, rad, c.f(K::Shadow) * k, ((c.f(K::ShadowA) * 2.55) as u32) << 24);
        Skin::of(c, 0.7 * s).paint(cv, b, rad);
    }
    let x0 = r.x + r.w / 2. - (n - 1) as f32 * (i + 6. * s) / 2.;
    for q in 0..n {
        let x = x0 + q as f32 * (i + 6. * s);
        let col = [0xFF5B8DEF, 0xFFF2A65A, 0xFF5CCB8B, 0xFFE76A8A][q];
        let col = if c.get(K::IconTint) == 1 { [0xFF8E8E8E, 0xFFB5B5B5, 0xFFA2A2A2, 0xFF969696][q] } else { col };
        cv.rrect(R::new(x - i / 2., y + p, i, i), i * 0.24, col);
        if q == 1 && c.get(K::Indicator) > 0 { let l = if c.get(K::Indicator) == 1 { 3. * s } else { i * 0.5 }; cv.rrect(R::new(x - l / 2., y + t - 3.5 * s, l, 2.5 * s), 1.2 * s, c.color(K::IndColor)) }
    }
}

impl Handler for Ui {
    fn event(&mut self, e: Ev) {
        if e.h != self.h { return }
        match e.msg {
            WM_MOUSEMOVE => { self.mouse = e.xy(); self.drag_to(); self.dirty = true }
            WM_MOUSELEAVE => { if self.drag.is_none() && self.chip.is_none() { self.mouse = (-1., -1.) } self.dirty = true }
            WM_LBUTTONDOWN => { self.mouse = e.xy(); self.down() }
            WM_LBUTTONUP => self.up(),
            WM_MOUSEWHEEL if self.pick.is_some() => { self.pick_top = (self.pick_top as f32 - e.wheel() * 3.).max(0.) as usize; self.dirty = true }
            WM_MOUSEWHEEL => if self.pick.is_none() && self.color.is_none() { self.target = (self.target - e.wheel() * 110. * self.s).clamp(0., self.max); self.dirty = true },
            WM_CHAR if self.theme.is_some() => {
                let t = &mut self.theme.as_mut().unwrap().1;
                match char::from_u32(e.wp as u32) { Some('\u{8}') => { t.pop(); } Some('\r') => self.end_name(), Some(k) if !k.is_control() && !"\\/:*?\"<>|".contains(k) && t.chars().count() < 40 => t.push(k), _ => {} }
                self.dirty = true;
            }
            WM_CHAR if self.naming.is_some() => {
                let t = &mut self.naming.as_mut().unwrap().1;
                match char::from_u32(e.wp as u32) { Some('\u{8}') => { t.pop(); } Some('\r') => self.end_name(), Some(k) if !k.is_control() && k != '|' && t.chars().count() < 30 => t.push(k), _ => {} }
                self.dirty = true;
            }
            // Typing anywhere else looks for a setting.
            WM_CHAR if self.city.is_none() => {
                match char::from_u32(e.wp as u32) { Some('\u{8}') => { self.find.pop(); } Some(k) if !k.is_control() && self.find.chars().count() < 30 && !(k == ' ' && self.find.is_empty()) => self.find.push(k), _ => return }
                (self.pick, self.color, self.scroll, self.target, self.dirty) = (None, None, 0., 0., true);
            }
            WM_CHAR => if let Some(c) = &mut self.city {
                match char::from_u32(e.wp as u32) { Some('\u{8}') => { c.pop(); } Some('\r') => self.find_city(), Some(k) if !k.is_control() && c.chars().count() < 60 => c.push(k), _ => {} }
                self.dirty = true;
            },
            M_WIDGET => {
                self.searching = false;
                self.places = online::found().unwrap_or_default();
                if self.places.is_empty() { self.places.push(online::Place { name: String::new(), region: "No city found with that name".into(), lat: 0., lon: 0. }) }
                self.dirty = true;
            }
            // The file explorer has some of its options in its own window too.
            // Plume Files and the icon editor save choices of their own, which this window must not put back.
            M_RELOAD => {
                let mut d = Cfg::load();
                if d.stuck { return }
                for i in 0..META.len() { if META[i].page == Page::Files || i == K::StartIcon as usize { self.cfg.set_at(i, d.at(i)); if let Some(o) = &mut self.undo { o.set_at(i, d.at(i)) } } }
                self.cfg.take_pins(&mut d);
                self.dirty = true
            }
            M_START => { self.find.clear(); self.tab = e.wp.min(TABS.len() - 1); self.scroll = 0.; self.target = 0.; self.dirty = true }
            WM_KEYDOWN => match e.wp as u16 { VK_ESCAPE => { if self.city.is_none() && self.naming.is_none() && self.theme.is_none() && self.pick.is_none() && self.color.is_none() { self.find.clear() } self.city = None; self.naming = None; self.theme = None; self.pick = None; self.color = None; self.dirty = true } VK_NEXT => { self.target = (self.target + 400. * self.s).min(self.max); self.dirty = true } VK_PRIOR => { self.target = (self.target - 400. * self.s).max(0.); self.dirty = true } _ => {} },
            WM_SIZE => { let (w, h) = ((e.lp & 0xffff) as i32, (e.lp >> 16 & 0xffff) as i32); if w > 0 && h > 0 { self.cv = Canvas::new(w, h); self.draw() } }
            WM_PAINT => self.blit(),
            WM_ACTIVATE if e.wp & 0xffff != 0 && !self.pending => { self.cfg.reload(); self.dirty = true }
            WM_TIMER => { unsafe { KillTimer(self.h as _, e.wp); } self.dirty = true }
            WM_CLOSE => { self.end_name(); if self.pending { self.commit() } self.quit = true; unsafe { DestroyWindow(self.h as _); PostQuitMessage(0) } }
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
        // Live preview while dragging a slider, at most once per frame.
        if self.pending { self.commit() }
        self.draw();
    }
}

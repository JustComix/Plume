//! What the file explorer knows, without any drawing: folder contents, sorting, selection, history, text fields and saved tabs.
use crate::win::*;
use std::collections::HashSet;
use windows_sys::Win32::Globalization::*;
use windows_sys::Win32::Storage::FileSystem::*;

/// One file, folder or drive.
#[derive(Clone, Default, Debug)]
pub struct Entry {
    pub name: String,
    pub attr: u32,
    pub size: u64,
    /// Windows file time, 100 ns steps since 1601.
    pub time: u64,
    /// Only set when the item does not sit directly in the folder shown: search results, drives and home folders.
    pub full: Option<String>,
    /// Free bytes, for drives.
    pub free: Option<u64>,
    /// Sorts the way Windows does in this language, with numbers by value.
    pub key: Box<[u8]>,
}
impl Entry {
    pub fn is_dir(&self) -> bool { self.attr & FILE_ATTRIBUTE_DIRECTORY != 0 }
    pub fn hidden(&self) -> bool { self.attr & FILE_ATTRIBUTE_HIDDEN != 0 }
    /// The contents live in the cloud or on tape. Reading them would start a download.
    pub fn away(&self) -> bool { self.attr & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN) != 0 }
    pub fn ext(&self) -> String { if self.is_dir() { String::new() } else { ext_of(&self.name).to_lowercase() } }
}

pub fn ext_of(name: &str) -> &str { match name.rfind('.') { Some(i) if i > 0 => &name[i + 1..], _ => "" } }

pub fn sort_key(name: &str) -> Box<[u8]> {
    let w: Vec<u16> = name.encode_utf16().collect();
    if w.is_empty() { return Box::default() }
    unsafe {
        let mut b = [0u16; 1024];
        let f = LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS | NORM_LINGUISTIC_CASING;
        // For sort keys the destination is counted in bytes.
        let n = LCMapStringEx(std::ptr::null(), f, w.as_ptr(), w.len() as i32, b.as_mut_ptr(), 2048, std::ptr::null(), std::ptr::null(), 0);
        if n <= 0 { return name.to_lowercase().into_bytes().into() }
        std::slice::from_raw_parts(b.as_ptr() as *const u8, n as usize).into()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum By { Name, Time, Type, Size }
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sort { pub by: By, pub desc: bool, pub dirs: bool }

pub fn compare(a: &Entry, b: &Entry, s: Sort) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    if s.dirs { match b.is_dir().cmp(&a.is_dir()) { Equal => {} o => return o } }
    let name = || a.key.cmp(&b.key).then_with(|| a.name.cmp(&b.name));
    let o = match s.by {
        By::Name => name(),
        By::Time => a.time.cmp(&b.time).then_with(name),
        By::Size => a.size.cmp(&b.size).then_with(name),
        By::Type => ext_of(&a.name).to_ascii_lowercase().cmp(&ext_of(&b.name).to_ascii_lowercase()).then_with(name),
    };
    if s.desc { o.reverse() } else { o }
}

// Paths. An empty path is the home page.

/// Joins without doubling the backslash of a drive root.
pub fn join(dir: &str, name: &str) -> String { if dir.ends_with('\\') { format!("{dir}{name}") } else { format!("{dir}\\{name}") } }
pub fn is_root(p: &str) -> bool { (p.len() <= 3 && p.as_bytes().get(1) == Some(&b':')) || (p.starts_with("\\\\") && p.trim_start_matches('\\').trim_end_matches('\\').matches('\\').count() <= 1) }
/// The folder above. A drive and a network share lead to the home page.
pub fn parent(p: &str) -> String {
    if p.is_empty() || is_root(p) { return String::new() }
    let q = p.trim_end_matches('\\');
    match q.rfind('\\') { Some(2) => q[..3].to_string(), Some(i) => q[..i].to_string(), None => String::new() }
}
pub fn leaf(p: &str) -> String {
    if p.is_empty() { return "Home".into() }
    if is_root(p) { return p.trim_end_matches('\\').to_string() }
    p.trim_end_matches('\\').rsplit('\\').next().unwrap_or(p).to_string()
}
/// Path with its label, from the top down, for the address bar.
pub fn crumbs(p: &str) -> Vec<(String, String)> {
    let mut v = vec![];
    let mut q = p.to_string();
    while !q.is_empty() { v.push((leaf(&q), q.clone())); q = parent(&q) }
    v.push(("Home".into(), String::new()));
    v.reverse();
    v
}
pub fn same(a: &str, b: &str) -> bool { a.trim_end_matches('\\').to_lowercase() == b.trim_end_matches('\\').to_lowercase() }
/// True when `p` is `dir` itself or lies anywhere below it.
pub fn within(p: &str, dir: &str) -> bool {
    let (p, d) = (p.trim_end_matches('\\').to_lowercase(), dir.trim_end_matches('\\').to_lowercase());
    p == d || (p.starts_with(&d) && p.as_bytes().get(d.len()) == Some(&b'\\'))
}
/// Tidies what someone typed or pasted: quotes, forward slashes, `%NAMES%`, and a bare `D:`.
pub fn clean(typed: &str) -> String {
    let t = typed.trim().trim_matches('"').trim();
    let t = t.strip_prefix("file:///").unwrap_or(t).replace('/', "\\");
    let mut out = String::new();
    let mut rest = t.as_str();
    while let Some(i) = rest.find('%') {
        out += &rest[..i];
        match rest[i + 1..].find('%') {
            Some(j) => match std::env::var(&rest[i + 1..i + 1 + j]) {
                Ok(v) => { out += &v; rest = &rest[i + j + 2..] }
                _ => { out.push('%'); rest = &rest[i + 1..] }
            },
            None => { out.push('%'); rest = &rest[i + 1..] }
        }
    }
    out += rest;
    // "C:name" without the backslash. Windows would look in some other folder for it.
    if out.as_bytes().first().is_some_and(|c| c.is_ascii_alphabetic()) && out.as_bytes().get(1) == Some(&b':') && out.as_bytes().get(2) != Some(&b'\\') { out.insert(2, '\\') }
    if out.len() > 3 && !out.starts_with("\\\\?") { while out.ends_with('\\') && out.len() > 3 { out.pop(); } }
    if out.eq_ignore_ascii_case("home") { out.clear() }
    out
}
/// Why a name cannot be used, or nothing when it is fine.
pub fn bad_name(n: &str) -> Option<&'static str> {
    if n.trim().is_empty() { return Some("Type a name first.") }
    if n.chars().any(|c| "\\/:*?\"<>|".contains(c) || (c as u32) < 32) { return Some("A name cannot contain \\ / : * ? \" < > |") }
    if n.ends_with('.') || n.ends_with(' ') { return Some("A name cannot end with a dot or a space.") }
    let stem = n.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|r| r.chars().count() == 1 && "0123456789¹²³".contains(r));
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") { return Some("Windows keeps that name for itself.") }
    if n.encode_utf16().count() > 255 { return Some("That name is too long.") }
    None
}

pub fn size_text(b: u64) -> String {
    if b < 1024 { return format!("{b} B") }
    let (mut v, mut i) = (b as f64 / 1024., 0);
    while v >= 1000. && i < 4 { v /= 1024.; i += 1 }
    let u = ["KB", "MB", "GB", "TB", "PB"][i];
    if v < 10. && i > 0 { format!("{v:.1} {u}") } else { format!("{v:.0} {u}") }
}
/// Date and time the way Windows is set to show them.
pub fn time_text(t: u64) -> String {
    if t == 0 { return String::new() }
    unsafe {
        let f = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
        let (mut u, mut l): (SYSTEMTIME, SYSTEMTIME) = std::mem::zeroed();
        if windows_sys::Win32::System::Time::FileTimeToSystemTime(&f, &mut u) == 0 { return String::new() }
        if windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime(std::ptr::null(), &u, &mut l) == 0 { return String::new() }
        let (mut d, mut h) = ([0u16; 80], [0u16; 80]);
        GetDateFormatEx(std::ptr::null(), DATE_SHORTDATE, &l, std::ptr::null(), d.as_mut_ptr(), 80, std::ptr::null());
        GetTimeFormatEx(std::ptr::null(), TIME_NOSECONDS, &l, std::ptr::null(), h.as_mut_ptr(), 80);
        format!("{} {}", unwide(&d), unwide(&h))
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum State { Loading, Ready, Failed(String) }

/// A place in the history, with where the person was in it.
#[derive(Clone, Default, Debug)]
pub struct Spot { pub path: String, pub scroll: f32, pub focus: String }

/// One folder on screen.
pub struct View {
    /// Changes with every folder change, so late answers for an old folder are ignored.
    pub gen: u64,
    pub path: String,
    pub back: Vec<Spot>,
    pub fwd: Vec<Spot>,
    pub items: Vec<Entry>,
    /// Positions in `items`, filtered and sorted.
    pub order: Vec<u32>,
    pub sel: Vec<bool>,
    pub focus: usize,
    pub anchor: usize,
    pub sort: Sort,
    pub filter: String,
    /// Showing matches from every folder below this one.
    pub deep: bool,
    pub hidden: bool,
    pub grid: bool,
    pub scroll: f32,
    pub scroll_to: f32,
    pub state: State,
    /// Selected as soon as they show up: a new folder, pasted files, or where the person was before.
    pub want: Vec<String>,
    /// Scrolls to the focused item on the next draw.
    pub reveal: bool,
    /// The scroll position to go back to when the folder has loaded.
    pub restore: Option<f32>,
    /// The folder changed while a listing was running.
    pub stale: bool,
    /// Inside a zip file, where nothing can be changed. A guess from the name until the listing knows.
    pub zip: bool,
}
impl View {
    pub fn new(path: &str, sort: Sort, grid: bool, hidden: bool) -> View {
        View { gen: 0, path: path.into(), back: vec![], fwd: vec![], items: vec![], order: vec![], sel: vec![], focus: 0, anchor: 0, sort, filter: String::new(), deep: false, hidden, grid,
            scroll: 0., scroll_to: 0., state: State::Loading, want: vec![], reveal: false, restore: None, stale: false, zip: crate::zipdir::maybe(path) }
    }
    pub fn at(&self, pos: usize) -> Option<&Entry> { self.order.get(pos).map(|i| &self.items[*i as usize]) }
    pub fn full(&self, e: &Entry) -> String { e.full.clone().unwrap_or_else(|| join(&self.path, &e.name)) }
    pub fn is_sel(&self, pos: usize) -> bool { self.order.get(pos).is_some_and(|i| self.sel[*i as usize]) }
    pub fn count(&self) -> usize { self.order.iter().filter(|i| self.sel[**i as usize]).count() }
    /// Only what is visible counts as selected, so a filter can never hide something that is about to be deleted.
    pub fn picked(&self) -> Vec<&Entry> { self.order.iter().filter(|i| self.sel[**i as usize]).map(|i| &self.items[*i as usize]).collect() }
    /// Whether this opens as a folder. A zip file does, unless it is itself in a zip file.
    pub fn enters(&self, e: &Entry) -> bool { e.is_dir() || !self.zip && crate::zipdir::is_zip(&e.name) }
    pub fn paths(&self) -> Vec<String> { self.picked().iter().map(|e| self.full(e)).collect() }

    /// Leaves for another folder. `trail` puts the current one in the history.
    pub fn go(&mut self, path: &str, trail: bool) {
        if trail { self.back.push(self.spot()); self.fwd.clear(); if self.back.len() > 100 { self.back.remove(0); } }
        // Going up selects the folder just left, so the way back down is one key.
        self.want = if !self.path.is_empty() && same(&parent(&self.path), path) { vec![leaf(&self.path)] } else { vec![] };
        self.path = path.into();
        self.zip = crate::zipdir::maybe(path);
        self.items.clear();
        self.order.clear();
        self.sel.clear();
        (self.focus, self.anchor, self.scroll, self.scroll_to) = (0, 0, 0., 0.);
        self.filter.clear();
        self.deep = false;
        self.state = State::Loading;
        self.restore = None;
        self.stale = false;
    }
    fn spot(&self) -> Spot { Spot { path: self.path.clone(), scroll: self.scroll_to, focus: self.at(self.focus).map(|e| e.name.clone()).unwrap_or_default() } }
    /// Walks the history. False when there is nothing that way.
    pub fn step(&mut self, back: bool) -> bool {
        let Some(s) = (if back { self.back.pop() } else { self.fwd.pop() }) else { return false };
        let here = self.spot();
        if back { self.fwd.push(here) } else { self.back.push(here) }
        self.go(&s.path, false);
        if !s.focus.is_empty() { self.want = vec![s.focus] }
        self.restore = Some(s.scroll);
        true
    }

    /// Takes a new listing. Selection, focus and scroll position stay with the same names.
    pub fn fill(&mut self, items: Vec<Entry>) {
        let id = |v: &View, e: &Entry| v.full(e);
        let chosen: HashSet<String> = self.items.iter().zip(&self.sel).filter(|x| *x.1).map(|(e, _)| id(self, e)).collect();
        let focus = self.at(self.focus).map(|e| id(self, e));
        let anchor = self.at(self.anchor).map(|e| id(self, e));
        self.sel = if chosen.is_empty() { vec![false; items.len()] } else { items.iter().map(|e| chosen.contains(&id(self, e))).collect() };
        self.items = items;
        self.arrange();
        let find = |v: &View, n: Option<String>| n.and_then(|n| v.order.iter().position(|i| id(v, &v.items[*i as usize]) == n));
        if let Some(p) = find(self, focus) { self.focus = p }
        if let Some(p) = find(self, anchor) { self.anchor = p }
        if !self.want.is_empty() {
            let hits: Vec<usize> = (0..self.order.len()).filter(|p| { let n = &self.at(*p).unwrap().name; self.want.iter().any(|w| w.eq_ignore_ascii_case(n) || w == n) }).collect();
            if !hits.is_empty() {
                self.sel.fill(false);
                for h in &hits { self.sel[self.order[*h] as usize] = true }
                (self.focus, self.anchor, self.reveal) = (hits[0], hits[0], true);
                if hits.len() == self.want.len() { self.want.clear() }
            }
        }
    }
    /// Filters and sorts again.
    pub fn arrange(&mut self) {
        let f = self.filter.to_lowercase();
        let words: Vec<&str> = if self.deep { vec![] } else { f.split_whitespace().collect() };
        let items = &self.items;
        let mut o: Vec<u32> = (0..items.len() as u32).filter(|i| {
            let e = &items[*i as usize];
            if e.hidden() && !self.hidden { return false }
            words.is_empty() || { let n = e.name.to_lowercase(); words.iter().all(|w| matches(&n, w)) }
        }).collect();
        // The home page has an order of its own.
        if !self.path.is_empty() || self.deep { let s = self.sort; o.sort_by(|a, b| compare(&items[*a as usize], &items[*b as usize], s)) }
        self.order = o;
        self.focus = self.focus.min(self.order.len().saturating_sub(1));
        self.anchor = self.anchor.min(self.order.len().saturating_sub(1));
    }
    /// Sorts again and stays on the same item.
    pub fn resort(&mut self, s: Sort) {
        let f = self.order.get(self.focus).copied();
        self.sort = s;
        self.arrange();
        if let Some(p) = f.and_then(|f| self.order.iter().position(|i| *i == f)) { self.focus = p; self.anchor = p; self.reveal = true }
    }

    pub fn clear_sel(&mut self) { self.sel.fill(false) }
    pub fn only(&mut self, pos: usize) {
        self.clear_sel();
        if let Some(i) = self.order.get(pos) { self.sel[*i as usize] = true; self.focus = pos; self.anchor = pos }
    }
    pub fn toggle(&mut self, pos: usize) {
        if let Some(i) = self.order.get(pos) { let s = &mut self.sel[*i as usize]; *s = !*s; self.focus = pos; self.anchor = pos }
    }
    /// Selects from the anchor to here.
    pub fn span(&mut self, pos: usize, add: bool) {
        if self.order.is_empty() { return }
        if !add { self.clear_sel() }
        let pos = pos.min(self.order.len() - 1);
        for p in self.anchor.min(pos)..=self.anchor.max(pos) { let i = self.order[p] as usize; self.sel[i] = true }
        self.focus = pos;
    }
    pub fn all(&mut self) { for i in &self.order { self.sel[*i as usize] = true } }
    pub fn invert(&mut self) { for i in &self.order { let s = &mut self.sel[*i as usize]; *s = !*s } }
    /// The next item whose name starts with what was typed, from the focus on and around.
    pub fn typed(&self, s: &str, next: bool) -> Option<usize> {
        let (n, s) = (self.order.len(), s.to_lowercase());
        (0..n).map(|k| (self.focus + k + next as usize) % n).find(|p| self.at(*p).unwrap().name.to_lowercase().starts_with(&s))
    }
}

/// Plain words match anywhere in a name. `*` and `?` work as in Windows.
pub fn matches(name: &str, w: &str) -> bool {
    if !w.contains(['*', '?']) { return name.contains(w) }
    let (n, p): (Vec<char>, Vec<char>) = (name.chars().collect(), w.chars().collect());
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while i < n.len() {
        if j < p.len() && (p[j] == '?' || (p[j] == n[i] && p[j] != '*')) { i += 1; j += 1 }
        else if j < p.len() && p[j] == '*' { star = Some(j); mark = i; j += 1 }
        else if let Some(s) = star { j = s + 1; mark += 1; i = mark }
        else { return false }
    }
    p[j..].iter().all(|c| *c == '*')
}

/// A one-line text field.
#[derive(Default, Clone, Debug)]
pub struct Edit { pub text: Vec<char>, pub caret: usize, pub mark: usize }
impl Edit {
    pub fn new(s: &str) -> Edit { let t: Vec<char> = s.chars().collect(); Edit { caret: t.len(), mark: 0, text: t } }
    pub fn text(&self) -> String { self.text.iter().collect() }
    pub fn range(&self) -> (usize, usize) { (self.caret.min(self.mark), self.caret.max(self.mark)) }
    pub fn picked(&self) -> String { let (a, b) = self.range(); self.text[a..b].iter().collect() }
    pub fn insert(&mut self, s: &str) {
        let (a, b) = self.range();
        let v: Vec<char> = s.chars().filter(|c| *c as u32 >= 32).collect();
        let n = v.len();
        self.text.splice(a..b, v);
        self.caret = a + n;
        self.mark = self.caret;
    }
    fn word(&self, right: bool) -> usize {
        let sep = |c: char| c == ' ' || c == '\\' || c == '.' || c == '-' || c == '_';
        let mut i = self.caret;
        if right { while i < self.text.len() && !sep(self.text[i]) { i += 1 } while i < self.text.len() && sep(self.text[i]) { i += 1 } }
        else { while i > 0 && sep(self.text[i - 1]) { i -= 1 } while i > 0 && !sep(self.text[i - 1]) { i -= 1 } }
        i
    }
    /// Handles a key. True when it was one for a text field.
    pub fn key(&mut self, vk: u16, ctrl: bool, shift: bool) -> bool {
        let (a, b) = self.range();
        let to = match vk {
            VK_LEFT => if a != b && !shift && !ctrl { a } else if ctrl { self.word(false) } else { self.caret.saturating_sub(1) },
            VK_RIGHT => if a != b && !shift && !ctrl { b } else if ctrl { self.word(true) } else { (self.caret + 1).min(self.text.len()) },
            VK_HOME => 0,
            VK_END => self.text.len(),
            VK_BACK | VK_DELETE => {
                if a == b { self.mark = match (vk, ctrl) { (VK_BACK, true) => self.word(false), (VK_BACK, _) => a.saturating_sub(1), (_, true) => self.word(true), _ => (a + 1).min(self.text.len()) } }
                self.insert("");
                return true;
            }
            0x41 if ctrl => { self.mark = 0; self.caret = self.text.len(); return true }
            _ => return false,
        };
        self.caret = to;
        if !shift { self.mark = to }
        true
    }
}

/// What is remembered between two openings, next to plume.ini.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Saved {
    /// x, y, width, height, and 1 when maximized.
    pub place: Option<[i32; 5]>,
    pub tabs: Vec<Vec<String>>,
    pub active: usize,
    /// Nothing means the usual folders; an empty list was emptied on purpose.
    pub pins: Option<Vec<String>>,
    pub side: i32,
    pub cols: Vec<i32>,
    pub sort: Option<(usize, bool)>,
}
impl Saved {
    pub fn read(t: &str) -> Saved {
        let mut s = Saved::default();
        for l in t.lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let nums = || v.split(',').filter_map(|n| n.trim().parse::<i32>().ok()).collect::<Vec<_>>();
            match k {
                "window" => s.place = nums().try_into().ok(),
                "tab" if s.tabs.len() < 60 => s.tabs.push(v.split('|').take(2).map(String::from).collect()),
                "active" => s.active = v.parse().unwrap_or(0),
                "pins_saved" => s.pins = Some(s.pins.take().unwrap_or_default()),
                "pin" if !v.is_empty() => s.pins.get_or_insert_default().push(v.into()),
                "side" => s.side = v.parse().unwrap_or(0),
                "columns" => s.cols = nums(),
                "sort" => if let [a, b] = nums()[..] { s.sort = Some((a.clamp(0, 3) as usize, b != 0)) },
                _ => {}
            }
        }
        s
    }
    pub fn text(&self) -> String {
        let mut s = String::from("; Plume Files: window, tabs and pinned folders.\n");
        let list = |v: &[i32]| v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
        if let Some(p) = &self.place { s += &format!("window = {}\n", list(p)) }
        for t in &self.tabs { s += &format!("tab = {}\n", t.join("|")) }
        s += &format!("active = {}\nside = {}\ncolumns = {}\n", self.active, self.side, list(&self.cols));
        if let Some((b, d)) = self.sort { s += &format!("sort = {b},{}\n", d as i32) }
        if let Some(p) = &self.pins { s += "pins_saved = 1\n"; for p in p { s += &format!("pin = {p}\n") } }
        s
    }
    pub fn load() -> Saved { Saved::read(&std::fs::read_to_string(crate::settings::dir().join("files.state")).unwrap_or_default()) }
    pub fn save(&self) {
        let d = crate::settings::dir();
        // Every window writes under its own name first, so two closing together cannot mix.
        let tmp = d.join(format!("files.state.{}", std::process::id()));
        if std::fs::write(&tmp, self.text()).is_ok() && std::fs::rename(&tmp, d.join("files.state")).is_err() { let _ = std::fs::remove_file(&tmp); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(n: &str, dir: bool, size: u64) -> Entry { Entry { name: n.into(), attr: if dir { FILE_ATTRIBUTE_DIRECTORY } else { 0 }, size, key: sort_key(n), ..Default::default() } }
    const S: Sort = Sort { by: By::Name, desc: false, dirs: true };
    fn names(v: &View) -> Vec<&str> { (0..v.order.len()).map(|p| v.at(p).unwrap().name.as_str()).collect() }

    #[test]
    fn zip_files_open_like_folders() {
        let mut v = View::new("C:\\x", S, false, false);
        assert!(!v.zip && v.enters(&e("a.ZIP", false, 1)) && v.enters(&e("d", true, 0)) && !v.enters(&e("a.txt", false, 1)));
        v.go("C:\\x\\a.zip\\in", true);
        assert!(v.zip && v.enters(&e("d", true, 0)) && !v.enters(&e("b.zip", false, 1)));
    }
    #[test]
    fn paths_split_and_join() {
        assert_eq!(parent("C:\\Users\\Me"), "C:\\Users");
        assert_eq!(parent("C:\\Users"), "C:\\");
        assert_eq!(parent("C:\\"), "");
        assert_eq!(parent("\\\\nas\\films\\new"), "\\\\nas\\films");
        assert_eq!(parent("\\\\nas\\films"), "");
        assert_eq!(join("C:\\", "a"), "C:\\a");
        assert_eq!(join("C:\\b", "a"), "C:\\b\\a");
        assert_eq!(crumbs("C:\\Users\\Me").iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["Home", "C:", "Users", "Me"]);
        assert_eq!(clean(" \"C:/Users/\" "), "C:\\Users");
        assert_eq!(clean("d:"), "d:\\");
        assert_eq!((clean("C:foo").as_str(), clean("C:żfoo").as_str(), clean("ż:foo").as_str()), ("C:\\foo", "C:\\żfoo", "ż:foo"));
        assert_eq!(clean("100% real"), "100% real");
        assert!(within("C:\\a\\b", "c:\\A") && within("C:\\a", "C:\\a\\") && !within("C:\\ab", "C:\\a") && within("C:\\x", "C:\\"));
    }
    #[test]
    fn names_are_checked() {
        for n in ["", " ", "a/b", "a:b", "x.", "x ", "con", "NUL.txt", "com1", "a\tb"] { assert!(bad_name(n).is_some(), "{n:?}") }
        for n in ["a", "console", ".gitignore", "com10", "żółć.txt", "a b"] { assert!(bad_name(n).is_none(), "{n:?}") }
    }
    #[test]
    fn sorts_like_windows() {
        let mut v = View::new("C:\\x", S, false, false);
        v.fill(vec![e("file10", false, 1), e("File2", false, 9), e("zoo", true, 0), e("Éclair", false, 3), e("Apple", true, 0)]);
        assert_eq!(names(&v), ["Apple", "zoo", "Éclair", "File2", "file10"]);
        v.resort(Sort { by: By::Size, desc: true, dirs: true });
        assert_eq!(names(&v)[2..], ["File2", "Éclair", "file10"]);
    }
    #[test]
    fn selection_survives_a_refresh_and_never_hides() {
        let mut v = View::new("C:\\x", S, false, false);
        v.fill(vec![e("a", false, 1), e("b", false, 1), e("c", false, 1)]);
        v.only(1);
        v.fill(vec![e("0", false, 1), e("a", false, 1), e("b", false, 1)]);
        assert_eq!(v.paths(), ["C:\\x\\b"]);
        assert_eq!(v.focus, 2);
        v.all();
        v.filter = "a".into();
        v.arrange();
        assert_eq!(v.paths(), ["C:\\x\\a"], "filtered items must not count as selected");
        // A file that disappears is not replaced by its neighbor in the selection.
        v.filter.clear(); v.arrange(); v.only(2);
        v.fill(vec![e("0", false, 1), e("a", false, 1)]);
        assert!(v.paths().is_empty());
    }
    #[test]
    fn history_goes_both_ways() {
        let mut v = View::new("C:\\a", S, false, false);
        v.go("C:\\a\\b", true);
        v.go("C:\\a", true);
        assert_eq!(v.want, ["b"]);
        assert!(v.step(true) && v.path == "C:\\a\\b" && v.step(true) && v.path == "C:\\a" && !v.step(true));
        assert!(v.step(false) && v.path == "C:\\a\\b");
    }
    #[test]
    fn search_words_and_wildcards() {
        assert!(matches("holiday photo.jpg", "photo") && matches("a.jpg", "*.jpg") && matches("abc", "a?c") && !matches("abc", "a?") && !matches("a.jpeg", "*.jpg") && matches("x", "**"));
    }
    #[test]
    fn text_field_edits() {
        let mut t = Edit::new("hello world");
        assert!(t.key(VK_BACK, false, false) && t.text().is_empty(), "a new field starts selected");
        t.insert("one two\n"); assert_eq!(t.text(), "one two");
        t.key(VK_BACK, true, false); assert_eq!(t.text(), "one ");
        t.key(VK_HOME, false, true); assert_eq!(t.picked(), "one ");
        t.insert("ż"); assert_eq!((t.text().as_str(), t.caret), ("ż", 1));
        t.key(VK_DELETE, false, false); assert_eq!(t.text(), "ż");
    }
    #[test]
    fn state_round_trip() {
        let s = Saved { place: Some([-5, 10, 900, 600, 1]), tabs: vec![vec!["C:\\a=b".into()], vec!["".into(), "D:\\".into()]], active: 1, pins: Some(vec![]), side: 200, cols: vec![1, 2, 3], sort: Some((2, true)) };
        assert_eq!(Saved::read(&s.text()), s);
        assert_eq!(Saved::read("window = 1,2\ntab\nsort = 99,x\nside = abc\n\u{0}"), Saved::default());
    }
    #[test]
    fn sizes_read_well() { assert_eq!([size_text(0), size_text(1536), size_text(5 << 20), size_text(1 << 40)], ["0 B", "2 KB", "5.0 MB", "1.0 TB"]) }
}

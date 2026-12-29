//! Desktop widgets: drawing for every type and style, and the windows that hold them.
//! The settings window uses the same drawing code for its previews.
use crate::glass::Glass;
use crate::skin::Skin;
use crate::audio::{self, Spec};
use crate::canvas::*;
use crate::online::{self, Media, Weather};
use crate::run::{self, Run, St};
use crate::settings::*;
use crate::win::*;
use crate::wins;
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use windows_sys::Win32::Globalization::*;

type Date = (u16, u16, u16);

#[derive(Default)]
pub struct Timer { pub had: Duration, pub since: Option<Instant>, pub rang: bool }
impl Timer {
    pub fn total(&self) -> Duration { self.had + self.since.map_or(Duration::ZERO, |s| s.elapsed()) }
    fn toggle(&mut self) { if let Some(s) = self.since.take() { self.had += s.elapsed() } else { self.since = Some(Instant::now()) } }
}

/// Everything a widget may show.
pub struct Data {
    pub now: SYSTEMTIME, pub h24: bool, pub cpu: f32, pub ram: f32, pub disk: f32, pub hist: VecDeque<(f32, f32)>,
    pub spec: Spec, pub weather: Option<Weather>, pub city: String, pub fail: bool, pub fahr: bool, pub media: Option<Media>, pub runs: Vec<Run>, cpu_last: (u64, u64),
}
pub fn local_time() -> SYSTEMTIME { unsafe { let mut t = std::mem::zeroed(); windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t); t } }
fn locale_num(k: u32) -> u32 { unsafe { let mut v = 0u32; GetLocaleInfoEx(std::ptr::null(), k | 0x2000_0000, &mut v as *mut _ as _, 2); v } }
pub fn fahrenheit(c: &Cfg) -> bool { match c.get(K::TempUnit) { 1 => false, 2 => true, _ => locale_num(0x0D) == 1 } }

impl Data {
    pub fn new() -> Data { Data { now: local_time(), h24: false, cpu: 0., ram: 0., disk: 0., hist: VecDeque::new(), spec: audio::SILENT, weather: None, city: String::new(), fail: false, fahr: false, media: None, runs: vec![], cpu_last: (0, 0) } }
    /// Made-up values for the previews in settings.
    pub fn demo(c: &Cfg) -> Data {
        let mut d = Data::new();
        d.h24 = c.on(K::Clock24);
        d.fahr = fahrenheit(c);
        (d.cpu, d.ram, d.disk) = (0.34, 0.58, 0.71);
        d.hist = (0..60).map(|i| { let x = i as f32; (0.35 + 0.2 * (x * 0.31).sin() + 0.12 * (x * 0.83).sin(), 0.55 + 0.04 * (x * 0.1).sin()) }).collect();
        for i in 0..audio::N { let x = i as f32; d.spec.bands[i] = (0.75 - x * 0.007) * (0.55 + 0.45 * (x * 0.55).sin() * (x * 0.21 + 1.).cos()).abs(); d.spec.peaks[i] = d.spec.bands[i] + 0.08 }
        for i in 0..256 { let x = i as f32; d.spec.wave[i] = 0.6 * (x * 0.09).sin() * (0.6 + 0.4 * (x * 0.031).sin()) }
        d.spec.level = 0.5;
        let t = d.now;
        d.city = if c.city.is_empty() { "Your city".into() } else { c.city.clone() };
        d.weather = Some(Weather { temp: 21., feels: 20., code: 2, day: true, hum: 48., wind: 11., days: (0..6).map(|i| online::Day { date: add_days((t.wYear, t.wMonth, t.wDay), i), code: [2, 0, 61, 3, 95, 71][i as usize], hi: 23. - i as f32, lo: 12. - i as f32 }).collect() });
        d.media = Some(Media { title: "Song title".into(), artist: "Artist".into(), playing: true, pos: 74, len: 210 });
        d.runs = vec![Run { path: DEMO[0].into(), st: St::On, mins: 12 }];
        d
    }
    pub fn sample(&mut self, c: &Cfg, system: bool) {
        use windows_sys::Win32::System::SystemInformation::*;
        self.now = local_time();
        self.h24 = c.on(K::Clock24);
        self.fahr = fahrenheit(c);
        self.weather = online::weather();
        self.fail = online::weather_failed();
        self.media = online::media();
        self.runs = run::states();
        self.city = c.city.clone();
        if !system { return }
        unsafe {
            let mut f = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 3];
            let p = f.as_mut_ptr();
            GetSystemTimes(p, p.add(1), p.add(2));
            let v = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
            let (idle, total) = (v(f[0]), v(f[1]) + v(f[2]));
            if self.cpu_last.1 != 0 { self.cpu = 1. - ((idle - self.cpu_last.0) as f32 / (total - self.cpu_last.1).max(1) as f32).min(1.) }
            self.cpu_last = (idle, total);
            let mut ms: MEMORYSTATUSEX = std::mem::zeroed();
            ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            GlobalMemoryStatusEx(&mut ms);
            self.ram = ms.dwMemoryLoad as f32 / 100.;
            let (mut free, mut all) = (0u64, 0u64);
            if windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(std::ptr::null(), std::ptr::null_mut(), &mut all, &mut free) != 0 && all > 0 { self.disk = 1. - free as f32 / all as f32 }
            self.hist.push_back((self.cpu, self.ram));
            if self.hist.len() > 60 { self.hist.pop_front(); }
        }
    }
}

// ---- dates and words ----

fn days_in(y: u16, m: u16) -> u16 { match m { 4 | 6 | 9 | 11 => 30, 2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 }, _ => 31 } }
/// 0 is Sunday.
fn weekday(y: u16, m: u16, d: u16) -> u16 {
    let y = if m < 3 { y - 1 } else { y };
    (y + y / 4 - y / 100 + y / 400 + [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][(m.clamp(1, 12) - 1) as usize] + d) % 7
}
fn add_days(d: Date, n: u16) -> Date { let mut d = d; for _ in 0..n { d.2 += 1; if d.2 > days_in(d.0, d.1) { d.2 = 1; d.1 += 1 } if d.1 > 12 { d.1 = 1; d.0 += 1 } } d }
fn fmt_date(d: Date, pic: &str) -> String {
    unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        (t.wYear, t.wMonth, t.wDay) = d;
        let mut b = [0u16; 80];
        GetDateFormatEx(std::ptr::null(), 0, &t, wide(pic).as_ptr(), b.as_mut_ptr(), 80, std::ptr::null());
        unwide(&b)
    }
}
fn words(h: u16, m: u16) -> [String; 2] {
    const N: [&str; 12] = ["twelve", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven"];
    const M: [&str; 7] = ["", "five", "ten", "quarter", "twenty", "twenty-five", "half"];
    let q = ((m + 2) / 5) as usize;
    let hour = N[((h + (q > 6) as u16) % 12) as usize];
    match q {
        0 => ["it's about".into(), format!("{hour} o'clock")],
        12 => ["it's nearly".into(), format!("{hour} o'clock")],
        1..=6 => [format!("{} past", M[q]), hour.into()],
        _ => [format!("{} to", M[12 - q]), hour.into()],
    }
}
pub fn sky(code: i32) -> &'static str {
    match code { 0 => "Clear", 1 => "Mostly clear", 2 => "Partly cloudy", 3 => "Cloudy", 45 | 48 => "Fog", 51..=57 => "Drizzle", 61..=67 => "Rain", 71..=77 => "Snow", 80..=82 => "Showers", 85 | 86 => "Snow showers", 95..=99 => "Thunderstorm", _ => "" }
}
pub fn deg(c: f32, fahr: bool) -> String { let v = (if fahr { c * 1.8 + 32. } else { c }).round() as i32; format!("{v}\u{B0}") }
fn hms(s: u64) -> String { if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) } }

// ---- drawing ----

/// Unscaled size of a widget.
pub fn base(w: &Widget) -> (f32, f32) {
    let wide = w.v[wf::WIDE] as f32 / 100.;
    match (w.kind, w.style()) {
        (VISUAL, 5) => (300., 300.),
        (VISUAL, _) => (460. * wide, 150.),
        (CLOCK, 0) => (if w.v[wf::SECS] != 0 { 360. } else { 300. }, 124.),
        (CLOCK, 1) => (170., 226.),
        (CLOCK, 2) => (220., 220.),
        (CLOCK, _) => (300., 124.),
        (WEATHER, 0) => (290., 132.),
        (WEATHER, _) => (400., 210.),
        (CALENDAR, 0) => (270., 262.),
        (CALENDAR, _) => (170., 180.),
        (SYSTEM, 0) => (310., 126.),
        (SYSTEM, 1) => (320., 140.),
        (SYSTEM, _) => (270., 126.),
        (MEDIA, 0) => (330. * wide.max(0.75), 112.),
        (MEDIA, _) => (330. * wide.max(0.5), 66.),
        (LAUNCH, st) => (300., if st == 0 { 72. } else { 12. } + w.runs.len().max(1).div_ceil(2) as f32 * 48. + if st == 0 { 6. } else { 4. }),
        _ => (240., 120.),
    }
}
const DEMO: [&str; 2] = ["C:\\Start My server.bat", "C:\\Start My server (Fast).bat"];
/// A widget as it looks in the settings gallery.
pub fn sample_of(kind: usize) -> Widget { let mut w = Widget::new(0, kind, 0, 0); if kind == LAUNCH { for d in DEMO { w.add_script("", d) } } w }

/// The buttons of a launcher, two in a row.
fn run_buttons(r: R, k: f32, n: usize, st: i32) -> Vec<R> {
    let top = if st == 0 { 72. } else { 12. };
    (0..n).map(|i| {
        let wide = i % 2 == 0 && i + 1 == n;
        R::new(r.x + (14. + (i % 2) as f32 * 140.) * k, r.y + (top + (i / 2) as f32 * 48.) * k, if wide { 272. } else { 132. } * k, 40. * k)
    }).collect()
}
fn launcher(p: &mut Pen, r: R, w: &Widget, d: &Data, hot: Option<(f32, f32)>) {
    let (k, st, a1, tx) = (p.k, w.style(), w.col(wf::ACCENT), w.col(wf::TEXT));
    let b = |x: f32, y: f32, w: f32, h: f32| R::new(r.x + x * k, r.y + y * k, w * k, h * k);
    let dim = with_alpha(tx, 0.68);
    let (title, names) = w.labels();
    let state = |i: usize| d.runs.iter().find(|r| r.path == w.runs[i].path).map_or((St::Off, 0), |r| (r.st, r.mins));
    let one = names.len() == 1;
    if st == 0 {
        p.t(b(18., 10., 264., 30.), &title, 18., 600, tx, 0);
        // The one worth telling about: running first, then a failed start.
        let rank = |s: St| match s { St::On => 0, St::Starting => 1, St::Stopping => 2, St::Failed => 3, St::Off => 4 };
        let top = (0..names.len()).map(|i| (state(i), i)).min_by_key(|x| rank(x.0.0));
        let (c, t) = match top {
            None => (dim, "Click to choose a script".into()),
            Some(((s, m), i)) => {
                let n = if one { "" } else { names[i].as_str() };
                let long = match m { 0 => String::new(), 1..=59 => format!(" \u{B7} {m} min"), _ => format!(" \u{B7} {} h {} min", m / 60, m % 60) };
                match s {
                    St::On => (0xFF5BD68A, format!("{}{long}", if one { "On".into() } else { format!("{n} is on") })),
                    St::Starting => (0xFFFFC94D, format!("Starting {n}").trim().to_string() + "..."),
                    St::Stopping => (0xFFFFC94D, "Stopping...".into()),
                    St::Failed => (0xFFFF6B6B, format!("{n} stopped while starting").trim().replacen("stopped", if one { "Stopped" } else { "stopped" }, 1)),
                    St::Off => (dim, "Off".into()),
                }
            }
        };
        p.cv.circle(r.x + 23. * k, r.y + 51. * k, 4.5 * k, c);
        p.t(b(36., 39., 250., 24.), &t, 13.5, 400, dim, 0);
    }
    if names.is_empty() { let q = run_buttons(r, k, 1, st)[0]; p.cv.rrect(q, 10. * k, with_alpha(tx, 0.12)); p.t(q, "Choose a script", 14., 600, tx, 1) }
    for (i, q) in run_buttons(r, k, names.len(), st).into_iter().enumerate() {
        let (s, over) = (state(i).0, hot.is_some_and(|h| q.has(h.0, h.1)));
        let live = matches!(s, St::On | St::Starting);
        let bg = match s { St::On => a1, St::Starting | St::Stopping => with_alpha(a1, 0.45), _ => with_alpha(tx, 0.12) };
        p.cv.rrect(q, 10. * k, bg);
        if over { p.cv.rrect(q, 10. * k, 0x22FFFFFF) }
        // Dark ink on a light accent, light ink on a dark one.
        let light = ((a1 >> 16 & 255) * 3 + (a1 >> 8 & 255) * 6 + (a1 & 255)) / 10 > 140;
        let ink = if s == St::On { if light { 0xFF14161C } else { 0xFFFFFFFF } } else { tx };
        let label = if one { if live { "Stop" } else if s == St::Stopping { "Stopping" } else { "Start" } } else { &names[i] };
        let shade = p.shade;
        p.shade = shade && s != St::On;
        p.g(R::new(q.x + 8. * k, q.y, 26. * k, q.h), if live { "\u{E71A}" } else { "\u{E768}" }, 13., ink);
        p.t(R::new(q.x + 38. * k, q.y, q.w - 46. * k, q.h), label, 14.5, 600, ink, 0);
        p.shade = shade;
    }
}

struct Pen<'a> { cv: &'a mut Canvas, k: f32, face: u8, shade: bool }
impl Pen<'_> {
    fn f(&self, size: f32, w: i32) -> Font { Font { size: (size * self.k).round().max(5.) as i32, weight: w, glyph: false, face: self.face } }
    /// Text that shrinks to fit its box. Without a card behind it, it gets a soft shadow so it stays readable on any wallpaper.
    fn t(&mut self, r: R, s: &str, size: f32, w: i32, c: u32, ax: i32) {
        let mut f = self.f(size, w);
        let tw = text_w(s, f);
        if tw > r.w && size > 18. { f = self.f(size * (r.w / tw * 0.98).max(0.68), w) }
        self.put(r, s, f, c, ax);
    }
    fn put(&mut self, r: R, s: &str, f: Font, c: u32, ax: i32) {
        if self.shade { let d = (1.2 * self.k).max(1.); self.cv.text(R::new(r.x + d, r.y + d, r.w, r.h), s, f, with_alpha(0xFF000000, 0.5 * (c >> 24) as f32 / 255.), ax, 1) }
        self.cv.text(r, s, f, c, ax, 1);
    }
    fn g(&mut self, r: R, s: &str, size: f32, c: u32) { let f = glyph(size * self.k); self.put(r, s, f, c, 1) }
}

/// Draws one widget into `r`. `k` scales the unscaled layout, `hot` is the pointer.
pub fn draw(cv: &mut Canvas, r: R, w: &Widget, d: &Data, tm: &Timer, cal: i32, hot: Option<(f32, f32)>, k: f32, skin: &Skin) {
    let worn = w.v[wf::SKIN] != 0;
    let bg = if worn { skin.c1 } else { w.col(wf::BG) };
    if worn { skin.paint(cv, r, w.v[wf::RADIUS] as f32 * k) } else { cv.rrect(r, w.v[wf::RADIUS] as f32 * k, bg) }
    let (a1, a2, tx) = (w.col(wf::ACCENT), w.col(wf::ACCENT2), w.col(wf::TEXT));
    let dim = with_alpha(tx, 0.68);
    let st = w.style();
    let mut p = Pen { cv, k, face: w.v[wf::FONT] as u8, shade: bg >> 24 < 70 && (tx >> 8) & 255 > 110 };
    // Boxes below are written in unscaled units from the card's corner.
    let b = |x: f32, y: f32, w: f32, h: f32| R::new(r.x + x * k, r.y + y * k, w * k, h * k);
    let (bw, bh) = (r.w / k, r.h / k);
    let t = &d.now;
    let today: Date = (t.wYear, t.wMonth, t.wDay);
    let hour = if d.h24 { t.wHour } else { (t.wHour + 11) % 12 + 1 };
    match w.kind {
        VISUAL => visual(p.cv, r.inset(if bg >> 24 > 0 || st == 5 { 12. * k } else { 2. * k }), st, w.v[wf::BARS] as usize, w.v[wf::GAIN] as f32 / 100., a1, a2, &d.spec, k),
        CLOCK => match st {
            0 => {
                let mut s = if d.h24 { format!("{hour:02}:{:02}", t.wMinute) } else { format!("{hour}:{:02}", t.wMinute) };
                if w.v[wf::SECS] != 0 { s += &format!(":{:02}", t.wSecond) }
                let ap = if d.h24 { "" } else if t.wHour < 12 { "AM" } else { "PM" };
                let aw = if ap.is_empty() { 0. } else { 34. };
                p.t(b(12., 6., bw - 24. - aw, 78.), &s, 68., 600, tx, 1);
                p.t(b(bw - 14. - aw, 42., aw, 26.), ap, 15., 600, a1, 1);
                p.t(b(12., 84., bw - 24., 26.), &fmt_date(today, "dddd, d MMMM"), 16., 400, dim, 1);
            }
            1 => {
                p.t(b(10., 6., bw - 20., 88.), &format!("{hour:02}"), 88., 600, tx, 1);
                p.t(b(10., 88., bw - 20., 88.), &format!("{:02}", t.wMinute), 88., 600, a1, 1);
                let s = if w.v[wf::SECS] != 0 { format!("{} \u{B7} {:02}s", fmt_date(today, "ddd d MMM"), t.wSecond) } else { fmt_date(today, "ddd, d MMM") };
                p.t(b(10., 188., bw - 20., 26.), &s, 15., 400, dim, 1);
            }
            2 => {
                let (cx, cy, rad) = (r.x + r.w / 2., r.y + r.h / 2., r.w / 2. - 14. * k);
                let at = |a: f32, q: f32| (cx + a.sin() * rad * q, cy - a.cos() * rad * q);
                let tau = std::f32::consts::TAU;
                p.cv.arc(cx, cy, rad, 2.5 * k, 1., with_alpha(tx, 0.35));
                for i in 0..12 { let a = i as f32 / 12. * tau; let big = i % 3 == 0; p.cv.line(at(a, if big { 0.8 } else { 0.87 }), at(a, 0.92), if big { 3.5 } else { 2. } * k, with_alpha(tx, if big { 0.9 } else { 0.5 })) }
                let m = t.wMinute as f32 + t.wSecond as f32 / 60.;
                p.cv.line((cx, cy), at((t.wHour % 12) as f32 / 12. * tau + m / 720. * tau, 0.5), 6. * k, tx);
                p.cv.line((cx, cy), at(m / 60. * tau, 0.76), 4. * k, tx);
                if w.v[wf::SECS] != 0 { let a = t.wSecond as f32 / 60. * tau; p.cv.line(at(a, -0.16), at(a, 0.84), 1.8 * k, a1) }
                p.cv.circle(cx, cy, 5.5 * k, a1);
            }
            _ => {
                let [a, z] = words(t.wHour, t.wMinute);
                p.t(b(18., 16., bw - 36., 40.), &a, 30., 400, dim, 0);
                p.t(b(18., 54., bw - 36., 54.), &z, 44., 600, a1, 0);
            }
        },
        WEATHER => {
            let Some(x) = &d.weather else {
                let (a, z) = if d.city.is_empty() { ("Pick your city", "Click to open settings") } else if d.fail { ("No weather right now", "Trying again soon") } else { ("Loading weather", d.city.as_str()) };
                p.t(b(14., bh / 2. - 28., bw - 28., 28.), a, 18., 600, tx, 1);
                p.t(b(14., bh / 2., bw - 28., 24.), z, 13., 400, dim, 1);
                return;
            };
            weather_icon(p.cv, r.x + 56. * k, r.y + 52. * k, 74. * k, x.code, x.day, a1);
            p.t(b(104., 10., 100., 60.), &deg(x.temp, d.fahr), 50., 600, tx, 0);
            p.t(b(106., 66., bw - 118., 22.), sky(x.code), 15., 600, tx, 0);
            if let Some(q) = x.days.first() { p.t(b(bw - 84., 16., 70., 22.), &format!("\u{2191} {}", deg(q.hi, d.fahr)), 14., 400, tx, 2); p.t(b(bw - 84., 38., 70., 22.), &format!("\u{2193} {}", deg(q.lo, d.fahr)), 14., 400, dim, 2) }
            if st == 0 {
                let wind = if d.fahr { format!("{:.0} mph", x.wind * 0.621) } else { format!("{:.0} km/h", x.wind) };
                p.t(b(18., 98., bw * 0.42, 22.), &d.city, 13., 600, dim, 0);
                p.t(b(bw * 0.42, 98., bw * 0.58 - 14., 22.), &format!("{}% humidity  \u{B7}  {wind}", x.hum.round()), 12., 400, dim, 2);
            } else {
                p.t(b(18., 88., bw - 36., 22.), &format!("{}  \u{B7}  Feels like {}", d.city, deg(x.feels, d.fahr)), 13., 400, dim, 0);
                p.cv.rrect(b(18., 114., bw - 36., 1.), 0., with_alpha(tx, 0.15));
                let n = x.days.len().saturating_sub(1).clamp(1, 5);
                let cw = (bw - 20.) / n as f32;
                for (i, q) in x.days.iter().skip(1).take(n).enumerate() {
                    let x0 = 10. + i as f32 * cw;
                    p.t(b(x0, 120., cw, 20.), &fmt_date(q.date, "ddd"), 13., 400, dim, 1);
                    weather_icon(p.cv, r.x + (x0 + cw / 2.) * k, r.y + 157. * k, 32. * k, q.code, true, a1);
                    p.t(b(x0, 178., cw, 22.), &format!("{} {}", deg(q.hi, d.fahr), deg(q.lo, d.fahr)), 13., 600, tx, 1);
                }
            }
        }
        CALENDAR if st == 1 => {
            p.cv.rrect(b(0., 0., bw, 44.), w.v[wf::RADIUS] as f32 * k, a1);
            p.cv.rrect(b(0., 24., bw, 20.), 0., a1);
            p.shade = false;
            p.t(b(8., 8., bw - 16., 28.), &fmt_date(today, "MMMM"), 17., 600, ink(a1), 1);
            p.t(b(8., 48., bw - 16., 94.), &t.wDay.to_string(), 84., 600, tx, 1);
            p.t(b(8., 142., bw - 16., 26.), &fmt_date(today, "dddd"), 16., 400, dim, 1);
        }
        CALENDAR => {
            let m = t.wYear as i32 * 12 + t.wMonth as i32 - 1 + cal;
            let (y, m) = ((m / 12) as u16, (m % 12 + 1) as u16);
            p.t(b(18., 10., bw - 36., 30.), &fmt_date((y, m, 1), "MMMM yyyy"), 18., 600, tx, 0);
            // Windows counts from Monday here, `weekday` from Sunday.
            let first = (locale_num(0x100C) as u16 + 1) % 7;
            let (cw, rh) = ((bw - 24.) / 7., 30.);
            for i in 0..7u16 { let wd = (first + i) % 7; p.t(b(12. + i as f32 * cw, 42., cw, 22.), &fmt_date((2023, 1, 1 + wd), "ddd").chars().take(2).collect::<String>(), 12., 600, dim, 1) }
            let lead = (weekday(y, m, 1) + 7 - first) % 7;
            for q in 1..=days_in(y, m) {
                let c = lead + q - 1;
                let rc = b(12. + (c % 7) as f32 * cw, 66. + (c / 7) as f32 * rh, cw, rh);
                let is = (y, m, q) == today;
                if is { p.cv.circle(rc.x + rc.w / 2., rc.y + rc.h / 2., 13.5 * k, a1) }
                p.t(rc, &q.to_string(), 13.5, if is { 600 } else { 400 }, if is { ink(a1) } else { tx }, 1);
            }
        }
        SYSTEM => {
            let v = [("CPU", d.cpu, a1), ("RAM", d.ram, a2), ("Disk", d.disk, mix(a1, a2, 0.5))];
            match st {
                0 => for (i, (n, q, c)) in v.iter().enumerate() {
                    let cx = bw / 6. * (i as f32 * 2. + 1.);
                    p.cv.arc(r.x + cx * k, r.y + 52. * k, 34. * k, 7. * k, 1., with_alpha(tx, 0.14));
                    p.cv.arc(r.x + cx * k, r.y + 52. * k, 34. * k, 7. * k, *q, *c);
                    p.t(b(cx - 30., 38., 60., 28.), &format!("{:.0}%", q * 100.), 16., 600, tx, 1);
                    p.t(b(cx - 40., 95., 80., 22.), n, 13., 400, dim, 1);
                },
                1 => {
                    let g = b(14., 40., bw - 28., bh - 54.);
                    let n = 60;
                    let sw = g.w / (n - 1) as f32;
                    let h = |i: usize, ram: bool| (i + d.hist.len()).checked_sub(n).map(|j| { let q = d.hist[j]; g.h * (if ram { q.1 } else { q.0 }).clamp(0.01, 1.) });
                    for q in 1..4 { p.cv.rrect(R::new(g.x, g.y + g.h * q as f32 / 4., g.w, 1.), 0., with_alpha(tx, 0.08)) }
                    for px in 0..g.w as i32 {
                        let (i, f) = ((px as f32 / sw) as usize, (px as f32 / sw).fract());
                        if let (Some(y0), Some(y1)) = (h(i, false), h((i + 1).min(n - 1), false)) { let y = y0 + (y1 - y0) * f; p.cv.grad(R::new(g.x + px as f32, g.y + g.h - y, 1., y), 0., with_alpha(a1, 0.5), with_alpha(a1, 0.05), false) }
                    }
                    for (ram, c) in [(true, a2), (false, a1)] { for i in 1..n { if let (Some(y0), Some(y1)) = (h(i - 1, ram), h(i, ram)) { p.cv.line((g.x + (i - 1) as f32 * sw, g.y + g.h - y0), (g.x + i as f32 * sw, g.y + g.h - y1), 2. * k, c) } } }
                    for (i, (n, q, c)) in v[..2].iter().enumerate() { let x = 16. + i as f32 * 100.; p.cv.circle(r.x + (x + 4.) * k, r.y + 23. * k, 4. * k, *c); p.t(b(x + 14., 12., 84., 22.), &format!("{n} {:.0}%", q * 100.), 13.5, 600, tx, 0) }
                }
                _ => for (i, (n, q, c)) in v.iter().enumerate() {
                    let y = 14. + i as f32 * 34.;
                    p.t(b(16., y, 50., 24.), n, 13.5, 400, dim, 0);
                    p.cv.rrect(b(64., y + 8., bw - 128., 8.), 4. * k, with_alpha(tx, 0.14));
                    p.cv.rrect(b(64., y + 8., ((bw - 128.) * q).max(8.), 8.), 4. * k, *c);
                    p.t(b(bw - 60., y, 44., 24.), &format!("{:.0}%", q * 100.), 13.5, 600, tx, 2);
                },
            }
        }
        LAUNCH => launcher(&mut p, r, w, d, hot),
        MEDIA => {
            let none = Media { title: "Nothing playing".into(), ..Default::default() };
            let m = d.media.as_ref().unwrap_or(&none);
            if st == 1 {
                p.t(b(12., 6., bw - 24., 32.), &m.title, 22., 600, tx, 1);
                p.t(b(12., 38., bw - 24., 22.), &m.artist, 14., 400, dim, 1);
                return;
            }
            p.cv.grad(b(14., 16., 64., 64.), 10. * k, a1, mix(a1, 0xFF000000, 0.35), false);
            let ic = p.shade; p.shade = false;
            p.g(b(14., 16., 64., 64.), "\u{E8D6}", 28., ink(a1));
            p.shade = ic;
            let f = p.f(16., 600);
            p.put(b(92., 12., bw - 106., 24.), &m.title, f, tx, 0);
            let f = p.f(13., 400);
            p.put(b(92., 35., bw - 106., 20.), &m.artist, f, dim, 0);
            for (q, g) in media_buttons(r, k).iter().zip(["\u{E892}", if m.playing { "\u{E769}" } else { "\u{E768}" }, "\u{E893}"]) {
                if hot.is_some_and(|h| q.has(h.0, h.1)) { p.cv.rrect(*q, 7. * k, with_alpha(tx, 0.16)) }
                p.g(*q, g, 14., tx);
            }
            if m.len > 0 {
                let l = b(14., 92., bw - 28., 5.);
                p.cv.rrect(l, 2.5 * k, with_alpha(tx, 0.16));
                p.cv.rrect(R::new(l.x, l.y, (l.w * m.pos as f32 / m.len as f32).max(l.h), l.h), 2.5 * k, a1);
                p.t(b(bw - 114., 60., 100., 24.), &format!("{} / {}", hms(m.pos as u64), hms(m.len as u64)), 12., 400, dim, 2);
            }
        }
        _ => {
            let (total, full) = (tm.total().as_secs_f32(), w.v[wf::MINS] as f32 * 60.);
            let (run, down) = (tm.since.is_some(), st == 1);
            let left = (full - total).max(0.);
            let done = down && left <= 0.;
            p.t(b(12., 10., bw - 24., 64.), &hms(if down { left.ceil() as u64 } else { total as u64 }), 52., 600, if done { a1 } else { tx }, 1);
            let s = if done { "Time's up. Click to reset" } else if run { "Click to pause" } else if total > 0. { "Paused. Click to go on" } else if down { "Click to start, scroll to change" } else { "Click to start" };
            p.t(b(10., 74., bw - 20., 22.), s, 13., 400, dim, 1);
            if down { let l = b(20., 103., bw - 40., 5.); p.cv.rrect(l, 2.5 * k, with_alpha(tx, 0.16)); if left > 0. { p.cv.rrect(R::new(l.x, l.y, (l.w * left / full).max(l.h), l.h), 2.5 * k, a1) } }
        }
    }
}
pub fn media_buttons(r: R, k: f32) -> [R; 3] { [0., 1., 2.].map(|i| R::new(r.x + (88. + i * 34.) * k, r.y + 57. * k, 30. * k, 28. * k)) }
/// Black or white, whichever reads better on `c`.
fn ink(c: u32) -> u32 { let l = (c >> 16 & 255) * 3 + (c >> 8 & 255) * 6 + (c & 255); if l > 1350 { 0xFF15161B } else { 0xFFFFFFFF } }

/// The spectrum itself, shared by desktop widgets and the bar.
pub fn visual(cv: &mut Canvas, r: R, style: i32, n: usize, gain: f32, a1: u32, a2: u32, sp: &Spec, k: f32) {
    let n = n.clamp(4, 96);
    let look = |v: &[f32; audio::N], x: f32| { let p = x.clamp(0., 1.) * (audio::N - 1) as f32; let i = (p as usize).min(audio::N - 2); ((v[i] + (v[i + 1] - v[i]) * (p - i as f32)) * gain).clamp(0., 1.) };
    let slot = r.w / n as f32;
    let bw = (slot * 0.66).max(1.);
    let at = |i: usize| i as f32 / (n - 1) as f32;
    match style {
        0 => for i in 0..n {
            let (v, c) = (look(&sp.bands, at(i)), mix(a1, a2, at(i)));
            let h = (v * r.h).max(bw.min(3. * k));
            let x = r.x + i as f32 * slot + (slot - bw) / 2.;
            cv.grad(R::new(x, r.y + r.h - h, bw, h), bw / 2., c, with_alpha(c, 0.55), false);
        },
        1 => for i in 0..n {
            let h = (look(&sp.bands, at(i)) * r.h).max(bw.min(4. * k));
            cv.rrect(R::new(r.x + i as f32 * slot + (slot - bw) / 2., r.y + (r.h - h) / 2., bw, h), bw / 2., mix(a1, a2, at(i)));
        },
        2 => {
            let rows = (r.h / (7. * k)).round().clamp(4., 24.);
            let ch = r.h / rows;
            for i in 0..n {
                let (lit, top) = ((look(&sp.bands, at(i)) * rows).round(), (look(&sp.peaks, at(i)) * rows).round());
                for q in 0..rows as i32 {
                    let on = (q as f32) < lit || (q as f32 == top - 1.);
                    let c = mix(a1, a2, q as f32 / (rows - 1.));
                    cv.rrect(R::new(r.x + i as f32 * slot + slot * 0.1, r.y + r.h - (q + 1) as f32 * ch + ch * 0.12, slot * 0.8, ch * 0.76), 1. * k, if on { c } else { with_alpha(c, 0.13) });
                }
            }
        }
        3 | 4 => {
            let w = r.w as i32;
            let y = |px: i32| {
                let x = px as f32 / w.max(2) as f32;
                if style == 3 { let p = x.clamp(0., 1.) * 254.; let i = p as usize; let v = sp.wave[i] + (sp.wave[i + 1] - sp.wave[i]) * p.fract(); r.y + r.h / 2. - (v * gain).clamp(-1., 1.) * (r.h / 2. - 2. * k) }
                else { let v = [-0.02f32, -0.01, 0., 0.01, 0.02].iter().map(|o| look(&sp.bands, x + o)).sum::<f32>() / 5.; r.y + r.h - 2. * k - v * (r.h - 4. * k) }
            };
            let t = 2.4 * k;
            for px in 0..w {
                let (a, b, c) = (y(px), y(px + 1), mix(a1, a2, px as f32 / w as f32));
                if style == 4 { cv.grad(R::new(r.x + px as f32, a, 1., r.y + r.h - a), 0., with_alpha(c, 0.6), with_alpha(c, 0.06), false) }
                cv.rrect(R::new(r.x + px as f32, a.min(b) - t / 2., 1., (a - b).abs() + t), 0., c);
            }
        }
        _ => {
            let (cx, cy, max) = (r.x + r.w / 2., r.y + r.h / 2., r.w.min(r.h) / 2.);
            let r0 = max * (0.5 + 0.06 * sp.level);
            let m = n.max(12) * 2;
            let t = (std::f32::consts::TAU * r0 / m as f32 * 0.6).max(1.2);
            for i in 0..m {
                // Bass at the top, mirrored left and right.
                let f = 1. - (i as f32 / m as f32 * 2. - 1.).abs();
                let (sn, cs) = ((i as f32 + 0.5) / m as f32 * std::f32::consts::TAU).sin_cos();
                let q = r0 + t + look(&sp.bands, f) * (max - r0 - t * 1.5);
                cv.line((cx + sn * r0, cy - cs * r0), (cx + sn * q, cy - cs * q), t, mix(a1, a2, f));
            }
            cv.glow(cx, cy, r0 * 0.95, r0 * 0.95, with_alpha(a1, 0.10 + 0.5 * sp.level));
        }
    }
}

pub fn weather_icon(cv: &mut Canvas, cx: f32, cy: f32, z: f32, code: i32, day: bool, accent: u32) {
    let (sun, cloud, dark, drop) = (0xFFFFC94D, 0xFFE9EDF5, 0xFFB4BDCC, accent | 0xFF000000);
    let orb = |cv: &mut Canvas, x: f32, y: f32, q: f32| {
        if day {
            for i in 0..8 { let (s, c) = (i as f32 / 8. * std::f32::consts::TAU).sin_cos(); cv.line((x + s * q * 1.42, y - c * q * 1.42), (x + s * q * 1.8, y - c * q * 1.8), q * 0.22, sun) }
            cv.circle(x, y, q, sun);
        } else {
            // A crescent from many thin slices of a disc.
            let q = q * 1.25;
            for i in 0..(q * 2.) as i32 {
                let v = i as f32 + 0.5 - q;
                let a = (q * q - v * v).max(0.).sqrt();
                let (ox, oy, or) = (q * 0.45, -q * 0.3, q * 0.88);
                let h = or * or - (v - oy).powi(2);
                let end = if h > 0. { (ox - h.sqrt()).min(a) } else { a };
                if end > -a { cv.rrect(R::new(x - a, y + v - 0.5, end + a, 1.), 0., 0xFFF3E7B8) }
            }
        }
    };
    let puff = |cv: &mut Canvas, x: f32, y: f32, q: f32, c: u32| {
        cv.circle(x - q * 0.55, y + q * 0.12, q * 0.42, c);
        cv.circle(x + q * 0.05, y - q * 0.18, q * 0.56, c);
        cv.circle(x + q * 0.62, y + q * 0.16, q * 0.38, c);
        cv.rrect(R::new(x - q * 0.6, y + q * 0.05, q * 1.25, q * 0.49), q * 0.2, c);
    };
    match code {
        0 => orb(cv, cx, cy, z * 0.24),
        1 | 2 => { orb(cv, cx + z * 0.16, cy - z * 0.14, z * 0.18); puff(cv, cx - z * 0.05, cy + z * 0.12, z * if code == 1 { 0.27 } else { 0.36 }, cloud) }
        3 => { puff(cv, cx + z * 0.14, cy - z * 0.1, z * 0.3, dark); puff(cv, cx - z * 0.05, cy + z * 0.08, z * 0.4, cloud) }
        45 | 48 => { puff(cv, cx, cy - z * 0.12, z * 0.38, cloud); for i in 0..2 { cv.line((cx - z * 0.32, cy + z * (0.24 + 0.14 * i as f32)), (cx + z * 0.32, cy + z * (0.24 + 0.14 * i as f32)), z * 0.055, dark) } }
        _ => {
            puff(cv, cx, cy - z * 0.12, z * 0.42, if code >= 95 { dark } else { cloud });
            let snow = matches!(code, 71..=77 | 85 | 86);
            for i in 0..3 {
                let (x, y) = (cx + (i as f32 - 1.) * z * 0.22, cy + z * if i == 1 { 0.33 } else { 0.27 });
                if snow { cv.circle(x, y, z * 0.05, 0xFFFFFFFF) } else if code < 95 || i != 1 { cv.line((x + z * 0.03, y - z * 0.06), (x - z * 0.03, y + z * if code < 60 { 0. } else { 0.09 }), z * 0.05, drop) }
            }
            if code >= 95 { for (a, b) in [((0.05, 0.1), (-0.06, 0.27)), ((-0.06, 0.27), (0.05, 0.27)), ((0.05, 0.27), (-0.04, 0.46))] { cv.line((cx + a.0 * z, cy + a.1 * z), (cx + b.0 * z, cy + b.1 * z), z * 0.06, sun) } }
        }
    }
}

// ---- windows ----

pub struct Desk { pub id: u32, pub layer: Layer, s: f32, key: String, pub timer: Timer, pub cal: i32, pub grab: Option<(f32, f32, bool)>, hot: Option<(f32, f32)>, through: bool, top: bool, raised: bool, pub covered: bool, glass: Option<(f32, Glass)> }

/// Closest match for one axis: the new start and the line it now touches. Lines to line up with come before the grid.
fn snap(v: f32, len: f32, edges: &[f32], mids: &[f32], grid: Option<(f32, f32)>, near: f32) -> (f32, Option<f32>) {
    let mut best: Option<(f32, f32, f32)> = None;
    let mut look = |to: f32, line: f32| { let d = (v - to).abs(); if d < near && best.is_none_or(|b| d < b.0) { best = Some((d, to, line)) } };
    for m in mids { look(m - len / 2., *m) }
    for e in edges { look(*e, *e); look(e - len, *e) }
    if let Some((_, to, line)) = best { return (to.round(), Some(line)) }
    let Some((o, step)) = grid else { return (v.round(), None) };
    let to = |x: f32| ((x - o) / step).round() * step + o - x;
    let (a, b) = (to(v), to(v + len));
    ((v + if a.abs() <= b.abs() { a } else { b }).round(), None)
}

/// Where an align button puts something of size `w` by `h`. Operations: left, center, right, top, middle, bottom, beside.
pub fn aligned(op: u32, t: RECT, (w, h): (i32, i32), (x, y): (i32, i32), gap: i32, side: i32) -> (i32, i32) {
    match (op, side) {
        (0, _) => (t.left, y), (1, _) => ((t.left + t.right - w) / 2, y), (2, _) => (t.right - w, y),
        (3, _) => (x, t.top), (4, _) => (x, (t.top + t.bottom - h) / 2), (5, _) => (x, t.bottom - h),
        (_, 0) => (x, t.top - gap - h), (_, 1) => (x, t.bottom + gap), (_, 2) => (t.right + gap, y), _ => (t.left - gap - w, y),
    }
}

/// The grid and alignment lines shown while a widget is dragged.
pub struct Guide { pub mon: HMONITOR, ex: Vec<f32>, mx: Vec<f32>, ey: Vec<f32>, my: Vec<f32>, grid: Option<(f32, f32, f32)>, _back: Option<Layer>, v: Layer, h: Layer, s: f32 }
impl Guide {
    /// `others` holds the bar and the other widgets. The grid goes right behind the widget being dragged.
    pub fn new(mon: HMONITOR, step: Option<f32>, show: bool, others: &[RECT], under: H, color: u32) -> Guide {
        let (m, a, s) = unsafe { mon_info(mon) };
        let on: Vec<&RECT> = others.iter().filter(|r| r.left < m.right && r.right > m.left && r.top < m.bottom && r.bottom > m.top).collect();
        let (mut ex, mut mx) = (vec![a.left as f32, a.left as f32 + 16. * s, a.right as f32 - 16. * s, a.right as f32], vec![(m.left + m.right) as f32 / 2.]);
        let (mut ey, mut my) = (vec![a.top as f32, a.top as f32 + 16. * s, a.bottom as f32 - 16. * s, a.bottom as f32], vec![(m.top + m.bottom) as f32 / 2.]);
        for r in on {
            ex.extend([r.left as f32, r.right as f32]); mx.push((r.left + r.right) as f32 / 2.);
            ey.extend([r.top as f32, r.bottom as f32, r.top as f32 - 8. * s, r.bottom as f32 + 8. * s]); my.push((r.top + r.bottom) as f32 / 2.);
        }
        let (w, h) = (m.right - m.left, m.bottom - m.top);
        let (cx, cy) = ((w / 2) as f32, (h / 2) as f32);
        let ex_style = WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        // Counted from the middle of the screen, so the center is always on a line.
        let back = step.filter(|_| show).map(|g| {
            let g = g * s;
            let mut l = Layer::new("PlumePopup", ex_style, m.left, m.top, w, h);
            l.cv.clear(0x30000000);
            let ink = |i: i32| if i == 0 { with_alpha(color | 0xff000000, 0.8) } else if i % 5 == 0 { 0x48FFFFFF } else { 0x20FFFFFF };
            let t = s.max(1.).round();
            // Very fine grids would turn into a solid sheet, so draw only every fifth line.
            let every = if g < 9. * s { 5 } else { 1 };
            for (len, mid, down) in [(w as f32, cx, true), (h as f32, cy, false)] {
                let n = (len / 2. / g) as i32;
                for i in (-n..=n).filter(|i| i % every == 0 && *i != 0).chain([0]) {
                    let p = (mid + i as f32 * g).round();
                    l.cv.rrect(if down { R::new(p, 0., t, h as f32) } else { R::new(0., p, w as f32, t) }, 0., ink(i));
                }
            }
            l.present(0, 0, 1.);
            unsafe { SetWindowPos(l.h as _, under as _, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); }
            l
        });
        let t = (2. * s).round() as i32;
        let line = |w: i32, h: i32| { let mut l = Layer::new("PlumePopup", ex_style, m.left, m.top, w, h); l.cv.clear(0xFFFF5C8A); l };
        Guide { mon, ex, mx, ey, my, grid: step.map(|g| (m.left as f32 + cx, m.top as f32 + cy, g * s)), _back: back, v: line(t, h), h: line(w, t), s }
    }
    /// Moves a widget with the pointer. `free` ignores every line, `lock` keeps it in its column.
    pub fn drag(&mut self, d: &mut Desk, px: f32, py: f32, lock: bool, free: bool) {
        let Some((gx, gy, _)) = d.grab else { return };
        let (x, y, w, h) = (px - gx, py - gy, d.layer.cv.w as f32, d.layer.cv.h as f32);
        let (mut a, mut b) = ((x.round(), None), (y.round(), None));
        if !free {
            a = snap(x, w, &self.ex, &self.mx, self.grid.map(|g| (g.0, g.2)), 9. * self.s);
            b = snap(y, h, &self.ey, &self.my, self.grid.map(|g| (g.1, g.2)), 9. * self.s);
        }
        if lock { a = (d.layer.x as f32, None) }
        (d.layer.x, d.layer.y) = (a.0 as i32, b.0 as i32);
        d.layer.present(0, 0, 1.);
        d.back();
        if let Some(l) = a.1 { self.v.x = l as i32 - self.v.cv.w / 2; self.v.present(0, 0, 1.) }
        if let Some(l) = b.1 { self.h.y = l as i32 - self.h.cv.h / 2; self.h.present(0, 0, 1.) }
        for (l, on) in [(&self.v, a.1.is_some()), (&self.h, b.1.is_some())] { unsafe { ShowWindow(l.h as _, if on { SW_SHOWNOACTIVATE } else { SW_HIDE }); } }
    }
}

/// `span` is the bar's left edge and width on screen, for widgets that match it.
pub struct Desks { pub all: Vec<Desk>, pub data: Data, pub span: Option<(i32, i32)> }
impl Desks {
    pub fn new() -> Desks { Desks { all: vec![], data: Data::new(), span: None } }
    pub fn has(&self, c: &Cfg, kind: usize) -> bool { self.all.iter().any(|d| c.widgets.iter().any(|w| w.id == d.id && w.kind == kind)) }
    /// A visualizer somebody can actually see.
    pub fn visible_visual(&self, c: &Cfg) -> bool { self.all.iter().any(|d| !d.covered && c.widgets.iter().any(|w| w.id == d.id && w.kind == VISUAL)) }

    /// Matches the open windows to the settings.
    pub fn sync(&mut self, c: &Cfg) {
        self.all.retain(|d| c.on(K::WidgetsOn) && c.widgets.iter().any(|w| w.id == d.id && (w.v[wf::THROUGH] != 0) == d.through));
        if !c.on(K::WidgetsOn) { return }
        for w in &c.widgets {
            let (x, y, s) = spot(w);
            let (bw, bh) = base(w);
            let k = s * w.v[wf::SIZE] as f32 / 100.;
            let (mut pw, ph) = ((bw * k).round() as i32, (bh * k).round() as i32);
            let x = match self.span.filter(|_| w.matched()) { Some(b) => { pw = b.1; b.0 } None => x };
            let i = self.all.iter().position(|d| d.id == w.id).unwrap_or_else(|| {
                let through = w.v[wf::THROUGH] != 0;
                let layer = Layer::new("PlumeWidget", WS_EX_NOACTIVATE | if through { WS_EX_TRANSPARENT } else { 0 }, x, y, pw, ph);
                self.all.push(Desk { id: w.id, layer, s, key: String::new(), timer: Timer::default(), cal: 0, grab: None, hot: None, through, top: true, raised: false, covered: false, glass: None });
                self.all.len() - 1
            });
            let d = &mut self.all[i];
            if (d.layer.cv.w, d.layer.cv.h) != (pw, ph) { d.layer.cv = Canvas::new(pw, ph) }
            if d.grab.is_none() { d.layer.x = x; d.layer.y = y }
            d.s = s;
            d.key.clear();
            d.stack(w.v[wf::LAYER] == 1, false);
        }
        self.draw(c, false);
        for d in &mut self.all { d.layer.show(); d.restack() }
    }

    /// Keeps matching widgets exactly as wide as the bar, on every frame in which it changes.
    pub fn fit(&mut self, c: &Cfg, span: Option<(i32, i32)>) {
        if self.span == span { return }
        self.span = span;
        let Some((x, wd)) = span else { return };
        for d in &mut self.all {
            let Some(w) = c.widgets.iter().find(|w| w.id == d.id && w.matched()) else { continue };
            let h = d.layer.cv.h;
            if d.layer.cv.w != wd { d.layer.cv = Canvas::new(wd, h) }
            d.layer.x = x;
            d.paint(w, &self.data, &Skin::of(c, d.s));
        }
    }

    /// Redraws widgets whose content changed. `sound` redraws only the visualizers.
    pub fn draw(&mut self, c: &Cfg, sound: bool) {
        if sound { self.data.spec = audio::spec() }
        for d in &mut self.all {
            let Some(w) = c.widgets.iter().find(|w| w.id == d.id) else { continue };
            if sound { if w.kind == VISUAL && !d.covered { d.paint(w, &self.data, &Skin::of(c, d.s)) } continue }
            let k = key(w, &self.data, d);
            if k != d.key { d.key = k; d.paint(w, &self.data, &Skin::of(c, d.s)) }
        }
    }

    /// Pauses widgets nobody can see and keeps desktop widgets above the wallpaper.
    pub fn stack(&mut self, c: &Cfg, fg: H, wins: &[H]) {
        let desk = unsafe { FindWindowW(wide("Progman").as_ptr(), std::ptr::null()) } as H;
        let shell = matches!(wins::class(fg).as_str(), "Progman" | "WorkerW");
        for d in &mut self.all {
            let r = win_rect(d.layer.h);
            let hides = |h: H| unsafe { if IsIconic(h as _) != 0 || IsWindowVisible(h as _) == 0 { return false } let q = win_rect(h); q.left <= r.left && q.top <= r.top && q.right >= r.right && q.bottom >= r.bottom };
            d.covered = if d.top { wins::fullscreen(fg, &work_area(d.layer.h).0) } else { !d.raised && wins.iter().any(|h| hides(*h)) };
            if d.top { d.layer_visible(!d.covered); d.back() }
            let Some(w) = c.widgets.iter().find(|w| w.id == d.id) else { continue };
            // "Show desktop" lifts the wallpaper above everything, so follow it, and drop back when a window returns.
            let sunk = below(d.layer.h, desk) || (shell && below(d.layer.h, fg));
            if w.v[wf::LAYER] == 0 && (sunk || (d.raised && !shell)) { d.stack(false, sunk) }
        }
    }

    pub fn ring(&mut self, c: &Cfg) {
        for d in &mut self.all {
            let Some(w) = c.widgets.iter().find(|w| w.id == d.id && w.kind == TIMER && w.style() == 1) else { continue };
            if !d.timer.rang && d.timer.since.is_some() && d.timer.total().as_secs() >= w.v[wf::MINS] as u64 * 60 {
                d.timer.toggle();
                d.timer.rang = true;
                unsafe { windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK); }
            }
        }
    }
}

fn below(h: H, other: H) -> bool {
    if other == 0 { return false }
    let mut p = other;
    for _ in 0..2000 { p = unsafe { GetWindow(p as _, GW_HWNDNEXT) } as H; if p == 0 { return false } if p == h { return true } }
    false
}
/// Saved position, or somewhere sensible when that monitor is gone.
fn spot(w: &Widget) -> (i32, i32, f32) {
    unsafe {
        let m = MonitorFromPoint(POINT { x: w.x + 20, y: w.y + 20 }, MONITOR_DEFAULTTONULL);
        if !m.is_null() { return (w.x, w.y, mon_info(m).2) }
        let (_, r, s) = mon_info(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY));
        let (bw, bh) = base(w);
        let k = s * w.v[wf::SIZE] as f32 / 100.;
        (w.x.clamp(r.left, (r.right - (bw * k) as i32).max(r.left)), w.y.clamp(r.top, (r.bottom - (bh * k) as i32).max(r.top)), s)
    }
}

fn key(w: &Widget, d: &Data, k: &Desk) -> String {
    let t = &d.now;
    let sec = if w.v[wf::SECS] != 0 { t.wSecond } else { 0 };
    let hot = k.hot.map(|h| (h.0 as i32 / 8, h.1 as i32 / 8));
    match w.kind {
        VISUAL => "v".into(),
        CLOCK => format!("{} {} {sec} {} {}", t.wHour, t.wMinute, t.wDay, d.h24),
        WEATHER => format!("{:?} {} {} {}", d.weather, d.city, d.fail, d.fahr),
        CALENDAR => format!("{} {} {}", t.wDay, t.wMonth, k.cal),
        SYSTEM => format!("{:.2} {:.2} {:.2} {}", d.cpu, d.ram, d.disk, if w.style() == 1 { t.wSecond } else { 0 }),
        MEDIA => format!("{:?} {hot:?}", d.media),
        LAUNCH => format!("{:?} {hot:?}", d.runs),
        _ => format!("{} {} {}", k.timer.total().as_secs(), k.timer.since.is_some(), w.v[wf::MINS]),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tap { None, Prev, Play, Next, Settings, Run(usize) }
impl Desk {
    fn layer_visible(&self, on: bool) { unsafe { if (IsWindowVisible(self.layer.h as _) != 0) != on { ShowWindow(self.layer.h as _, if on { SW_SHOWNOACTIVATE } else { SW_HIDE }); } } }
    fn stack(&mut self, top: bool, raised: bool) {
        self.top = top; self.raised = raised;
        let f = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        unsafe {
            if top || raised { SetWindowPos(self.layer.h as _, HWND_TOPMOST, 0, 0, 0, 0, f); }
            else { SetWindowPos(self.layer.h as _, HWND_NOTOPMOST, 0, 0, 0, 0, f); SetWindowPos(self.layer.h as _, HWND_BOTTOM, 0, 0, 0, 0, f); }
        }
        self.restack();
    }
    fn rect(&self) -> R { R::new(0., 0., self.layer.cv.w as f32, self.layer.cv.h as f32) }
    fn scale(&self, w: &Widget) -> f32 { self.s * w.v[wf::SIZE] as f32 / 100. }
    fn restack(&mut self) { if let Some(g) = &mut self.glass { g.1.stale() } self.back() }
    /// Keeps the frosted glass right behind the card.
    fn back(&mut self) {
        let l = &self.layer;
        let Some((rad, g)) = &mut self.glass else { return };
        if unsafe { IsWindowVisible(l.h as _) } == 0 { g.hide(); return }
        g.place(l.h, [l.x, l.y, l.cv.w, l.cv.h], &[R::new(0., 0., l.cv.w as f32, l.cv.h as f32)], *rad);
    }
    fn paint(&mut self, w: &Widget, d: &Data, skin: &Skin) {
        let (r, k) = (self.rect(), self.scale(w));
        self.layer.cv.clear(0);
        // Fully clear pixels let the mouse fall through, so give the whole widget a trace of color to grab.
        if !self.through { self.layer.cv.rrect(r, 0., 0x01000000) }
        draw(&mut self.layer.cv, r, w, d, &self.timer, self.cal, self.hot, k, skin);
        self.layer.present(0, 0, 1.);
        if w.v[wf::SKIN] != 0 && skin.blur {
            let rad = w.v[wf::RADIUS] as f32 * k;
            match &mut self.glass { Some(g) => g.0 = rad, None => self.glass = Glass::new().map(|g| (rad, g)) }
        } else { self.glass = None }
        self.back();
    }
    pub fn hover(&mut self, p: Option<(f32, f32)>) { self.hot = p }

    pub fn tap(&mut self, w: &Widget, d: &Data, x: f32, y: f32) -> Tap {
        match w.kind {
            TIMER if self.timer.rang => self.reset(),
            TIMER => self.timer.toggle(),
            CALENDAR => self.cal = 0,
            WEATHER if d.city.is_empty() => return Tap::Settings,
            MEDIA if w.style() == 1 => return Tap::Play,
            MEDIA => if let Some(i) = media_buttons(self.rect(), self.scale(w)).iter().position(|b| b.has(x, y)) { return [Tap::Prev, Tap::Play, Tap::Next][i] },
            LAUNCH if w.runs.is_empty() => return Tap::Settings,
            LAUNCH => if let Some(i) = run_buttons(self.rect(), self.scale(w), w.runs.len(), w.style()).iter().position(|b| b.has(x, y)) { return Tap::Run(i) },
            _ => {}
        }
        Tap::None
    }
    pub fn reset(&mut self) { self.timer = Timer::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn time_in_words() {
        let w = |h, m| words(h, m).join(" ");
        assert_eq!(w(4, 10), "ten past four");
        assert_eq!(w(23, 58), "it's nearly twelve o'clock");
        assert_eq!(w(0, 1), "it's about twelve o'clock");
        assert_eq!(w(12, 45), "quarter to one");
        assert_eq!(w(9, 30), "half past nine");
    }
    #[test]
    fn snapping_prefers_alignment_over_the_grid() {
        let g = Some((1000., 20.));
        // Center on a line at 900, then an edge, then only the grid, then nothing at all.
        assert_eq!(snap(803., 200., &[], &[900.], g, 9.), (800., Some(900.)));
        assert_eq!(snap(495., 200., &[700.], &[], g, 9.), (500., Some(700.)));
        assert_eq!(snap(411., 200., &[], &[900.], g, 9.), (420., None));
        assert_eq!(snap(411.4, 200., &[], &[900.], None, 9.), (411., None));
        // The nearer of the two sides goes to the grid.
        assert_eq!(snap(411., 191., &[], &[], g, 9.), (409., None));
    }
    #[test]
    fn align_buttons() {
        let t = RECT { left: 100, top: 1300, right: 500, bottom: 1360 };
        let p = |op, side| aligned(op, t, (200, 100), (7, 9), 8, side);
        assert_eq!([p(0, 0), p(1, 0), p(2, 0)], [(100, 9), (200, 9), (300, 9)]);
        assert_eq!([p(3, 0), p(4, 0), p(5, 0)], [(7, 1300), (7, 1280), (7, 1260)]);
        assert_eq!([p(6, 0), p(6, 1), p(6, 2), p(6, 3)], [(7, 1192), (7, 1368), (508, 9), (-108, 9)]);
    }
    #[test]
    fn dates() {
        assert_eq!(weekday(2026, 12, 27), 0);
        assert_eq!(weekday(2024, 2, 29), 4);
        assert_eq!(add_days((2026, 12, 30), 3), (2027, 1, 2));
        assert_eq!((days_in(1900, 2), days_in(2000, 2)), (28, 29));
    }
    #[test]
    fn every_style_draws_at_every_size() {
        let c = Cfg::default();
        for (k, kind) in WKINDS.iter().enumerate() {
            for st in 0..kind.styles.len() {
                for size in [40, 100, 300] {
                    let mut w = sample_of(k);
                    w.set(wf::STYLE, st as i32); w.set(wf::SIZE, size); w.set(wf::SECS, 1);
                    let (b, s) = (base(&w), size as f32 / 100.);
                    let mut cv = Canvas::new((b.0 * s) as i32, (b.1 * s) as i32);
                    for d in [Data::demo(&c), Data::new()] {
                        cv.clear(0);
                        let r = R::new(0., 0., cv.w as f32, cv.h as f32);
                        draw(&mut cv, r, &w, &d, &Timer::default(), 5, Some((50., 50.)), s, &Skin::of(&c, 1.));
                        assert!(cv.buf().iter().any(|p| *p != 0), "{} {} is blank", kind.name, kind.styles[st]);
                    }
                }
            }
        }
    }
}

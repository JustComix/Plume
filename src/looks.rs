//! Icons people choose themselves. A `Look` is a short recipe kept in plume.ini: which picture, which colors, which background.
//! The bar only reads recipes and Plume's own plain picture files. Pictures from outside are decoded by the icon editor, in its own process.
use crate::canvas::*;
use crate::settings::{dir, Cfg, K};
use std::path::PathBuf;
use std::sync::LazyLock;

/// Name and outline of every symbol, on a square of 256 units. From Phosphor Icons, MIT license, see assets/symbols.
pub static SYMBOLS: LazyLock<Vec<(&'static str, &'static str)>> = LazyLock::new(|| include_str!("../assets/symbols/symbols.txt").lines().filter_map(|l| l.split_once('|')).collect());
pub const LICENSE: &str = include_str!("../assets/symbols/LICENSE.txt");

#[derive(Clone, Debug, PartialEq)]
pub enum Src { Own, Sym(String), Pic(String) }
pub const COLORS: [&str; 4] = ["original", "gray", "tint", "solid"];
pub const PLATES: [&str; 3] = ["none", "rounded", "circle"];
#[derive(Clone, Debug, PartialEq)]
pub struct Look { pub src: Src, pub color: usize, pub ink: u32, pub plate: usize, pub back: u32, pub size: i32 }
impl Default for Look { fn default() -> Look { Look { src: Src::Own, color: 0, ink: 0xFF8AB4FF, plate: 0, back: 0xFF4B3FC4, size: 100 } } }

impl Look {
    /// Anything odd in the text is clamped or replaced. An unknown picture means there is no look at all.
    pub fn parse(t: &str) -> Option<Look> {
        let mut p = t.split(';').map(str::trim);
        let src = match p.next()?.split_once(':').unwrap_or((t.split(';').next()?.trim(), "")) {
            ("own", _) => Src::Own,
            ("sym", n) => Src::Sym(SYMBOLS.iter().find(|s| s.0.eq_ignore_ascii_case(n))?.0.into()),
            ("pic", n) if good_id(n) => Src::Pic(n.into()),
            _ => return None,
        };
        let d = Look::default();
        let mut at = |l: &[&str]| p.next().and_then(|v| l.iter().position(|c| *c == v)).unwrap_or(0);
        let color = at(&COLORS);
        let hex = |v: Option<&str>, d: u32| v.and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(d) | 0xFF000000;
        let ink = hex(p.next(), d.ink);
        let plate = p.next().and_then(|v| PLATES.iter().position(|c| *c == v)).unwrap_or(0);
        Some(Look { src, color, ink, plate, back: hex(p.next(), d.back), size: p.next().and_then(|v| v.parse::<i32>().ok()).unwrap_or(100).clamp(30, 100) })
    }
    /// What goes into plume.ini. Empty when nothing differs from the app's own icon.
    pub fn line(&self) -> String {
        if self.src == Src::Own && self.color == 0 && self.plate == 0 && self.size == 100 { return String::new() }
        let s = match &self.src { Src::Own => "own".into(), Src::Sym(n) => format!("sym:{n}"), Src::Pic(n) => format!("pic:{n}") };
        format!("{s};{};{:06X};{};{:06X};{}", COLORS[self.color], self.ink & 0xffffff, PLATES[self.plate], self.back & 0xffffff, self.size)
    }
}

/// Draws a look as a square picture. `text` is the color symbols have unless they were given one, `tint` the bar's own icon coloring.
pub fn render(l: &Look, px: i32, text: u32, tint: (i32, u32), own: impl FnOnce(i32) -> Option<Image>, pic: impl FnOnce(&str) -> Option<Image>) -> Option<Image> {
    let px = px.clamp(8, 512);
    let z = (px * l.size / 100).max(4);
    let ink = l.ink | 0xFF000000;
    let solid = |im: &mut Image, c: u32| { im.small.clear(); for p in &mut im.px { *p = premul(c, (*p >> 24) as f32 / 255.) } };
    let mut im = match &l.src { Src::Own => own(z)?, Src::Sym(n) => symbol(n, z)?, Src::Pic(n) => pic(n)?.shrink(z) };
    match (&l.src, l.color) {
        (Src::Sym(_), c) => solid(&mut im, if c == 0 { text } else { ink }),
        (_, 0) => im.recolor(tint.0, tint.1),
        (_, 3) => solid(&mut im, ink),
        (_, c) => im.recolor(c as i32, ink),
    }
    if l.plate == 0 && im.w == px && im.h == px { return Some(im) }
    let mut c = Canvas::new(px, px);
    c.clear(0);
    let f = px as f32;
    if l.plate > 0 { c.rrect(R::new(0., 0., f, f), if l.plate == 1 { f * 0.24 } else { f / 2. }, l.back | 0xFF000000) }
    let k = z as f32 / im.w.max(im.h).max(1) as f32;
    let (w, h) = (im.w as f32 * k, im.h as f32 * k);
    // On whole pixels, so nothing gets softer than it has to.
    c.image(&im, Blit::at(((f - w) / 2.).round() + w / 2., ((f - h) / 2.).round() + h / 2., w, h));
    Some(Image { w: px, h: px, px: c.buf().to_vec(), small: vec![] })
}
/// The look of an app as the bar shows it, or nothing when it has none or its picture is gone.
pub fn icon(line: &str, px: i32, cfg: &Cfg, text: K, own: impl FnOnce(i32) -> Option<Image>) -> Option<Image> {
    if line.is_empty() { return None }
    render(&Look::parse(line)?, px, cfg.color(text), (cfg.get(K::IconTint), cfg.color(K::TintColor)), own, load)
}

/// The Start button's picture at the size of an icon. Nothing when it is one of the six symbols drawn on the spot.
pub fn start(cfg: &Cfg, px: i32) -> Option<Image> {
    let crate::settings::Kind::Choice(c) = crate::settings::META[K::StartIcon as usize].kind else { return None };
    let text = cfg.color(K::Text);
    match c[cfg.get(K::StartIcon) as usize] {
        CUSTOM => render(&Look::parse(&cfg.start_pic)?, px, text, (0, 0), |z| Some(panes(z, text)), load),
        n => render(&Look { src: Src::Sym(symbol(n, 4).map(|_| n.into())?), size: START_SIZE, ..Look::default() }, px, text, (0, 0), |_| None, |_| None),
    }
}
/// As large as the Windows symbol beside it.
pub const START_SIZE: i32 = 68;
/// The Windows symbol as a picture, for giving it other colors.
pub fn panes(px: i32, col: u32) -> Image {
    let mut c = Canvas::new(px, px);
    c.clear(0);
    let f = px as f32;
    classic(&mut c, 0, (f / 2., f / 2.), f * 0.56, f * 0.56, 0., f / 48., col);
    Image { w: px, h: px, px: c.buf().to_vec(), small: vec![] }
}

// ---- picture files ----

/// Pictures are kept at most this many pixels wide and high.
pub const SIDE: i32 = 256;
fn folder() -> PathBuf { dir().join("icons") }
fn good_id(n: &str) -> bool { n.len() == 16 && n.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) }
fn bytes(im: &Image) -> Vec<u8> {
    let mut b = b"PLPC".to_vec();
    b.extend((im.w as u32).to_le_bytes());
    for p in &im.px { b.extend(p.to_le_bytes()) }
    b
}
/// The size has to match exactly, so a cut off or foreign file is refused before anything is made of it.
fn unbytes(b: &[u8]) -> Option<Image> {
    let side = i32::from_le_bytes(b.strip_prefix(b"PLPC")?.get(..4)?.try_into().ok()?);
    if !(1..=SIDE).contains(&side) || b.len() != 8 + (side * side * 4) as usize { return None }
    let px = b[8..].chunks_exact(4).map(|c| { let a = c[3]; u32::from_le_bytes([c[0].min(a), c[1].min(a), c[2].min(a), a]) }).collect();
    Some(Image { w: side, h: side, px, small: vec![] })
}
/// The name of a picture follows from what is in it, so a file never changes and the same picture is kept once.
pub fn id(im: &Image) -> String { format!("{:016x}", bytes(im).iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))) }
pub fn load(n: &str) -> Option<Image> { if good_id(n) { load_at(&folder().join(format!("{n}.pic"))) } else { None } }
fn load_at(p: &std::path::Path) -> Option<Image> {
    use std::io::Read;
    let max = 8 + (SIDE * SIDE * 4) as u64;
    let mut b = vec![];
    std::fs::File::open(p).ok()?.take(max + 1).read_to_end(&mut b).ok()?;
    unbytes(&b)
}
pub fn store(im: &Image) -> std::io::Result<()> {
    let (tmp, dst) = (folder().join(format!("{}.tmp", id(im))), folder().join(format!("{}.pic", id(im))));
    // Stored before: only its date changes, so that it counts as new.
    if load(&id(im)).is_some() { if let Ok(f) = std::fs::File::options().write(true).open(&dst) { let _ = f.set_modified(std::time::SystemTime::now()); } return Ok(()) }
    std::fs::create_dir_all(folder())?;
    std::fs::write(&tmp, bytes(im))?;
    std::fs::rename(tmp, dst)
}
/// Removes Plume's own pictures, and the folder if nothing else is in it.
pub fn clear(folder: &std::path::Path) {
    clean(folder, &[], 0);
    let _ = std::fs::remove_dir(folder);
}
/// Removes pictures that no icon uses any more. New ones may belong to an editor that is still saving.
pub fn sweep(cfg: &Cfg) {
    let used: Vec<String> = cfg.pins.iter().map(|p| &p.look).chain([&cfg.start_pic, &cfg.files_pic]).filter_map(|l| match Look::parse(l)?.src { Src::Pic(n) => Some(n), _ => None }).collect();
    clean(&folder(), &used, 300)
}
fn clean(folder: &std::path::Path, used: &[String], secs: u64) {
    let new = |f: &std::path::Path| secs > 0 && f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().map_or(true, |d| d.as_secs() < secs));
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()) {
        let n = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if good_id(&n) && f.extension().is_some_and(|e| e == "pic" || e == "tmp") && !used.contains(&n) && !new(&f) { let _ = std::fs::remove_file(f); }
    }
}

// ---- symbols ----

/// A symbol in white. Its color comes from whoever draws it.
pub fn symbol(name: &str, px: i32) -> Option<Image> {
    let d = SYMBOLS.iter().find(|s| s.0 == name)?.1;
    let px = px.clamp(4, 512);
    Some(Image { w: px, h: px, px: fill(&outline(d), px as usize).into_iter().map(|a| a as u32 * 0x01010101).collect(), small: vec![] })
}

type P = (f32, f32);
/// Reads the drawing commands of an SVG path and turns its curves into short straight lines.
fn outline(d: &str) -> Vec<Vec<P>> {
    let b = d.as_bytes();
    let mut i = 0;
    let skip = |i: &mut usize| while *i < b.len() && (b[*i] == b',' || b[*i].is_ascii_whitespace()) { *i += 1 };
    let num = |i: &mut usize| -> Option<f32> {
        skip(i);
        let s = *i;
        if *i < b.len() && matches!(b[*i], b'-' | b'+') { *i += 1 }
        let mut dot = false;
        while *i < b.len() && (b[*i].is_ascii_digit() || b[*i] == b'.' && !dot) { dot |= b[*i] == b'.'; *i += 1 }
        d[s..*i].parse().ok()
    };
    // The two switches of an arc may be written without anything between them and the next number.
    let flag = |i: &mut usize| -> Option<bool> { skip(i); let f = *b.get(*i)?; *i += 1; Some(f == b'1') };
    let mut out: Vec<Vec<P>> = vec![];
    let (mut p, mut start, mut ctl, mut cmd, mut last) = ((0f32, 0f32), (0f32, 0f32), (0f32, 0f32), 0u8, 0u8);
    loop {
        skip(&mut i);
        let Some(c) = b.get(i) else { break };
        if c.is_ascii_alphabetic() { cmd = *c; i += 1 } else if matches!(cmd, 0 | b'Z' | b'z') { break }
        let o = if cmd.is_ascii_lowercase() { p } else { (0., 0.) };
        let at = |i: &mut usize| -> Option<P> { Some((num(i)? + o.0, num(i)? + o.1)) };
        let up = cmd.to_ascii_uppercase();
        let mut go = || -> Option<()> {
            match up {
                b'M' => { p = at(&mut i)?; start = p; out.push(vec![p]); cmd = if cmd == b'm' { b'l' } else { b'L' } }
                b'Z' => p = start,
                b'L' => p = at(&mut i)?,
                b'H' => p.0 = num(&mut i)? + o.0,
                b'V' => p.1 = num(&mut i)? + o.1,
                b'C' | b'S' => {
                    let a = if up == b'C' { at(&mut i)? } else if matches!(last, b'C' | b'S') { (2. * p.0 - ctl.0, 2. * p.1 - ctl.1) } else { p };
                    let (c, e) = (at(&mut i)?, at(&mut i)?);
                    for k in 1..12 {
                        let t = k as f32 / 12.;
                        let u = 1. - t;
                        let f = |a0: f32, a1: f32, a2: f32, a3: f32| u * u * u * a0 + 3. * u * u * t * a1 + 3. * u * t * t * a2 + t * t * t * a3;
                        out.last_mut()?.push((f(p.0, a.0, c.0, e.0), f(p.1, a.1, c.1, e.1)));
                    }
                    ctl = c;
                    p = e;
                }
                b'Q' => {
                    let (c, e) = (at(&mut i)?, at(&mut i)?);
                    for k in 1..12 { let t = k as f32 / 12.; let u = 1. - t; out.last_mut()?.push((u * u * p.0 + 2. * u * t * c.0 + t * t * e.0, u * u * p.1 + 2. * u * t * c.1 + t * t * e.1)) }
                    p = e;
                }
                b'A' => {
                    let (rx, ry, rot, big, sweep) = (num(&mut i)?.abs(), num(&mut i)?.abs(), num(&mut i)?, flag(&mut i)?, flag(&mut i)?);
                    let e = at(&mut i)?;
                    arc(out.last_mut()?, p, e, rx, ry, rot.to_radians(), big, sweep);
                    p = e;
                }
                _ => return None,
            }
            if up == b'Z' { return Some(()) }
            if up != b'M' { out.last_mut()?.push(p) }
            Some(())
        };
        if go().is_none() { break }
        last = up;
    }
    out
}
/// The points along an elliptic arc, by the formulas in the SVG standard.
#[allow(clippy::too_many_arguments)]
fn arc(out: &mut Vec<P>, a: P, b: P, mut rx: f32, mut ry: f32, rot: f32, big: bool, sweep: bool) {
    if rx < 1e-4 || ry < 1e-4 || a == b { return }
    let (sn, cs) = rot.sin_cos();
    let (dx, dy) = ((a.0 - b.0) / 2., (a.1 - b.1) / 2.);
    let (x, y) = (cs * dx + sn * dy, -sn * dx + cs * dy);
    let l = (x / rx).powi(2) + (y / ry).powi(2);
    if l > 1. { rx *= l.sqrt(); ry *= l.sqrt() }
    let (x2, y2, r2) = ((rx * y).powi(2), (ry * x).powi(2), (rx * ry).powi(2));
    let k = ((r2 - x2 - y2).max(0.) / (x2 + y2)).sqrt() * if big == sweep { -1. } else { 1. };
    let (cx, cy) = (k * rx * y / ry, -k * ry * x / rx);
    let (mx, my) = (cs * cx - sn * cy + (a.0 + b.0) / 2., sn * cx + cs * cy + (a.1 + b.1) / 2.);
    let from = ((y - cy) / ry).atan2((x - cx) / rx);
    let mut turn = ((-y - cy) / ry).atan2((-x - cx) / rx) - from;
    let full = std::f32::consts::TAU;
    if sweep && turn < 0. { turn += full } else if !sweep && turn > 0. { turn -= full }
    let n = ((turn.abs() / 0.2).ceil() as i32).clamp(1, 40);
    for q in 1..n { let (s, c) = (from + turn * q as f32 / n as f32).sin_cos(); out.push((mx + cs * rx * c - sn * ry * s, my + sn * rx * c + cs * ry * s)) }
}
/// How much of each pixel the shape covers, from 0 to 255.
fn fill(shape: &[Vec<P>], px: usize) -> Vec<u8> {
    const SUB: usize = 5;
    let k = px as f32 / 256.;
    let mut cov = vec![0f32; px * px];
    let mut hits: Vec<(f32, i32)> = vec![];
    for line in 0..px * SUB {
        let y = (line as f32 + 0.5) / SUB as f32;
        hits.clear();
        for s in shape {
            for i in 0..s.len() {
                let (a, b) = (s[i], s[(i + 1) % s.len()]);
                let (ax, ay, bx, by) = (a.0 * k, a.1 * k, b.0 * k, b.1 * k);
                if (ay <= y) != (by <= y) { hits.push((ax + (y - ay) / (by - ay) * (bx - ax), if by > ay { 1 } else { -1 })) }
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let row = &mut cov[line / SUB * px..][..px];
        let mut wind = 0;
        for w in hits.windows(2) {
            wind += w[0].1;
            let (x0, x1) = (w[0].0.clamp(0., px as f32), w[1].0.clamp(0., px as f32));
            if wind == 0 || x1 <= x0 { continue }
            for (x, c) in row.iter_mut().enumerate().take((x1.ceil() as usize).min(px)).skip(x0 as usize) { *c += (x1.min(x as f32 + 1.) - x0.max(x as f32)).max(0.) }
        }
    }
    cov.into_iter().map(|c| (c * 255. / SUB as f32 + 0.5).min(255.) as u8).collect()
}

// ---- the Start button ----

pub const CUSTOM: &str = "Custom";
/// The six symbols Plume always had, drawn into a square around a point.
#[allow(clippy::too_many_arguments)]
pub fn classic(cv: &mut Canvas, which: i32, q: P, w: f32, h: f32, rot: f32, s: f32, col: u32) {
    // The last choice is a picture. Windows' symbol stands in for one that is missing.
    let which = if which > 5 { 0 } else { which };
    if which < 2 {
        // Panes, turned with the click effect.
        let n = if which == 0 { 2 } else { 3 };
        let (gap, cell) = (w * 0.10, 1. / n as f32);
        for a in 0..n * n {
            let (dx, dy) = ((((a % n) as f32 + 0.5) * cell - 0.5) * w, (((a / n) as f32 + 0.5) * cell - 0.5) * h);
            let (sn, cs) = rot.sin_cos();
            let (px, py) = (q.0 + dx * cs - dy * sn, q.1 + dx * sn + dy * cs);
            let (cw, ch) = ((w * cell - gap).max(1.), (h * cell - gap).max(1.));
            cv.rrect(R::new(px - cw / 2., py - ch / 2., cw, ch), if n == 2 { 1.5 * s } else { cw * 0.35 }, col);
        }
    } else {
        let g = ["\u{EA3A}", "\u{E735}", "\u{EB52}", "\u{E7C1}"][(which as usize - 2).min(3)];
        let z = h.min(w.max(h * 0.2)) * 0.93;
        cv.text(R::new(q.0 - h.max(w) * 2., q.1 - h.max(w) * 2., h.max(w) * 4., h.max(w) * 4.), g, glyph(z.round()), col, 1, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dot(side: i32, c: u32) -> Image { Image { w: side, h: side, px: vec![c; (side * side) as usize], small: vec![] } }

    #[test]
    fn looks_survive_being_written_down() {
        for src in [Src::Own, Src::Sym("Rocket".into()), Src::Pic("0123456789abcdef".into())] {
            for (color, plate) in [(0, 1), (1, 0), (2, 2), (3, 1)] {
                let l = Look { src: src.clone(), color, ink: 0xFF123456, plate, back: 0xFFABCDEF, size: 70 };
                assert_eq!(Look::parse(&l.line()), Some(l));
            }
        }
        assert_eq!(Look::default().line(), "");
    }
    #[test]
    fn odd_looks_are_harmless() {
        for t in ["", "sym:", "sym:Nothing like it", "pic:..\\..\\secret", "pic:0123456789ABCDEF", "pic:0123456789abcdef0", "what;0;0"] { assert_eq!(Look::parse(t), None, "{t}") }
        let l = Look::parse("own;purple;zz;square;;99999").unwrap();
        assert_eq!((l.color, l.plate, l.size), (0, 0, 100));
        assert_eq!(Look::parse("own;gray;0;none;0;-5").unwrap().size, 30);
        assert!(load("..\\plume").is_none());
    }
    #[test]
    fn foreign_picture_files_are_refused() {
        let good = bytes(&dot(3, 0x80404040));
        assert_eq!(unbytes(&good).unwrap().px, vec![0x80404040; 9]);
        assert!(unbytes(&good[..good.len() - 1]).is_none());
        for side in [0u32, 4, 257, 0x7fffffff, 0xffffffff] { let mut b = good.clone(); b[4..8].copy_from_slice(&side.to_le_bytes()); assert!(unbytes(&b).is_none(), "{side}") }
        for b in [&b""[..], b"PLPC", b"PLPC\x01\0", b"\x89PNG\r\n\x1a\n"] { assert!(unbytes(b).is_none()) }
        // Colors brighter than their see-through part would spill into each other when blended.
        assert_eq!(unbytes(&bytes(&dot(1, 0x10FFFFFF))).unwrap().px, vec![0x10101010]);
        // A huge file is not read to the end.
        let p = std::env::temp_dir().join(format!("plume-huge-{}.pic", std::process::id()));
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(3 << 30).unwrap();
        drop(f);
        let t = std::time::Instant::now();
        assert!(load_at(&p).is_none() && t.elapsed().as_secs() < 2);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn clearing_away_spares_new_used_and_foreign_files() {
        let d = std::env::temp_dir().join(format!("plume-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let put = |n: &str, old: bool| { let f = std::fs::File::create(d.join(n)).unwrap(); if old { f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(900)).unwrap() } };
        let left = || { let mut v: Vec<_> = std::fs::read_dir(&d).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect(); v.sort(); v };
        for (n, old) in [("0000000000000001.pic", true), ("0000000000000002.pic", true), ("0000000000000003.pic", false), ("0000000000000004.tmp", true), ("mine.png", true)] { put(n, old) }
        clean(&d, &["0000000000000002".into()], 300);
        assert_eq!(left(), ["0000000000000002.pic", "0000000000000003.pic", "mine.png"]);
        clear(&d);
        assert_eq!(left(), ["mine.png"]);
        std::fs::remove_file(d.join("mine.png")).unwrap();
        clear(&d);
        assert!(!d.exists());
    }
    #[test]
    fn every_symbol_draws() {
        assert!(SYMBOLS.len() > 80);
        for (n, _) in SYMBOLS.iter() {
            assert!(!n.contains([';', '|', ':']));
            let im = symbol(n, 64).unwrap();
            let full = im.px.iter().filter(|p| **p >> 24 > 128).count();
            assert!((300..3300).contains(&full), "{n} covers {full}");
            // Nothing may be cut off by the square.
            let d = SYMBOLS.iter().find(|s| s.0 == *n).unwrap().1;
            assert!(outline(d).iter().flatten().all(|p| [p.0, p.1].iter().all(|v| (-0.5..=256.5).contains(v))), "{n} sticks out");
        }
    }
    #[test]
    fn shapes_fill_the_right_pixels() {
        let f = |d: &str| fill(&outline(d), 8).iter().map(|c| *c as u32).sum::<u32>() as f32 / 255. / 64.;
        assert!((f("M0,0H128V256H0Z") - 0.5).abs() < 0.01);
        // A circle from two arcs, with the switches run together.
        assert!((f("M0,128a128,128,0,11256,0a128 128 0 11-256 0z") - 0.785).abs() < 0.02);
        // A hole runs the other way around.
        assert!((f("M0,0H256V256H0ZM64,64V192H192V64Z") - 0.75).abs() < 0.01);
        for d in ["", "M", "M1", "L5,5", "Zzz", "M0,0A", "M0,0C1", "5,5", "M0,0a1,1,0,1"] { let _ = fill(&outline(d), 8); }
    }
    #[test]
    fn colors_and_backgrounds() {
        let blue = |z: i32| Some(dot(z, 0xFF0000FF));
        let mut l = Look { color: 3, ink: 0xFFFF0000, ..Look::default() };
        assert_eq!(render(&l, 16, 0, (0, 0), blue, |_| None).unwrap().px[0], 0xFFFF0000);
        l = Look { plate: 1, back: 0xFF00FF00, size: 50, ..l };
        let im = render(&l, 16, 0, (0, 0), blue, |_| None).unwrap();
        assert_eq!((im.w, im.px[0] >> 24 < 255, im.px[8 * 16 + 1], im.px[8 * 16 + 8]), (16, true, 0xFF00FF00, 0xFFFF0000));
        // The bar's gray icons stay gray unless this one was given a color of its own.
        let g = render(&Look::default(), 16, 0, (1, 0), blue, |_| None).unwrap().px[0];
        assert_eq!(g & 255, g >> 16 & 255);
        assert!(render(&Look { src: Src::Pic("0123456789abcdef".into()), ..Look::default() }, 16, 0, (0, 0), blue, |_| None).is_none());
        // Pictures smaller or larger than asked for, and odd sizes, all come out as asked.
        for side in [1, 7, 256] { for px in [-5, 1, 47, 5000] { let im = render(&Look { src: Src::Pic("0123456789abcdef".into()), ..Look::default() }, px, 0, (0, 0), blue, |_| Some(dot(side, 0xFFFFFFFF))).unwrap(); assert_eq!((im.w, im.px.len()), (px.clamp(8, 512), (px.clamp(8, 512) * px.clamp(8, 512)) as usize)) } }
    }
    #[test]
    fn start_choices_all_have_a_drawing() {
        let crate::settings::Kind::Choice(c) = crate::settings::META[K::StartIcon as usize].kind else { panic!() };
        assert_eq!(c.last(), Some(&CUSTOM));
        for n in &c[6..c.len() - 1] { assert!(symbol(n, 16).is_some(), "{n}") }
    }
}

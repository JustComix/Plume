//! Small CPU renderer: rounded rects, shadows, transformed images and GDI text on a premultiplied BGRA surface.
//! Avoiding Direct3D keeps tens of megabytes of driver state out of the process.
use crate::win::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::null_mut;

/// Premultiplied pixels. `small` holds ready-made reductions, so icons stay crisp at rest and while they grow.
#[derive(Clone)]
pub struct Image { pub w: i32, pub h: i32, pub px: Vec<u32>, pub small: Vec<Image> }

#[derive(Clone, Copy)]
pub struct Blit { pub cx: f32, pub cy: f32, pub w: f32, pub h: f32, pub rot: f32, pub alpha: f32, pub burn: f32,
    /// Not 0: only the shape of the picture, in this color.
    pub ink: u32, pub src: [f32; 4] }
impl Blit {
    pub fn at(cx: f32, cy: f32, w: f32, h: f32) -> Blit { Blit { cx, cy, w, h, rot: 0., alpha: 1., burn: 0., ink: 0, src: [0., 0., 1., 1.] } }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct R { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> R { R { x, y, w, h } }
    pub fn has(&self, x: f32, y: f32) -> bool { x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h }
    pub fn inset(&self, d: f32) -> R { R::new(self.x + d, self.y + d, self.w - 2. * d, self.h - 2. * d) }
}

pub fn with_alpha(c: u32, a: f32) -> u32 { (c & 0xffffff) | ((((c >> 24) as f32) * a.clamp(0., 1.)) as u32) << 24 }
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0., 1.);
    let f = |s: u32| { let (x, y) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32); ((x + (y - x) * t) as u32) << s };
    f(0) | f(8) | f(16) | f(24)
}
pub fn premul(c: u32, cov: f32) -> u32 {
    let a = (c >> 24) as f32 * cov;
    let k = a / 255.;
    let f = |s: u32| ((((c >> s) & 255) as f32 * k + 0.5) as u32) << s;
    (((a + 0.5) as u32) << 24) | f(16) | f(8) | f(0)
}
#[inline]
fn over(d: u32, s: u32) -> u32 {
    let ia = 255 - (s >> 24);
    if ia == 0 { return s }
    if ia == 255 && s == 0 { return d }
    let rb = (d & 0xff00ff) * ia + 0x800080;
    let rb = ((rb + ((rb >> 8) & 0xff00ff)) >> 8) & 0xff00ff;
    let ag = ((d >> 8) & 0xff00ff) * ia + 0x800080;
    let ag = (ag + ((ag >> 8) & 0xff00ff)) & 0xff00ff00;
    s.wrapping_add(rb | ag)
}
#[inline]
fn scale(p: u32, a: u32) -> u32 {
    // a is 0..=256
    (((p & 0xff00ff) * a >> 8) & 0xff00ff) | ((((p >> 8) & 0xff00ff) * a) & 0xff00ff00)
}

pub struct Canvas { pub w: i32, pub h: i32, pub dc: HDC, bmp: HBITMAP, old: HGDIOBJ, px: *mut u32, pub clip: [i32; 4] }
impl Drop for Canvas {
    fn drop(&mut self) { unsafe { SelectObject(self.dc, self.old); DeleteObject(self.bmp as _); DeleteDC(self.dc); } }
}

fn sdf(px: f32, py: f32, r: &R, rad: f32) -> f32 {
    let qx = (px - r.x - r.w / 2.).abs() - (r.w / 2. - rad);
    let qy = (py - r.y - r.h / 2.).abs() - (r.h / 2. - rad);
    (qx.max(0.).powi(2) + qy.max(0.).powi(2)).sqrt() + qx.max(qy).min(0.) - rad
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let mut p = null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut p, null_mut(), 0);
            assert!(!p.is_null(), "CreateDIBSection {w}x{h} failed");
            let old = SelectObject(dc, bmp as _);
            Canvas { w, h, dc, bmp, old, px: p as *mut u32, clip: [0, 0, w, h] }
        }
    }
    pub fn buf(&mut self) -> &mut [u32] { unsafe { std::slice::from_raw_parts_mut(self.px, (self.w * self.h) as usize) } }
    pub fn clear(&mut self, c: u32) { let p = premul(c, 1.); self.buf().fill(p) }
    pub fn set_clip(&mut self, r: Option<R>) {
        self.clip = match r {
            None => [0, 0, self.w, self.h],
            Some(r) => [(r.x as i32).max(0), (r.y as i32).max(0), ((r.x + r.w) as i32).min(self.w), ((r.y + r.h) as i32).min(self.h)],
        }
    }

    fn shade(&mut self, b: R, skip_inner: Option<R>, f: impl Fn(f32, f32) -> u32) {
        let [cx0, cy0, cx1, cy1] = self.clip;
        let (x0, x1) = ((b.x.floor() as i32).max(cx0), ((b.x + b.w).ceil() as i32).min(cx1));
        let (y0, y1) = ((b.y.floor() as i32).max(cy0), ((b.y + b.h).ceil() as i32).min(cy1));
        let w = self.w;
        let buf = self.buf();
        for y in y0..y1 {
            let fy = y as f32 + 0.5;
            let mut x = x0;
            while x < x1 {
                let fx = x as f32 + 0.5;
                if let Some(s) = skip_inner { if s.has(fx, fy) { x = ((s.x + s.w).ceil() as i32).max(x + 1); continue } }
                let i = (y * w + x) as usize;
                buf[i] = over(buf[i], f(fx, fy));
                x += 1;
            }
        }
    }

    /// Adds light inside a rounded shape. `f` gets the position and the distance to the edge: above zero is white, below is black.
    pub fn light(&mut self, r: R, rad: f32, f: impl Fn(f32, f32, f32) -> f32) {
        self.shade(r, None, |x, y| {
            let d = sdf(x, y, &r, rad);
            let cov = (0.5 - d).clamp(0., 1.);
            if cov <= 0. { return 0 }
            let l = f(x, y, d).clamp(-1., 1.);
            premul(if l > 0. { 0xFFFFFFFF } else { 0xFF000000 }, l.abs() * cov)
        });
    }

    pub fn rrect(&mut self, r: R, rad: f32, c: u32) { self.grad(r, rad, c, c, false) }

    pub fn grad(&mut self, r: R, rad: f32, c1: u32, c2: u32, horizontal: bool) {
        if r.w <= 0. || r.h <= 0. || (c1 | c2) >> 24 == 0 { return }
        let rad = rad.min(r.w / 2.).min(r.h / 2.).max(0.);
        let [cx0, cy0, cx1, cy1] = self.clip;
        let (x0, x1) = ((r.x.floor() as i32).max(cx0), ((r.x + r.w).ceil() as i32).min(cx1));
        let (y0, y1) = ((r.y.floor() as i32).max(cy0), ((r.y + r.h).ceil() as i32).min(cy1));
        // Columns between the corners have the same coverage for a whole row.
        let (m0, m1) = ((r.x + rad + 1.).ceil() as i32, (r.x + r.w - rad - 1.).floor() as i32);
        let w = self.w;
        let flat = c1 == c2;
        let solid = premul(c1, 1.);
        let buf = self.buf();
        for y in y0..y1 {
            let fy = y as f32 + 0.5;
            let row_c = if horizontal { c1 } else if flat { c1 } else { mix(c1, c2, (fy - r.y) / r.h) };
            let mid = (0.5 - sdf(r.x + r.w / 2., fy, &r, rad)).clamp(0., 1.);
            let mid_p = if flat && mid >= 1. { solid } else { premul(row_c, mid) };
            for x in x0..x1 {
                let i = (y * w + x) as usize;
                let s = if x >= m0 && x < m1 && !(horizontal && !flat) { mid_p } else {
                    let cov = (0.5 - sdf(x as f32 + 0.5, fy, &r, rad)).clamp(0., 1.);
                    if cov <= 0. { continue }
                    let c = if horizontal { mix(c1, c2, (x as f32 - r.x) / r.w) } else { row_c };
                    premul(c, cov)
                };
                buf[i] = over(buf[i], s);
            }
        }
    }

    pub fn stroke(&mut self, r: R, rad: f32, t: f32, c: u32) {
        if t <= 0. || c >> 24 == 0 || r.w <= 0. || r.h <= 0. { return }
        let rad = rad.min(r.w / 2.).min(r.h / 2.).max(0.);
        let inner = r.inset(rad.max(t) + 1.);
        let inner = (inner.w > 0. && inner.h > 0.).then_some(inner);
        // Wide bars also skip the area between the straight edges.
        let band = R::new(r.x + rad + 1., r.y + t + 1., r.w - 2. * rad - 2., r.h - 2. * t - 2.);
        let skip = if band.w > 0. && band.h > 0. { Some(band) } else { inner };
        self.shade(r, skip, |x, y| {
            let d = sdf(x, y, &r, rad);
            premul(c, (0.5 - ((d + t / 2.).abs() - t / 2.)).clamp(0., 1.))
        });
    }

    pub fn shadow(&mut self, r: R, rad: f32, size: f32, c: u32) {
        if size <= 0. || c >> 24 == 0 { return }
        let rad = rad.min(r.w / 2.).min(r.h / 2.);
        let b = r.inset(-size);
        let core = r.inset(rad * 0.3 + 1.);
        self.shade(b, (core.w > 0. && core.h > 0.).then_some(core), |x, y| {
            let d = sdf(x, y, &r, rad);
            let k = (1. - d.max(0.) / size).clamp(0., 1.);
            // Only outside the shape, so translucent bars stay clean.
            premul(c, k * k * (d + 0.5).clamp(0., 1.))
        });
    }

    pub fn glow(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, c: u32) {
        self.shade(R::new(cx - rx, cy - ry, rx * 2., ry * 2.), None, |x, y| {
            let d = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
            let k = (1. - d).max(0.);
            premul(c, k * k)
        });
    }
    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: u32) { self.rrect(R::new(cx - r, cy - r, r * 2., r * 2.), r, c) }

    /// A line with round ends.
    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), t: f32, c: u32) {
        let (dx, dy, h) = (b.0 - a.0, b.1 - a.1, t / 2.);
        let l = (dx * dx + dy * dy).max(1e-4);
        self.shade(R::new(a.0.min(b.0) - h - 1., a.1.min(b.1) - h - 1., dx.abs() + t + 2., dy.abs() + t + 2.), None, |x, y| {
            let k = (((x - a.0) * dx + (y - a.1) * dy) / l).clamp(0., 1.);
            premul(c, (h + 0.5 - ((x - a.0 - dx * k).powi(2) + (y - a.1 - dy * k).powi(2)).sqrt()).clamp(0., 1.))
        });
    }
    /// Part of a ring, clockwise from the top. `k` is the fraction drawn.
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, t: f32, k: f32, c: u32) {
        if k <= 0. { return }
        let (h, end) = (t / 2., k.min(1.) * std::f32::consts::TAU);
        let tip = (cx + r * end.sin(), cy - r * end.cos());
        self.shade(R::new(cx - r - h - 1., cy - r - h - 1., 2. * (r + h + 1.), 2. * (r + h + 1.)), None, |x, y| {
            let (dx, dy) = (x - cx, y - cy);
            let ring = ((dx * dx + dy * dy).sqrt() - r).abs();
            let cap = |p: (f32, f32)| ((x - p.0).powi(2) + (y - p.1).powi(2)).sqrt();
            let d = if k >= 1. || dx.atan2(-dy).rem_euclid(std::f32::consts::TAU) <= end { ring } else { cap((cx, cy - r)).min(cap(tip)) };
            premul(c, (h + 0.5 - d).clamp(0., 1.))
        });
    }

    pub fn image(&mut self, im: &Image, b: Blit) {
        if b.w.abs() < 0.5 || b.h.abs() < 0.5 || b.alpha <= 0.003 { return }
        let (sn, cs) = b.rot.sin_cos();
        let ex = (b.w.abs() * cs.abs() + b.h.abs() * sn.abs()) / 2. + 1.;
        let ey = (b.w.abs() * sn.abs() + b.h.abs() * cs.abs()) / 2. + 1.;
        let [cx0, cy0, cx1, cy1] = self.clip;
        let (x0, x1) = (((b.cx - ex).floor() as i32).max(cx0), ((b.cx + ex).ceil() as i32).min(cx1));
        let (y0, y1) = (((b.cy - ey).floor() as i32).max(cy0), ((b.cy + ey).ceil() as i32).min(cy1));
        if x0 >= x1 || y0 >= y1 { return }
        // Smallest copy that is still at least as large as the result.
        let full = b.src == [0., 0., 1., 1.];
        let im = if full { im.small.iter().filter(|m| m.w as f32 >= b.w.abs().max(b.h.abs()) - 0.5).min_by_key(|m| m.w).unwrap_or(im) } else { im };
        let (iw, ih) = (im.w as f32, im.h as f32);
        let (sx, sy, sw, sh) = (b.src[0] * iw, b.src[1] * ih, (b.src[2] - b.src[0]) * iw, (b.src[3] - b.src[1]) * ih);
        let al = (b.alpha.clamp(0., 1.) * 256.) as u32;
        let w = self.w;
        let row = |y: i32, line: &mut [u32]| {
            let dy = y as f32 + 0.5 - b.cy;
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - b.cx;
                let u = (dx * cs + dy * sn) / b.w + 0.5;
                let v = (-dx * sn + dy * cs) / b.h + 0.5;
                // Fade across the last pixel, so tilted or moving pictures keep smooth sides.
                let side = if full { ((0.5 - (u - 0.5).abs()) * b.w.abs() + 0.5).min((0.5 - (v - 0.5).abs()) * b.h.abs() + 0.5) } else if (0. ..1.).contains(&u) && (0. ..1.).contains(&v) { 1. } else { 0. };
                if side <= 0.004 { continue }
                let mut p = sample(im, sx + u * sw - 0.5, sy + v * sh - 0.5);
                if p == 0 { continue }
                if b.ink != 0 { p = premul(b.ink, (p >> 24) as f32 / 255.) }
                if b.burn > 0. {
                    // Fire climbs from the bottom with a ragged edge.
                    let n = noise((u * iw * 0.5) as i32, (v * ih * 0.5) as i32) * 0.08 + smooth_noise(u * 9., v * 9.) * 0.25 + smooth_noise(u * 31., v * 31.) * 0.12;
                    let e = (1. - v) * 0.55 + n - b.burn * 1.08;
                    if e < 0. { continue }
                    if e < 0.09 {
                        let k = e / 0.09;
                        p = premul(mix(0xFFFFE9A0, 0xFFE0400C, k), (p >> 24) as f32 / 255.);
                    }
                }
                let al = if side < 0.996 { (al as f32 * side) as u32 } else { al };
                line[x as usize] = over(line[x as usize], if al >= 256 { p } else { scale(p, al) });
            }
        };
        let buf = self.buf();
        let rows = &mut buf[(y0 * w) as usize..(y1 * w) as usize];
        if (x1 - x0) as i64 * (y1 - y0) as i64 > 250_000 {
            // Whole-window close effects: split the rows over a few short-lived threads.
            let n = 6;
            let chunk = ((y1 - y0 + n - 1) / n) as usize;
            std::thread::scope(|s| {
                for (ci, part) in rows.chunks_mut(chunk * w as usize).enumerate() {
                    let row = &row;
                    s.spawn(move || for (i, l) in part.chunks_mut(w as usize).enumerate() { row(y0 + (ci * chunk + i) as i32, l) });
                }
            });
        } else {
            for (i, l) in rows.chunks_mut(w as usize).enumerate() { row(y0 + i as i32, l) }
        }
    }

    /// `ax`/`ay`: 0 start, 1 center, 2 end within the box.
    pub fn text(&mut self, r: R, s: &str, f: Font, c: u32, ax: i32, ay: i32) {
        if s.is_empty() || r.w < 2. || c >> 24 == 0 { return }
        with_mask(s, f, r.w as i32, |m| {
            let x = r.x + (r.w - m.w as f32).max(0.) * ax as f32 / 2.;
            let y = r.y + (r.h - m.h as f32) * ay as f32 / 2.;
            let (x, y) = (x.round() as i32, y.round() as i32);
            let [cx0, cy0, cx1, cy1] = self.clip;
            let w = self.w;
            let buf = self.buf();
            let lut: Vec<u32> = (0..256).map(|a| premul(c, a as f32 / 255.)).collect();
            for my in 0..m.h {
                let py = y + my;
                if py < cy0 || py >= cy1 { continue }
                for mx in 0..m.w {
                    let px = x + mx;
                    if px < cx0 || px >= cx1 { continue }
                    let a = m.px[(my * m.w + mx) as usize];
                    if a > 0 { let i = (py * w + px) as usize; buf[i] = over(buf[i], lut[a as usize]) }
                }
            }
        })
    }
}

fn noise(x: i32, y: i32) -> f32 {
    let mut h = (x.wrapping_mul(374761393)).wrapping_add(y.wrapping_mul(668265263)) as u32;
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.
}
fn smooth_noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x as i32, y as i32);
    let e = |t: f32| t * t * (3. - 2. * t);
    let (fx, fy) = (e(x.fract()), e(y.fract()));
    let row = |y| noise(xi, y) * (1. - fx) + noise(xi + 1, y) * fx;
    row(yi) * (1. - fy) + row(yi + 1) * fy
}
#[inline]
fn sample(im: &Image, x: f32, y: f32) -> u32 {
    let (xf, yf) = (x.floor(), y.floor());
    let (fx, fy) = (((x - xf) * 256.) as u32, ((y - yf) * 256.) as u32);
    let g = |x: i32, y: i32| im.px[(y.clamp(0, im.h - 1) * im.w + x.clamp(0, im.w - 1)) as usize];
    let (xi, yi) = (xf as i32, yf as i32);
    // Weigh all four pixels first and round once, so colors keep their full strength.
    let w3 = (fx * fy + 128) >> 8;
    let (w1, w2) = (fx - w3, fy - w3);
    let (mut rb, mut ag) = (0x800080u32, 0x800080u32);
    for (p, w) in [(g(xi, yi), 256 - w1 - w2 - w3), (g(xi + 1, yi), w1), (g(xi, yi + 1), w2), (g(xi + 1, yi + 1), w3)] { rb += (p & 0xff00ff) * w; ag += (p >> 8 & 0xff00ff) * w }
    (rb >> 8 & 0xff00ff) | (ag & 0xff00ff00)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Font { pub size: i32, pub weight: i32, pub glyph: bool, pub face: u8 }
pub fn font(size: f32) -> Font { Font { size: size.round() as i32, weight: 400, glyph: false, face: crate::fonts::bar() } }
pub fn bold(size: f32) -> Font { Font { size: size.round() as i32, weight: 600, glyph: false, face: crate::fonts::bar() } }
pub fn glyph(size: f32) -> Font { Font { size: size.round() as i32, weight: 400, glyph: true, face: 0 } }

struct Mask { w: i32, h: i32, px: Vec<u8> }
thread_local! {
    static MASKS: RefCell<HashMap<(String, Font, i32), Mask>> = RefCell::new(HashMap::new());
    /// Most texts and most bytes to keep, and the bytes in use.
    static ROOM: std::cell::Cell<(usize, usize, usize)> = const { std::cell::Cell::new((260, 1_500_000, 0)) };
}
/// Lets a window with a lot of text, such as a file list, remember more of it.
pub fn text_room(count: usize, bytes: usize) { ROOM.set((count, bytes, ROOM.get().2)) }

fn with_mask<T>(s: &str, f: Font, max_w: i32, g: impl FnOnce(&Mask) -> T) -> T {
    MASKS.with(|m| {
        let mut m = m.borrow_mut();
        let key = (s.to_string(), f, max_w);
        if !m.contains_key(&key) {
            // Large clock digits are big, so the cache is limited by size as well as count.
            let (most, room, mut used) = ROOM.get();
            if m.len() > most || used > room { m.clear(); used = 0 }
            let k = render_mask(s, f, max_w);
            ROOM.set((most, room, used + k.px.len()));
            m.insert(key.clone(), k);
        }
        g(&m[&key])
    })
}
pub fn text_w(s: &str, f: Font) -> f32 { with_mask(s, f, 4000, |m| m.w as f32) }
pub fn drop_text_cache() { MASKS.with(|m| { let mut m = m.borrow_mut(); m.clear(); m.shrink_to_fit(); let r = ROOM.get(); ROOM.set((r.0, r.1, 0)) }) }

fn render_mask(s: &str, f: Font, max_w: i32) -> Mask {
    if s.is_empty() { return Mask { w: 0, h: 0, px: vec![] } }
    unsafe {
        let face = wide(if f.glyph { "Segoe Fluent Icons" } else if f.face > 0 { crate::fonts::family(f.face) } else if f.weight > 500 { "Segoe UI Semibold" } else { "Segoe UI" });
        let fnt = CreateFontW(-f.size, 0, 0, 0, f.weight, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, ANTIALIASED_QUALITY as u32, 0, face.as_ptr());
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, fnt as _);
        let mut t: Vec<u16> = s.encode_utf16().collect();
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let fl = DT_SINGLELINE | DT_NOPREFIX;
        DrawTextW(dc, t.as_mut_ptr(), t.len() as i32, &mut r, fl | DT_CALCRECT);
        let (w, h) = (r.right.min(max_w).max(1), r.bottom.max(1));
        let mut cv = Canvas::new(w, h);
        let old2 = SelectObject(cv.dc, fnt as _);
        SetTextColor(cv.dc, 0xffffff);
        SetBkMode(cv.dc, TRANSPARENT as _);
        let mut r2 = RECT { left: 0, top: 0, right: w, bottom: h };
        DrawTextW(cv.dc, t.as_mut_ptr(), t.len() as i32, &mut r2, fl | if r.right > w { DT_END_ELLIPSIS } else { DT_NOCLIP });
        GdiFlush();
        let px = cv.buf().iter().map(|p| (p >> 8) as u8).collect();
        SelectObject(cv.dc, old2);
        SelectObject(dc, old);
        DeleteDC(dc);
        DeleteObject(fnt as _);
        Mask { w, h, px }
    }
}

impl Image {
    pub fn from_hbitmap(b: HBITMAP) -> Option<Image> {
        unsafe {
            let mut bm: BITMAP = std::mem::zeroed();
            if GetObjectW(b as _, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut _ as _) == 0 { return None }
            let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
            if w <= 0 || h <= 0 || w > 8192 || h > 8192 { return None }
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let mut px = vec![0u32; (w * h) as usize];
            let dc = CreateCompatibleDC(null_mut());
            let ok = GetDIBits(dc, b, 0, h as u32, px.as_mut_ptr() as _, &mut bi, DIB_RGB_COLORS);
            DeleteDC(dc);
            if ok == 0 { return None }
            if px.iter().all(|p| p >> 24 == 0) { px.iter_mut().for_each(|p| *p |= 0xff000000) }
            // The shell hands out plain colors beside their alpha. Blending needs them multiplied together.
            else { px.iter_mut().for_each(|p| *p = premul(*p, 1.)) }
            Some(Image { w, h, px, small: vec![] })
        }
    }
    pub fn from_hicon(ic: HICON, size: i32) -> Option<Image> {
        if ic.is_null() { return None }
        unsafe {
            // Draw at the icon's own size and reduce afterwards. Letting GDI resize it leaves rough edges.
            let want = size;
            let mut inf: ICONINFO = std::mem::zeroed();
            let mut size = want;
            if GetIconInfo(ic, &mut inf) != 0 {
                let mut bm: BITMAP = std::mem::zeroed();
                if GetObjectW(inf.hbmMask as _, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut _ as _) != 0 && (8..=256).contains(&bm.bmWidth) { size = bm.bmWidth }
                DeleteObject(inf.hbmMask as _);
                if !inf.hbmColor.is_null() { DeleteObject(inf.hbmColor as _); }
            }
            let mut a = Canvas::new(size, size);
            if DrawIconEx(a.dc, 0, 0, ic, size, size, 0, null_mut(), DI_NORMAL) == 0 { return None }
            GdiFlush();
            let mut px = a.buf().to_vec();
            if px.iter().all(|p| p >> 24 == 0) {
                // Old icon without alpha: compare against a white background to recover the mask.
                let mut b = Canvas::new(size, size);
                b.buf().fill(0xffffff);
                DrawIconEx(b.dc, 0, 0, ic, size, size, 0, null_mut(), DI_NORMAL);
                GdiFlush();
                for (p, q) in px.iter_mut().zip(b.buf().iter()) { *p = if (*p & 0xffffff) == (*q & 0xffffff) { *p | 0xff000000 } else { 0 } }
            } else {
                for p in px.iter_mut() { let a = *p >> 24; let f = |s: u32| ((*p >> s) & 255).min(a) << s; *p = a << 24 | f(16) | f(8) | f(0) }
            }
            Some(Image { w: size, h: size, px, small: vec![] }.shrink(want))
        }
    }
    /// True when the artwork uses most of its square.
    pub fn fills(&self) -> bool {
        let (mut x0, mut x1, mut y0, mut y1) = (self.w, 0, self.h, 0);
        for (i, _) in self.px.iter().enumerate().filter(|p| p.1 >> 24 > 16) { let (x, y) = (i as i32 % self.w, i as i32 / self.w); x0 = x0.min(x); x1 = x1.max(x + 1); y0 = y0.min(y); y1 = y1.max(y + 1) }
        (x1 - x0).max(y1 - y0) as f32 > self.w as f32 * 0.6
    }
    /// Reduces to `size` wide by averaging every source pixel under each result pixel. Never enlarges.
    pub fn shrink(self, size: i32) -> Image {
        if size >= self.w || size < 1 { return self }
        let (w, h) = (size, (self.h * size / self.w).max(1));
        let (kx, ky) = (self.w as f32 / w as f32, self.h as f32 / h as f32);
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            let (y0, y1) = (y as f32 * ky, (y + 1) as f32 * ky);
            for x in 0..w {
                let (x0, x1) = (x as f32 * kx, (x + 1) as f32 * kx);
                let (mut c, mut n) = ([0f32; 4], 0f32);
                for sy in y0 as i32..(y1.ceil() as i32).min(self.h) {
                    let wy = y1.min(sy as f32 + 1.) - y0.max(sy as f32);
                    for sx in x0 as i32..(x1.ceil() as i32).min(self.w) {
                        let k = wy * (x1.min(sx as f32 + 1.) - x0.max(sx as f32));
                        let p = self.px[(sy * self.w + sx) as usize];
                        for (i, v) in c.iter_mut().enumerate() { *v += (p >> (i * 8) & 255) as f32 * k }
                        n += k;
                    }
                }
                px.push((0..4).fold(0, |a, i| a | ((c[i] / n + 0.5) as u32).min(255) << (i * 8)));
            }
        }
        Image { w, h, px, small: vec![] }
    }
    /// Prepares exact copies for the given widths.
    pub fn with_sizes(mut self, sizes: &[i32]) -> Image {
        self.small = sizes.iter().filter(|s| **s < self.w).map(|s| Image { w: self.w, h: self.h, px: self.px.clone(), small: vec![] }.shrink(*s)).collect();
        self
    }
    pub fn recolor(&mut self, mode: i32, tint: u32) {
        if mode == 0 { return }
        for s in &mut self.small { s.recolor(mode, tint) }
        for p in &mut self.px {
            let l = (((*p >> 16) & 255) * 54 + ((*p >> 8) & 255) * 183 + (*p & 255) * 19) >> 8;
            let f = |s: u32| if mode == 1 { l << s } else { (l * ((tint >> s) & 255) / 255) << s };
            *p = (*p & 0xff000000) | f(16) | f(8) | f(0);
        }
    }
    /// The most colorful average of the icon, for matching indicators.
    pub fn accent(&self) -> u32 {
        let (mut r, mut g, mut b, mut n) = (0f32, 0f32, 0f32, 0.01f32);
        for p in self.px.iter().step_by(3) {
            if p >> 24 < 128 { continue }
            let c = [(p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32];
            let k = c.iter().cloned().fold(0., f32::max) - c.iter().cloned().fold(255., f32::min) + 1.;
            r += c[0] * k; g += c[1] * k; b += c[2] * k; n += k;
        }
        let m = (r.max(g).max(b) / n).max(1.);
        let k = (230. / m).min(3.);
        let f = |v: f32| ((v / n * k).min(255.)) as u32;
        0xff000000 | f(r) << 16 | f(g) << 8 | f(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn soft_icon_edges_blend_without_a_bright_rim() {
        // White at 25% over black must give a quarter grey, at every size and position.
        let px: Vec<u32> = (0..64 * 64).map(|_| premul(0x40FFFFFF, 1.)).collect();
        let im = Image { w: 64, h: 64, px, small: vec![] }.with_sizes(&[38]);
        assert_eq!(im.small[0].w, 38);
        for (w, at) in [(64., 40.), (38., 40.), (47.3, 40.4)] {
            let mut c = Canvas::new(80, 80);
            c.clear(0xFF000000);
            c.image(&im, Blit::at(at, at, w, w));
            assert_eq!(c.buf()[40 * 80 + 40] & 255, 0x40);
            assert!(c.buf().iter().all(|p| p & 255 <= 0x41));
        }
    }
    #[test]
    fn icons_at_rest_are_copied_exactly() {
        let px: Vec<u32> = (0..32 * 32u32).map(|i| 0xFF000000 | i * 2654435 & 0xFFFFFF).collect();
        let im = Image { w: 32, h: 32, px: px.clone(), small: vec![] };
        let mut c = Canvas::new(40, 40);
        c.image(&im, Blit::at(20., 20., 32., 32.));
        for y in 0..32 { for x in 0..32 { assert_eq!(c.buf()[(y + 4) * 40 + x + 4], px[y * 32 + x]) } }
    }
}

//! Window minimize, restore and close animations.
//! Minimize uses live DWM thumbnails: the compositor scales strips of the window on the GPU, so it costs Plume almost no memory.
//! Close needs a snapshot because the window is gone. It exists only while the animation runs.
use crate::anim::{in_out, out_cubic};
use crate::canvas::{Blit, Canvas, Image};
use crate::stage::Stage;
use crate::win::*;
use std::sync::Mutex;
use windows_sys::Win32::Storage::Xps::PrintWindow;

#[derive(Clone, Copy, Debug)]
pub struct Rf { pub l: f32, pub t: f32, pub r: f32, pub b: f32 }
impl From<RECT> for Rf { fn from(r: RECT) -> Rf { Rf { l: r.left as f32, t: r.top as f32, r: r.right as f32, b: r.bottom as f32 } } }
fn lerp(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }

/// Windows with a running minimize or restore animation, and whether each one is on its way back.
static ACTIVE: Mutex<Vec<(H, bool)>> = Mutex::new(vec![]);
pub fn active(h: H) -> Option<bool> { ACTIVE.lock().unwrap().iter().find(|a| a.0 == h).map(|a| a.1) }
/// Turns a running animation around from wherever it is.
pub fn aim(h: H, open: bool) { if let Some(a) = ACTIVE.lock().unwrap().iter_mut().find(|a| a.0 == h) { a.1 = open } }

/// What to animate. `to` is the app's icon, and the picture slides in underneath `bar`.
#[derive(Clone, Copy)]
pub struct Job { pub target: H, pub kind: i32, pub from: RECT, pub to: RECT, pub vertical: bool, pub min_s: f32, pub open_s: f32, pub bar: H }

/// Runs on its own thread in step with the screen, so nothing else Plume does can make it stutter.
/// `hide` minimizes the real window once the animation covers it.
pub fn play(j: Job, open: bool, hide: bool) {
    {
        let mut a = ACTIVE.lock().unwrap();
        if let Some(a) = a.iter_mut().find(|a| a.0 == j.target) { a.1 = open; return }
        a.push((j.target, open));
    }
    std::thread::spawn(move || {
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL); }
        let ok = Ghost::new(j, open).map(|g| g.run(hide)).is_some();
        if !ok { if open { crate::wins::activate(j.target) } else if hide { unsafe { ShowWindowAsync(j.target as _, SW_MINIMIZE); } } }
        ACTIVE.lock().unwrap().retain(|a| a.0 != j.target);
    });
}

struct Ghost { h: H, stage: Option<Stage>, thumbs: Vec<isize>, shown: Vec<bool>, size: (f32, f32), kind: i32, from: Rf, to: Rf, vertical: bool, org: (i32, i32), t: f32, job: Job }

/// Where a minimized window was on screen.
pub fn normal_rect(h: H) -> RECT {
    unsafe {
        let mut p: WINDOWPLACEMENT = std::mem::zeroed();
        p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        GetWindowPlacement(h as _, &mut p);
        let (mon, work, s) = work_area_of_rect(&p.rcNormalPosition);
        if IsZoomed(h as _) != 0 || p.flags & WPF_RESTORETOMAXIMIZED != 0 { return work }
        // Placement is in workspace coordinates and includes the invisible resize border.
        let (ox, oy, b) = (work.left - mon.left, work.top - mon.top, (7. * s) as i32);
        let r = p.rcNormalPosition;
        RECT { left: r.left + ox + b, top: r.top + oy, right: r.right + ox - b, bottom: r.bottom + oy - b }
    }
}
fn work_area_of_rect(r: &RECT) -> (RECT, RECT, f32) { unsafe { mon_info(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST)) } }

/// Strips available to the genie. Each one is a trapezoid, so this many already make smooth curves.
const STRIPS: usize = 72;

impl Ghost {
    fn new(j: Job, open: bool) -> Option<Ghost> {
        let (fr, to) = (j.from, j.to);
        if fr.right - fr.left < 20 || fr.bottom - fr.top < 20 { return None }
        let (l, t) = (fr.left.min(to.left), fr.top.min(to.top));
        let (r, b) = (fr.right.max(to.right), fr.bottom.max(to.bottom));
        let extra = if j.kind == 4 { 200 } else { 0 };
        let h = create("PlumeGhost", "", WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT, WS_POPUP, [l, t, r - l, b - t + extra]);
        let mut g = Ghost { h, stage: None, thumbs: vec![], shown: vec![], size: (0., 0.), kind: j.kind, from: fr.into(), to: to.into(), vertical: j.vertical, org: (l, t), t: open as i32 as f32, job: j };
        // The genie needs far more strips than ordinary thumbnails can keep up with.
        if j.kind == 1 { g.stage = Stage::new(h, j.target, (fr.right - fr.left) as f32, (fr.bottom - fr.top) as f32) }
        // One strip is enough to cover the window. Get that on screen first, so there is no gap.
        if g.stage.is_none() { g.add(1); if g.thumbs.is_empty() || g.size.0 < 4. || g.size.1 < 4. { return None } }
        if !open { if g.stage.is_some() { g.place(); g.commit() } else { g.set(0, [0., 0., 1., 1.], g.from, 1.) } }
        unsafe {
            SetWindowPos(h as _, if j.bar != 0 { j.bar as _ } else { HWND_TOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        match (&mut g.stage, j.kind) { (Some(s), _) => s.add(STRIPS), (_, 1) => g.add(40), (_, 5) => g.add(14), _ => {} }
        Some(g)
    }
    fn add(&mut self, upto: usize) {
        unsafe {
            while self.thumbs.len() < upto {
                let (mut id, mut sz) = (0isize, SIZE { cx: 0, cy: 0 });
                if DwmRegisterThumbnail(self.h as _, self.job.target as _, &mut id) < 0 { break }
                if self.thumbs.is_empty() { DwmQueryThumbnailSourceSize(id, &mut sz); self.size = (sz.cx as f32, sz.cy as f32) }
                self.thumbs.push(id);
                self.shown.push(false);
            }
        }
    }

    fn run(mut self, hide: bool) {
        use std::time::{Duration, Instant};
        if hide { unsafe { DwmFlush(); ShowWindowAsync(self.job.target as _, SW_MINIMIZE); } }
        let mut last = Instant::now();
        let mut log: Vec<(f32, f32)> = vec![];
        loop {
            unsafe {
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 { DispatchMessageW(&m); }
            }
            let open = active(self.job.target).unwrap_or(false);
            let dt = last.elapsed().as_secs_f32();
            last = Instant::now();
            // A late frame may not turn into a visible jump.
            let step = dt.min(0.034) / if open { self.job.open_s } else { self.job.min_s }.max(0.05);
            self.t = (self.t + if open { -step } else { step }).clamp(0., 1.);
            self.place();
            self.commit();
            if cfg!(feature = "test-input") { log.push((dt, last.elapsed().as_secs_f32())) }
            // Wait for the next refresh of the screen.
            if unsafe { DwmFlush() } < 0 { std::thread::sleep(Duration::from_millis(5)) }
            if self.t >= 1. && !open { break }
            if self.t <= 0. && open {
                // Keep the last frame up while the real window paints underneath.
                crate::wins::activate(self.job.target);
                let t0 = Instant::now();
                while unsafe { IsIconic(self.job.target as _) } != 0 && t0.elapsed().as_millis() < 400 { std::thread::sleep(Duration::from_millis(4)) }
                std::thread::sleep(Duration::from_millis(80));
                break;
            }
        }
        if cfg!(feature = "test-input") && log.len() > 4 {
            let mut d: Vec<f32> = log[2..].iter().map(|l| l.0 * 1000.).collect();
            d.sort_by(f32::total_cmp);
            crate::win::log(&format!("ghost: {} frames, median {:.1} ms, 95% {:.1} ms, worst {:.1} ms, slowest update {:.1} ms", log.len(), d[d.len() / 2], d[d.len() * 95 / 100], d[d.len() - 1], log.iter().map(|l| l.1).fold(0., f32::max) * 1000.));
        }
    }

    fn commit(&self) { if let Some(s) = &self.stage { s.commit() } }
    fn set(&mut self, i: usize, src: [f32; 4], d: Rf, op: f32) {
        let (ox, oy) = self.org;
        let (w, h) = self.size;
        let dst = RECT { left: d.l.round() as i32 - ox, top: d.t.round() as i32 - oy, right: d.r.round() as i32 - ox, bottom: d.b.round() as i32 - oy };
        let on = dst.right > dst.left && dst.bottom > dst.top && op > 0.;
        if !on && !self.shown[i] { return }
        self.shown[i] = on;
        let mut p: DWM_THUMBNAIL_PROPERTIES = unsafe { std::mem::zeroed() };
        p.dwFlags = DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE;
        p.rcDestination = dst;
        let (l, t) = ((src[0] * w).round() as i32, (src[1] * h).round() as i32);
        p.rcSource = RECT { left: l, top: t, right: ((src[2] * w).round() as i32).max(l + 1), bottom: ((src[3] * h).round() as i32).max(t + 1) };
        p.opacity = (op.clamp(0., 1.) * 255.) as u8;
        p.fVisible = on as i32;
        unsafe { DwmUpdateThumbnailProperties(self.thumbs[i], &p); }
    }

    fn place(&mut self) {
        let t = self.t;
        let (f, to, n) = (self.from, self.to, self.thumbs.len());
        let full = [0., 0., 1., 1.];
        match self.kind {
            1 => {
                let n = self.stage.as_ref().map_or(n, |s| s.len());
                let v = genie(f, to, self.vertical, t, n);
                if let Some(s) = &mut self.stage {
                    let o = (self.org.0 as f32, self.org.1 as f32);
                    for i in 0..n { s.set(i, v.get(i).map(|q| (q, o))) }
                } else { for i in 0..n { match v.get(i).map(|q| q.flat()) { Some((src, d)) => self.set(i, src, d, 1.), None => self.set(i, full, f, 0.) } } }
            }
            3 => {
                // Collapse to a bright line, then to a point.
                let (v, h) = (1. - in_out((t / 0.65).min(1.)), 1. - in_out(((t - 0.55) / 0.45).clamp(0., 1.)));
                let (cx, cy, hw, hh) = ((f.l + f.r) / 2., (f.t + f.b) / 2., (f.r - f.l) / 2. * h, ((f.b - f.t) / 2. * v).max(1.5));
                self.set(0, full, Rf { l: cx - hw, t: cy - hh, r: cx + hw, b: cy + hh }, if t >= 0.99 { 0. } else { 1. });
            }
            4 => { let d = t * t * 200.; self.set(0, full, Rf { t: f.t + d, b: f.b + d, ..f }, 1. - t) }
            5 => for i in 0..n {
                let (a, b) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
                let k = 1. - out_cubic(((t * 1.6) - a * 0.6).clamp(0., 1.));
                let (y0, y1) = (lerp(f.t, f.b, a), lerp(f.t, f.b, b));
                let (m, hh) = ((y0 + y1) / 2., (y1 - y0) / 2. * k);
                self.set(i, [0., a, 1., b], Rf { l: f.l, r: f.r, t: m - hh, b: m + hh }, 1.);
            },
            _ => { let k = smooth(t); self.set(0, full, Rf { l: lerp(f.l, to.l, k), t: lerp(f.t, to.t, k), r: lerp(f.r, to.r, k), b: lerp(f.b, to.b, k) }, 1. - k * k * 0.9) }
        }
    }
}
impl Drop for Ghost {
    fn drop(&mut self) { self.stage = None; unsafe { for t in &self.thumbs { DwmUnregisterThumbnail(*t); } DestroyWindow(self.h as _); } }
}

fn smooth(t: f32) -> f32 { let t = t.clamp(0., 1.); t * t * (3. - 2. * t) }

/// The genie at time `t`, as strips of the window. First the near edge reaches for the icon while the sides
/// bend towards it, then the rest of the window is drawn down that funnel.
fn genie(f: Rf, to: Rf, vertical: bool, t: f32, max: usize) -> Vec<Slat> {
    // Work with the bar "below"; flip or transpose for the other edges.
    let flip = |r: Rf| Rf { l: r.t, t: r.l, r: r.b, b: r.r };
    let (f2, to2) = if vertical { (flip(f), flip(to)) } else { (f, to) };
    let mid = (to2.t + to2.b) / 2.;
    let up = mid < (f2.t + f2.b) / 2.;
    let (top, dir) = if up { (f2.b, -1.) } else { (f2.t, 1.) };
    let h = f2.b - f2.t;
    let len = ((mid - top) * dir).max(h * 0.2);
    let bend = smooth(t / 0.5);
    let near = lerp(h, len, smooth(t / 0.55));
    // Starts gently and is still moving when it disappears into the icon.
    let u = ((t - 0.12) / 0.88).max(0.);
    let far = (u * u * (1.6 - 0.6 * u) * len).min(near);
    let row = |a: f32| {
        let p = lerp(far, near, a);
        let k = smooth(p / len) * bend;
        (p, lerp(f2.l, to2.l, k), lerp(f2.r, to2.r, k))
    };
    // Spend strips where the sides bend.
    const N: usize = 256;
    let (mut cost, mut sum, mut q) = (vec![0f32], 0f32, row(0.));
    for i in 1..=N {
        let r = row(i as f32 / N as f32);
        sum += (r.1 - q.1).abs().max((r.2 - q.2).abs()) / 12. + (r.0 - q.0).abs() / 24.;
        cost.push(sum);
        q = r;
    }
    let n = (sum.ceil() as usize).clamp(1, max.max(1));
    let src = |a: f32| if up { 1. - a } else { a };
    let mut i = 0usize;
    let mut edge = |s: usize| {
        if s == 0 || s == n { return s as f32 / n as f32 }
        let want = sum * s as f32 / n as f32;
        while i < N - 1 && cost[i + 1] < want { i += 1 }
        (i as f32 + ((want - cost[i]) / (cost[i + 1] - cost[i]).max(1e-6)).clamp(0., 1.)) / N as f32
    };
    let es: Vec<f32> = (0..=n).map(&mut edge).collect();
    es.windows(2).filter(|e| e[1] > e[0]).map(|e| {
        let (a, b) = (row(e[0]), row(e[1]));
        Slat { s0: src(e[0]), s1: src(e[1]), p0: top + dir * a.0, p1: top + dir * b.0, l0: a.1, r0: a.2, l1: b.1, r1: b.2, vertical }
    }).collect()
}

/// A slice of the window between two lines across it: where the lines are in the picture (0..1), how deep on screen,
/// and where they start and end along the bar.
#[derive(Clone, Copy, Debug)]
pub struct Slat { pub s0: f32, pub s1: f32, pub p0: f32, pub p1: f32, pub l0: f32, pub r0: f32, pub l1: f32, pub r1: f32, pub vertical: bool }
impl Slat {
    /// The nearest plain rectangle, for ordinary thumbnails.
    fn flat(&self) -> ([f32; 4], Rf) {
        let (l, r, t, b) = ((self.l0 + self.l1) / 2., (self.r0 + self.r1) / 2., self.p0.min(self.p1), self.p0.max(self.p1));
        let (s, e) = (self.s0.min(self.s1), self.s0.max(self.s1));
        if self.vertical { ([s, 0., e, 1.], Rf { l: t, t: l, r: b, b: r }) } else { ([0., s, 1., e], Rf { l, t, r, b }) }
    }
}

pub struct CloseGhost { pub src: H, layer: Layer, img: Image, kind: i32, t: f32, pub armed: bool, wait: f32 }
impl CloseGhost {
    /// Snapshots the window and parks the copy right behind it, ready for when it really closes.
    pub fn new(src: H, kind: i32) -> Option<CloseGhost> {
        unsafe {
            if IsIconic(src as _) != 0 { return None }
            let wr = win_rect(src);
            let mut fr = wr;
            DwmGetWindowAttribute(src as _, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut fr as *mut _ as _, 16);
            let (w, h) = (fr.right - fr.left, fr.bottom - fr.top);
            if w < 20 || h < 20 || w as i64 * h as i64 > 40_000_000 { return None }
            let mut img = Image { w, h, px: Vec::with_capacity((w * h) as usize), small: vec![] };
            {
                let mut cv = Canvas::new(wr.right - wr.left, wr.bottom - wr.top);
                if PrintWindow(src as _, cv.dc, 2) == 0 { return None }
                GdiFlush();
                let (ox, oy, cw, ch) = ((fr.left - wr.left).max(0), (fr.top - wr.top).max(0), cv.w, cv.h);
                let b = cv.buf();
                for y in 0..h { for x in 0..w { img.px.push(b[((y + oy).min(ch - 1) * cw + (x + ox).min(cw - 1)) as usize] | 0xff000000) } }
            }
            let layer = Layer::new("PlumeGhost", WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, fr.left, fr.top, w, h);
            let mut g = CloseGhost { src, layer, img, kind, t: 0., armed: false, wait: 0. };
            g.draw();
            SetWindowPos(g.layer.h as _, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            SetWindowPos(g.layer.h as _, src as _, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            Some(g)
        }
    }
    fn draw(&mut self) {
        let (w, h, t) = (self.img.w as f32, self.img.h as f32, self.t);
        let c = &mut self.layer.cv;
        c.clear(0);
        let mut b = Blit::at(w / 2., h / 2., w, h);
        match self.kind {
            2 => b.burn = t,
            3 => {
                let (nx, ny) = (12, 8);
                for i in 0..nx * ny {
                    let (gx, gy) = ((i % nx) as f32, (i / nx) as f32);
                    let r = ((i * 7919) % 97) as f32 / 97. - 0.5;
                    let (cw, ch) = (w / nx as f32, h / ny as f32);
                    let (dx, dy) = ((gx + 0.5) / nx as f32 - 0.5, (gy + 0.5) / ny as f32 - 0.5);
                    let mut p = Blit::at((gx + 0.5) * cw + dx * w * 0.5 * t, (gy + 0.5) * ch + dy * h * 0.3 * t + h * 0.5 * t * t, cw * (1. - t * 0.5), ch * (1. - t * 0.5));
                    p.rot = r * 4. * t;
                    p.alpha = 1. - t * t;
                    p.src = [gx / nx as f32, gy / ny as f32, (gx + 1.) / nx as f32, (gy + 1.) / ny as f32];
                    c.image(&self.img, p);
                }
                return;
            }
            4 => { b.h = (h * (1. - in_out((t / 0.65).min(1.)))).max(3.); b.w = w * (1. - in_out(((t - 0.55) / 0.45).clamp(0., 1.))) }
            5 => { b.cy += h * 0.9 * t * t; b.rot = 0.25 * t * t; b.alpha = 1. - t * t }
            _ => { let k = 1. - 0.3 * t; b.w *= k; b.h *= k; b.alpha = 1. - t }
        }
        c.image(&self.img, b);
    }
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.armed {
            // An app may ask to save first. Stop waiting after a while, or if the snapshot would go stale.
            self.wait += dt;
            return self.wait < 4.;
        }
        self.t += dt / if self.kind == 2 { 0.75 } else { 0.4 };
        if self.t >= 1. { return false }
        self.draw();
        self.layer.present(0, 0, 1.);
        true
    }
    pub fn arm(&mut self) { self.armed = true; self.layer.present(0, 0, 1.) }
    pub fn first_frame(&self) { self.layer.present(0, 0, 1.) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn genie_is_seamless_and_moves_smoothly() {
        let f = Rf { l: 100., t: 100., r: 1900., b: 1100. };
        for (to, v) in [(Rf { l: 1200., t: 1390., r: 1231., b: 1421. }, false), (Rf { l: 500., t: 0., r: 540., b: 40. }, false), (Rf { l: 0., t: 300., r: 40., b: 340. }, true), (Rf { l: 2500., t: 300., r: 2540., b: 340. }, true)] {
            let span = |g: &[Slat]| g.iter().fold((f32::MAX, f32::MIN), |a, q| (a.0.min(q.p0).min(q.p1), a.1.max(q.p0).max(q.p1)));
            let mut last: Option<(f32, f32)> = None;
            for i in 0..=120 {
                let g = genie(f, to, v, i as f32 / 120., STRIPS);
                assert!(!g.is_empty() && g.len() <= STRIPS);
                // Every slat begins exactly where its neighbor ends, in the picture and on screen.
                for w in g.windows(2) { let (a, b) = (&w[0], &w[1]); assert_eq!((a.s1, a.p1, a.l1, a.r1), (b.s0, b.p0, b.l0, b.r0), "gap at {i}") }
                let s = span(&g);
                if let Some(l) = last { assert!((l.0 - s.0).abs() < 60. && (l.1 - s.1).abs() < 60., "jump at {i}: {l:?} {s:?}") }
                last = Some(s);
            }
            let g = genie(f, to, v, 0., STRIPS);
            assert!(g.iter().all(|q| if v { (q.l0, q.r1) == (f.t, f.b) } else { (q.l0, q.r1) == (f.l, f.r) }));
            assert_eq!(span(&g), if v { (f.l, f.r) } else { (f.t, f.b) });
            // The tail is as narrow as the icon when it arrives.
            let d = genie(f, to, v, 0.98, STRIPS)[0];
            assert!(d.r0 - d.l0 < 90., "{d:?}");
        }
    }
}

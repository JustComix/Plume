//! Draws one live window as many warped strips. DirectComposition takes every change of a frame in one batch, which is far
//! faster than moving that many thumbnails one by one.
use crate::ghost::Slat;
use crate::win::*;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectComposition::*;
use windows_numerics::Matrix4x4;

struct Strip { v: IDCompositionVisual3, id: isize, on: bool }
pub struct Stage { dev: IDCompositionDesktopDevice, _target: IDCompositionTarget, root: IDCompositionVisual2, strips: Vec<Strip>, h: H, src: H, make: Make, w: f32, ht: f32 }
/// Gives a window thumbnail as a visual. Windows uses it for its own task view. It has no name, only number 147,
/// so a failure here makes the caller fall back to ordinary thumbnails.
type Make = unsafe extern "system" fn(HWND, HWND, u32, *const DWM_THUMBNAIL_PROPERTIES, *mut core::ffi::c_void, *mut *mut core::ffi::c_void, *mut isize) -> i32;

impl Stage {
    /// `w` and `ht` are the size at which the window is shown unwarped.
    pub fn new(h: H, src: H, w: f32, ht: f32) -> Option<Stage> {
        unsafe {
            let f = GetProcAddress(GetModuleHandleW(wide("dwmapi.dll").as_ptr()), 147 as _)?;
            let make: Make = std::mem::transmute(f);
            let dev: IDCompositionDesktopDevice = DCompositionCreateDevice3(None).ok()?;
            let target = dev.CreateTargetForHwnd(windows::Win32::Foundation::HWND(h as _), true).ok()?;
            let root = dev.CreateVisual().ok()?;
            target.SetRoot(&root).ok()?;
            let mut s = Stage { dev, _target: target, root, strips: vec![], h, src, make, w, ht };
            s.add(1);
            (!s.strips.is_empty()).then_some(s)
        }
    }
    pub fn add(&mut self, upto: usize) {
        while self.strips.len() < upto { match self.strip() { Some(s) => self.strips.push(s), None => break } }
    }
    fn strip(&self) -> Option<Strip> {
        unsafe {
            let mut p: DWM_THUMBNAIL_PROPERTIES = std::mem::zeroed();
            p.dwFlags = DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY;
            p.rcDestination = RECT { left: 0, top: 0, right: self.w as i32, bottom: self.ht as i32 };
            p.opacity = 255;
            p.fVisible = 1;
            let (mut raw, mut id) = (std::ptr::null_mut(), 0isize);
            if (self.make)(self.h as _, self.src as _, 2, &p, self.dev.as_raw(), &mut raw, &mut id) < 0 || raw.is_null() { return None }
            let thumb = IDCompositionVisual::from_raw(raw);
            let v = self.dev.CreateVisual().ok()?.cast::<IDCompositionVisual3>().ok()?;
            v.SetBorderMode(DCOMPOSITION_BORDER_MODE_HARD).ok()?;
            v.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR).ok()?;
            v.AddVisual(&thumb, true, None).ok()?;
            Some(Strip { v, id, on: false })
        }
    }
    pub fn len(&self) -> usize { self.strips.len() }
    /// Shows a slat of the window as a trapezoid, so neighbors share their edges exactly. None hides it.
    pub fn set(&mut self, i: usize, q: Option<(&Slat, (f32, f32))>) {
        let s = &mut self.strips[i];
        unsafe {
            if let Some((q, (ox, oy))) = q {
                // `u` runs along the bar and `v` towards it. The source is a plain rectangle in both.
                let (along, deep) = if q.vertical { (self.ht, self.w) } else { (self.w, self.ht) };
                let (ou, ov) = if q.vertical { (oy, ox) } else { (ox, oy) };
                let (c0, c1) = (q.s0 * deep, q.s1 * deep);
                let (l0, l1, p0, p1) = (q.l0 - ou, q.l1 - ou, q.p0 - ov, q.p1 - ov);
                let (w0, w1, h) = ((q.r0 - q.l0).max(0.5), (q.r1 - q.l1).max(0.5), c1 - c0);
                let k = w0 / w1;
                let (a, c, d) = (w0 / along, (k * l1 - l0) / h, (k * p1 - p0) / h);
                let g = (k - 1.) / h;
                // u' = (a u + c v + l0) / z, v' = (d v + p0) / z, z = 1 + g v, with v counted from c0.
                let (eu, ev, ez) = (l0 - c * c0, p0 - d * c0, 1. - g * c0);
                let mut r = Matrix4x4::default();
                r.M33 = 1.; r.M44 = ez;
                if q.vertical { r.M22 = a; r.M12 = c; r.M11 = d; r.M14 = g; r.M42 = eu; r.M41 = ev }
                else { r.M11 = a; r.M21 = c; r.M22 = d; r.M24 = g; r.M41 = eu; r.M42 = ev }
                let (lo, hi) = (c0.min(c1), c0.max(c1));
                let clip = if q.vertical { D2D_RECT_F { left: lo, top: 0., right: hi, bottom: along } } else { D2D_RECT_F { left: 0., top: lo, right: along, bottom: hi } };
                let _ = s.v.SetClip2(&clip);
                let _ = s.v.SetTransform2(&r);
            }
            let on = q.is_some();
            if on != s.on { s.on = on; let _ = if on { self.root.AddVisual(&s.v, true, None) } else { self.root.RemoveVisual(&s.v) }; }
        }
    }
    pub fn commit(&self) { unsafe { let _ = self.dev.Commit(); } }
}
impl Drop for Stage {
    fn drop(&mut self) { unsafe { let _ = self.root.RemoveAllVisuals(); let _ = self.dev.Commit(); for s in &self.strips { DwmUnregisterThumbnail(s.id); } } }
}

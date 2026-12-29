//! Real frosted glass with any corner radius: a click-through window that shows what is behind it, blurred by Windows.
use crate::canvas::R;
use crate::win::*;
use std::cell::RefCell;
use windows::core::Interface;
use windows::System::DispatcherQueueController;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual};
use windows_numerics::{Vector2, Vector3};

// Started the first time glass is needed, so a bar without it pays nothing.
thread_local! { static COMP: RefCell<Option<Option<(DispatcherQueueController, Compositor)>>> = const { RefCell::new(None) }; }
fn compositor() -> Option<Compositor> {
    COMP.with(|c| c.borrow_mut().get_or_insert_with(|| unsafe {
        let o = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
        let q = CreateDispatcherQueueController(o).ok()?;
        Some((q, Compositor::new().ok()?))
    }).as_ref().map(|c| c.1.clone()))
}

pub struct Glass { h: H, _target: DesktopWindowTarget, comp: Compositor, root: ContainerVisual, parts: Vec<(SpriteVisual, CompositionRoundedRectangleGeometry)>, key: Vec<i32> }
impl Glass {
    pub fn new() -> Option<Glass> {
        let comp = compositor()?;
        let h = create("PlumeGlass", "", WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, [0, 0, 8, 8]);
        let made = || -> windows::core::Result<_> {
            unsafe {
                SetLayeredWindowAttributes(h as _, 0, 255, LWA_ALPHA);
                let on = 1i32;
                DwmSetWindowAttribute(h as _, DWMWA_USE_HOSTBACKDROPBRUSH as u32, &on as *const _ as _, 4);
                let t = comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(windows::Win32::Foundation::HWND(h as _), false)?;
                let root = comp.CreateContainerVisual()?;
                t.SetRoot(&root)?;
                Ok((t, root))
            }
        }();
        let Ok((t, root)) = made else { unsafe { DestroyWindow(h as _); } return None };
        Some(Glass { h, _target: t, comp, root, parts: vec![], key: vec![] })
    }
    fn part(&mut self) -> windows::core::Result<()> {
        let v = self.comp.CreateSpriteVisual()?;
        v.SetBrush(&self.comp.CreateHostBackdropBrush()?)?;
        let g = self.comp.CreateRoundedRectangleGeometry()?;
        v.SetClip(&self.comp.CreateGeometricClipWithGeometry(&g)?)?;
        self.root.Children()?.InsertAtTop(&v)?;
        self.parts.push((v, g));
        Ok(())
    }
    /// Covers `at` (left, top, width, height) right behind window `over`. `rs` are the glass areas inside it.
    pub fn place(&mut self, over: H, at: [i32; 4], rs: &[R], rad: f32) {
        let mut key = at.to_vec();
        key.push((rad * 4.) as i32);
        for r in rs { key.extend([r.x, r.y, r.w, r.h].map(|v| (v * 4.) as i32)) }
        if key == self.key { return }
        while self.parts.len() < rs.len() { if self.part().is_err() { return } }
        for (i, (v, g)) in self.parts.iter().enumerate() {
            // Half a pixel smaller, so the blur never peeks out from under the painted edge.
            let r = rs.get(i).map_or(R::new(0., 0., 0., 0.), |r| r.inset(0.5));
            let (size, rad) = (Vector2 { X: r.w.max(0.), Y: r.h.max(0.) }, rad.min(r.w / 2.).min(r.h / 2.).max(0.));
            let _ = v.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0. });
            let _ = v.SetSize(size);
            let _ = g.SetSize(size);
            let _ = g.SetCornerRadius(Vector2 { X: rad, Y: rad });
        }
        unsafe { SetWindowPos(self.h as _, over as _, at[0], at[1], at[2], at[3], SWP_NOACTIVATE | SWP_SHOWWINDOW); }
        self.key = key;
    }
    pub fn hide(&mut self) { if !self.key.is_empty() { self.key.clear(); unsafe { ShowWindow(self.h as _, SW_HIDE); } } }
    /// Forces the next `place` to restack the window.
    pub fn stale(&mut self) { if let Some(k) = self.key.first_mut() { *k = i32::MIN } }
}
impl Drop for Glass { fn drop(&mut self) { unsafe { DestroyWindow(self.h as _); } } }

//! The few COM calls Plume needs: shell icons, shortcuts, the installed app list and master volume.
use crate::canvas::Image;
use crate::win::{wide, H};
use windows::core::{Interface, BSTR, PCWSTR, PWSTR};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::Foundation::{HWND, SIZE};
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::*;

pub fn init() { unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); } }

unsafe fn take(p: PWSTR) -> String { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }

/// Icon for an exe, shortcut or `shell:AppsFolder\...` entry.
pub fn icon(path: &str, size: i32) -> Option<Image> {
    unsafe {
        let w = wide(path);
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let get = |n: i32| {
            let b = f.GetImage(SIZE { cx: n, cy: n }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
            let im = Image::from_hbitmap(b.0 as _);
            let _ = DeleteObject(b.into());
            im
        };
        // The large artwork scales down cleanly. Old programs only have small icons, which Windows
        // centers in an empty square, so those are fetched at the size asked for.
        match get(256).filter(|m| m.w >= size && m.fills()) { Some(m) => Some(m.shrink(size)), None => get(size) }
    }
}

/// Largest picture file and size that are read. Checked before anything is decoded.
const PIC_BYTES: u64 = 32 << 20;
const PIC_SIDE: u32 = 16_384;
const PIC_AREA: u64 = 64_000_000;
/// Reads any picture Windows can, reduced to fit `side`, and centered on a see-through square. Only the icon editor calls this: a decoder that trips over a damaged file must not take the bar with it.
pub fn picture(path: &str, side: i32) -> Result<Image, &'static str> {
    use windows::Win32::Graphics::Imaging::*;
    const BAD: &str = "Plume cannot read that file as a picture";
    let m = std::fs::metadata(path).map_err(|_| "That file cannot be opened")?;
    if !m.is_file() { return Err("That is not a picture file") }
    if m.len() > PIC_BYTES { return Err("That file is too large. Pictures up to 32 MB work") }
    unsafe {
        let read = || -> windows::core::Result<Result<Image, &'static str>> {
            let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let w = wide(path);
            let frame = f.CreateDecoderFromFilename(PCWSTR(w.as_ptr()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
            let (mut w, mut h) = (0u32, 0u32);
            frame.GetSize(&mut w, &mut h)?;
            if w == 0 || h == 0 { return Ok(Err(BAD)) }
            if w > PIC_SIDE || h > PIC_SIDE || w as u64 * h as u64 > PIC_AREA { return Ok(Err("That picture is too large. Up to 64 megapixels work")) }
            let turn = || -> windows::core::Result<u16> {
                let mut v = Default::default();
                frame.GetMetadataQueryReader()?.GetMetadataByName(windows::core::w!("System.Photo.Orientation"), &mut v)?;
                u16::try_from(&v)
            };
            let turn = turn().unwrap_or(1);
            let c = f.CreateFormatConverter()?;
            c.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0., WICBitmapPaletteTypeCustom)?;
            // Small pictures keep their size. They are only ever drawn larger, not stored larger.
            let k = (side as f32 / w.max(h) as f32).min(1.);
            let (sw, sh) = (((w as f32 * k).round() as u32).clamp(1, side as u32), ((h as f32 * k).round() as u32).clamp(1, side as u32));
            let sc = f.CreateBitmapScaler()?;
            sc.Initialize(&c, sw, sh, WICBitmapInterpolationModeFant)?;
            let mut b = vec![0u8; (sw * sh * 4) as usize];
            sc.CopyPixels(std::ptr::null(), sw * 4, &mut b)?;
            let n = sw.max(sh) as i32;
            let mut px = vec![0u32; (n * n) as usize];
            let (dx, dy) = ((n - sw as i32) / 2, (n - sh as i32) / 2);
            for (i, p) in b.chunks_exact(4).enumerate() {
                let (x, y) = (i as i32 % sw as i32 + dx, i as i32 / sw as i32 + dy);
                // Phones store photos the way the sensor saw them, with a note on how to hold them.
                let (x, y) = match turn { 2 => (n - 1 - x, y), 3 => (n - 1 - x, n - 1 - y), 4 => (x, n - 1 - y), 5 => (y, x), 6 => (n - 1 - y, x), 7 => (n - 1 - y, n - 1 - x), 8 => (y, n - 1 - x), _ => (x, y) };
                let a = p[3];
                px[(y * n + x) as usize] = u32::from_le_bytes([p[0].min(a), p[1].min(a), p[2].min(a), a]);
            }
            if px.iter().all(|p| p >> 24 == 0) { return Ok(Err("That picture is empty: every part of it is see-through")) }
            Ok(Ok(Image { w: n, h: n, px, small: vec![] }))
        };
        read().unwrap_or(Err(BAD))
    }
}
/// The icons inside a program, library or .ico file, without repeats.
pub fn file_icons(path: &str, most: usize) -> Vec<Image> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, PrivateExtractIconsW};
    use std::ptr::null_mut;
    let w = wide(path);
    let mut v: Vec<Image> = vec![];
    // Windows keeps the path in a fixed space of this length.
    if w.len() > 260 || !std::fs::metadata(path).is_ok_and(|m| m.is_file()) { return v }
    unsafe {
        let n = PrivateExtractIconsW(w.as_ptr(), 0, 0, 0, null_mut(), null_mut(), 0, 0);
        if n == u32::MAX { return v }
        for i in 0..n.min(most as u32 * 2) as i32 {
            let (mut h, mut id) = (null_mut(), 0u32);
            let got = PrivateExtractIconsW(w.as_ptr(), i, 256, 256, &mut h, &mut id, 1, 0);
            if got == 0 || got == u32::MAX || h.is_null() { continue }
            let im = Image::from_hicon(h, 256);
            DestroyIcon(h);
            if let Some(im) = im.filter(|m| m.w == m.h && m.px.iter().any(|p| p >> 24 > 0)) { if !v.iter().any(|o| o.px == im.px) { v.push(im) } }
            if v.len() >= most { break }
        }
    }
    v
}

/// App identity of a Store app window (these all share ApplicationFrameHost.exe).
pub fn aumid(h: H) -> Option<String> {
    unsafe {
        let s: IPropertyStore = SHGetPropertyStoreForWindow(HWND(h as _)).ok()?;
        let v = s.GetValue(&PKEY_AppUserModel_ID).ok()?.to_string();
        (!v.is_empty()).then_some(v)
    }
}

/// Registers, replaces or (with no definition) deletes a task of the current user.
pub fn set_task(name: &str, xml: Option<&str>) -> bool {
    let Some(f) = tasks() else { return false };
    let no = VARIANT::default();
    unsafe {
        match xml {
            Some(x) => f.RegisterTask(&BSTR::from(name), &BSTR::from(x), TASK_CREATE_OR_UPDATE.0, &no, &no, TASK_LOGON_INTERACTIVE_TOKEN, &no).is_ok(),
            None => f.DeleteTask(&BSTR::from(name), 0).is_ok(),
        }
    }
}
/// The definition of a task, if it exists and is switched on.
pub fn get_task(name: &str) -> Option<String> {
    unsafe { let t = tasks()?.GetTask(&BSTR::from(name)).ok()?; if !t.Enabled().ok()?.as_bool() { return None } Some(t.Xml().ok()?.to_string()) }
}
fn tasks() -> Option<ITaskFolder> {
    let no = VARIANT::default();
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).ok()?;
        s.Connect(&no, &no, &no, &no).ok()?;
        s.GetFolder(&BSTR::from("\\")).ok()
    }
}

/// Writes a shortcut file.
pub fn make_lnk(at: &std::path::Path, exe: &std::path::Path, args: &str, about: &str) {
    let w = |s: &std::path::Path| wide(&s.to_string_lossy());
    unsafe {
        let Ok(l) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return };
        let (e, a, d, t) = (w(exe), wide(args), wide(about), w(at));
        let _ = l.SetPath(PCWSTR(e.as_ptr()));
        let _ = l.SetArguments(PCWSTR(a.as_ptr()));
        let _ = l.SetDescription(PCWSTR(d.as_ptr()));
        if let Ok(f) = l.cast::<IPersistFile>() { let _ = f.Save(PCWSTR(t.as_ptr()), true); }
    }
}

/// Whether Windows can still find this file or `shell:AppsFolder\...` entry.
pub fn exists(path: &str) -> bool { unsafe { let w = wide(path); SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None).is_ok() } }

/// Target exe of a shortcut. Empty for Store apps.
/// The folder or zip file behind something that is about to be started: a path, a shortcut, a Start menu entry or a `shell:` name.
/// Nothing for programs, and nothing for places that are not on a disk, such as the Recycle Bin.
pub fn folder_of(what: &str) -> Option<String> {
    use crate::fmodel::{clean, ext_of, leaf};
    let there = |p: String| {
        if !(p.as_bytes().get(1) == Some(&b':') || p.starts_with("\\\\")) { return None }
        let m = std::fs::metadata(crate::fshell::long(&p)).ok()?;
        (m.is_dir() || crate::zipdir::is_zip(&p)).then_some(p)
    };
    let link = |p: &str| {
        let (t, a) = lnk(p)?;
        if !leaf(&t).eq_ignore_ascii_case("explorer.exe") { return there(clean(&t)) }
        if a.trim().is_empty() { None } else { there(clean(&a)) }
    };
    let low = what.trim().to_lowercase();
    if low.starts_with("shell:") || low.starts_with("::{") {
        unsafe {
            let i: IShellItem2 = SHCreateItemFromParsingName(PCWSTR(wide(what.trim()).as_ptr()), None).ok()?;
            let text = |p: windows::core::Result<PWSTR>| { let p = p.ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s };
            let p = text(i.GetDisplayName(SIGDN_FILESYSPATH)).or_else(|| text(i.GetString(&windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath)))?;
            return if ext_of(&p).eq_ignore_ascii_case("lnk") { link(&p) } else { there(p) };
        }
    }
    let p = clean(what);
    if ext_of(&p).eq_ignore_ascii_case("lnk") { link(&p) } else { there(p) }
}
pub fn lnk_target(path: &str) -> Option<String> { lnk(path).map(|l| l.0) }
/// Target exe and arguments of a shortcut.
pub fn lnk(path: &str) -> Option<(String, String)> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let w = wide(path);
        l.cast::<IPersistFile>().ok()?.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        let mut b = [0u16; 520];
        l.GetPath(&mut b, std::ptr::null_mut(), 0).ok()?;
        let mut a = [0u16; 1024];
        let _ = l.GetArguments(&mut a);
        Some((crate::win::unwide(&b), crate::win::unwide(&a)))
    }
}

/// Every app in the Start menu as (name, launch string).
pub fn all_apps() -> Vec<(String, String)> {
    let mut v = vec![];
    unsafe {
        let w = wide("shell:AppsFolder");
        let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None) else { return v };
        let Ok(e) = f.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return v };
        loop {
            let mut it = [None];
            if e.Next(&mut it, None).is_err() { break }
            let Some(i) = it[0].take() else { break };
            if let (Ok(n), Ok(p)) = (i.GetDisplayName(SIGDN_NORMALDISPLAY), i.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)) {
                v.push((take(n), format!("shell:AppsFolder\\{}", take(p))));
            }
        }
    }
    v.sort_by_key(|a| a.0.to_lowercase());
    v
}

fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        e.GetDefaultAudioEndpoint(eRender, eConsole).ok()?.Activate(CLSCTX_ALL, None).ok()
    }
}
/// (percent, muted). The endpoint is looked up each time so device changes just work.
pub fn volume() -> Option<(i32, bool)> {
    unsafe { let e = endpoint()?; Some(((e.GetMasterVolumeLevelScalar().ok()? * 100.).round() as i32, e.GetMute().ok()?.as_bool())) }
}
pub fn change_volume(delta: i32) {
    unsafe {
        let (Some(e), Some((v, _))) = (endpoint(), volume()) else { return };
        let _ = e.SetMasterVolumeLevelScalar((v + delta).clamp(0, 100) as f32 / 100., std::ptr::null());
        if delta > 0 { let _ = e.SetMute(false, std::ptr::null()); }
    }
}
pub fn toggle_mute() {
    unsafe { if let (Some(e), Some((_, m))) = (endpoint(), volume()) { let _ = e.SetMute(!m, std::ptr::null()); } }
}

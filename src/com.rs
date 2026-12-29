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

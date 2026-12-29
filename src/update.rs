//! Updates from GitHub. Asks first, always. Only Plume.exe is ever replaced: settings, themes and pins are separate files.
use crate::online::{fetch, J};
use crate::win::*;
use crate::{settings, setup};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows_sys::Win32::UI::Controls::*;

pub const REPO: &str = "https://github.com/JustComix/Plume";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const ASSET: &str = "Plume-Setup.exe";
const MAX: usize = 60_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Release { pub version: String, pub notes: String, pub url: String, pub size: usize, pub sha: String }

/// "v1.2.3" as numbers. Anything else, such as a beta tag, is not offered.
fn parts(v: &str) -> Option<[u32; 3]> {
    let mut i = v.trim().trim_start_matches(['v', 'V']).split('.').map(|x| if x.bytes().all(|b| b.is_ascii_digit()) { x.parse::<u32>().ok() } else { None });
    let r = [i.next()??, i.next()??, i.next().unwrap_or(Some(0))?];
    i.next().is_none().then_some(r)
}
pub fn newer(a: &str, than: &str) -> bool { matches!((parts(a), parts(than)), (Some(a), Some(b)) if a > b) }

// ---- where releases come from ----

/// Test builds can read releases from a server on this computer.
fn feed() -> (String, String) {
    #[cfg(feature = "test-input")]
    if let Ok(b) = std::env::var("PLUME_FEED") { return (format!("{b}/latest"), format!("{b}/")) }
    (REPO.replace("https://github.com/", "https://api.github.com/repos/") + "/releases/latest", format!("{REPO}/releases/download/"))
}
fn read_release(t: &str, from: &str) -> Option<Release> {
    let j = J::parse(t)?;
    let version = j.get("tag_name").str().trim_start_matches(['v', 'V']).to_string();
    parts(&version)?;
    if *j.get("draft") == J::Bool(true) || *j.get("prerelease") == J::Bool(true) { return None }
    let a = j.get("assets").arr().iter().find(|a| a.get("name").str() == ASSET)?;
    let url = a.get("browser_download_url").str().to_string();
    let sha = a.get("digest").str().strip_prefix("sha256:")?.to_lowercase();
    let size = if let J::Num(n) = a.get("size") { *n as usize } else { return None };
    (url.starts_with(from) && sha.len() == 64 && size > 0 && size <= MAX).then(|| Release { version, notes: j.get("body").str().to_string(), url, size, sha })
}
pub fn latest() -> Result<Release, String> {
    let (url, from) = feed();
    let b = fetch(&url, 300_000, &|_| true).map_err(|c| match c { 404 => "There is no release to download yet.", 403 | 429 => "GitHub is busy. Try again in an hour.", _ => "Plume could not reach GitHub. Check your internet connection and try again." })?;
    let r = String::from_utf8(b).ok().and_then(|t| read_release(&t, &from)).ok_or("The latest release could not be read. Try again later.")?;
    remember(|s| s.latest = r.version.clone());
    Ok(r)
}
fn sha256(d: &[u8]) -> String {
    let mut h = [0u8; 32];
    let r = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, d.as_ptr(), d.len() as u32, h.as_mut_ptr(), 32) };
    if r != 0 { return String::new() }
    h.iter().map(|b| format!("{b:02x}")).collect()
}

// ---- what is remembered between runs ----

#[derive(Default, Clone, Debug, PartialEq)]
pub struct State { pub latest: String, pub skip: String }
fn state_file() -> PathBuf { settings::dir().join("update.state") }
fn read_state(t: &str) -> State {
    let at = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(str::trim).filter(|v| parts(v).is_some()).unwrap_or("").to_string();
    State { latest: at("latest"), skip: at("skip") }
}
pub fn state() -> State { read_state(&std::fs::read_to_string(state_file()).unwrap_or_default()) }
fn remember(f: impl FnOnce(&mut State)) {
    let old = state();
    let mut s = old.clone();
    f(&mut s);
    if s != old { let _ = std::fs::write(state_file(), format!("latest={}\nskip={}\n", s.latest, s.skip)); }
}
/// A newer version seen by the last check.
pub fn known() -> Option<String> { Some(state().latest).filter(|v| newer(v, VERSION)) }

// ---- checking in the background ----

static BUSY: AtomicBool = AtomicBool::new(false);
static FOUND: Mutex<Option<String>> = Mutex::new(None);
/// Looks for a release without holding up the caller, then posts M_UPDATE with 1 for "worth asking", 0 for nothing new and 2 for failed.
pub fn check(h: H) {
    if BUSY.swap(true, AcqRel) { return }
    std::thread::spawn(move || {
        let r = latest();
        let code = match &r { Ok(r) if newer(&r.version, VERSION) => 1, Ok(_) => 0, Err(_) => 2 };
        if let Ok(r) = &r { *FOUND.lock().unwrap() = Some(r.version.clone()) }
        BUSY.store(false, REL);
        unsafe { PostMessageW(h as _, M_UPDATE, code, 0); }
    });
}
const REL: std::sync::atomic::Ordering = std::sync::atomic::Ordering::Release;
/// The version found by `check`, unless the user chose to skip it.
pub fn worth_asking() -> Option<String> { FOUND.lock().unwrap().clone().filter(|v| newer(v, VERSION) && state().skip != *v) }
/// False during a game, a full screen video or a presentation on any screen.
pub fn good_time() -> bool {
    use windows_sys::Win32::UI::Shell::*;
    let mut q = 0;
    unsafe { SHQueryUserNotificationState(&mut q) != 0 || !matches!(q, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE) }
}
/// Opens the question in its own process, so it outlives the bar it is about to replace.
pub fn open(auto: bool) {
    let Ok(e) = std::env::current_exe() else { return };
    let _ = std::process::Command::new(e).arg("--update").args(auto.then_some("--auto")).spawn();
}

// ---- the question, the download and the swap ----

struct Job { pos: AtomicU32, done: AtomicBool, stop: AtomicBool }
unsafe extern "system" fn on_dialog(h: HWND, m: u32, w: WPARAM, _: LPARAM, d: isize) -> i32 {
    match m as i32 {
        // The bar is a topmost window, so the question has to be one too. It does not take the keyboard from what you are doing.
        TDN_CREATED => { SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        TDN_TIMER if d != 0 => {
            let j = &*(d as *const Job);
            SendMessageW(h, TDM_SET_PROGRESS_BAR_POS as u32, j.pos.load(Relaxed) as usize, 0);
            if j.done.load(Acquire) { SendMessageW(h, TDM_CLICK_BUTTON as u32, IDCANCEL as usize, 0); }
        }
        TDN_BUTTON_CLICKED if d != 0 && w as i32 == IDCANCEL => (*(d as *const Job)).stop.store(true, REL),
        _ => {}
    }
    0
}
fn dialog(head: &str, text: &str, more: &str, buttons: &[(i32, &str)], job: Option<&Job>) -> i32 {
    type F = unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut BOOL) -> i32;
    let (t, head, text, more) = (wide("Plume update"), wide(head), wide(text), wide(more));
    let (show, hide) = (wide("What is new"), wide("Hide what is new"));
    let names: Vec<_> = buttons.iter().map(|b| wide(b.1)).collect();
    let b: Vec<_> = buttons.iter().zip(&names).map(|(b, n)| TASKDIALOG_BUTTON { nButtonID: b.0, pszButtonText: n.as_ptr() }).collect();
    unsafe {
        let mut c: TASKDIALOGCONFIG = std::mem::zeroed();
        c.cbSize = size_of::<TASKDIALOGCONFIG>() as u32;
        c.hInstance = hinst() as _;
        c.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_USE_HICON_MAIN | if job.is_some() { TDF_SHOW_PROGRESS_BAR | TDF_CALLBACK_TIMER } else { 0 };
        c.dwCommonButtons = if job.is_some() { TDCBF_CANCEL_BUTTON } else if b.is_empty() { TDCBF_CLOSE_BUTTON } else { 0 };
        c.pszWindowTitle = t.as_ptr();
        c.Anonymous1.hMainIcon = LoadIconW(hinst() as _, 1 as _);
        c.pszMainInstruction = head.as_ptr();
        c.pszContent = text.as_ptr();
        c.cButtons = b.len() as u32;
        c.pButtons = if b.is_empty() { null() } else { b.as_ptr() };
        if more.len() > 1 { c.pszExpandedInformation = more.as_ptr(); c.pszExpandedControlText = hide.as_ptr(); c.pszCollapsedControlText = show.as_ptr(); }
        c.pfCallback = Some(on_dialog);
        c.lpCallbackData = job.map_or(0, |j| j as *const _ as isize);
        let mut got = 0;
        // Looked up by hand, because the oldest version of this library does not have it.
        let f = GetProcAddress(LoadLibraryW(wide("comctl32.dll").as_ptr()), c"TaskDialogIndirect".as_ptr() as _);
        if let Some(f) = f { std::mem::transmute::<_, F>(f)(&c, &mut got, null_mut(), null_mut()); }
        got
    }
}
fn tell(head: &str, text: &str) {
    if dialog(head, text, "", &[(101, "Open the download page"), (IDCANCEL, "Close")], None) == 101 { launch(&format!("{REPO}/releases/latest"), ""); }
}
/// Release notes without their formatting marks, short enough for a small window.
fn plain(notes: &str) -> String {
    let mut o = String::new();
    for l in notes.lines().map(|l| l.trim_end().replace("**", "").replace('`', "")) {
        let l = l.trim_start_matches('#').trim_start();
        let l = l.strip_prefix("- ").or(l.strip_prefix("* ")).map_or(l.to_string(), |x| format!("\u{2022} {x}"));
        if o.chars().count() + l.chars().count() > 1200 { o.push_str("\u{2026}"); break }
        o.push_str(&l); o.push('\n');
    }
    o.trim().to_string()
}

/// `Plume.exe --update`. With `--auto` it stays silent unless there is something to ask.
pub fn run(auto: bool) {
    let _one = unsafe { CreateMutexW(null(), 0, wide(if cfg!(feature = "test-input") { "PlumeTestUpdate" } else { "PlumeUpdate" }).as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS { return }
    let r = match latest() { Ok(r) => r, Err(e) => { if !auto { tell("No update was found", &e) } return } };
    if !newer(&r.version, VERSION) { if !auto { dialog("Plume is up to date", &format!("You have version {VERSION}, the newest one."), "", &[], None); } return }
    if auto && state().skip == r.version { return }
    let text = format!("You have version {VERSION}. The download is {:.1} MB.\n\nYour settings, themes, pins and widgets stay as they are. The bar closes for a moment and comes back.", r.size as f32 / 1e6);
    match dialog(&format!("Update Plume to version {}?", r.version), &text, &plain(&r.notes), &[(101, "Update now"), (102, "Not now"), (103, "Skip this version")], None) {
        101 => {}
        103 => return remember(|s| s.skip = r.version.clone()),
        _ => return,
    }
    let job = Arc::new(Job { pos: AtomicU32::new(0), done: AtomicBool::new(false), stop: AtomicBool::new(false) });
    let (j, u, size) = (job.clone(), r.url.clone(), r.size);
    let t = std::thread::spawn(move || {
        let d = fetch(&u, size, &|n| { j.pos.store((n * 100 / size) as u32, Relaxed); !j.stop.load(Acquire) });
        // Cancel in the last instant still counts, so this is read before the window is told to close.
        let stopped = j.stop.load(Acquire);
        j.done.store(true, REL);
        (!stopped).then_some(d)
    });
    dialog("Downloading the update", &format!("Version {}", r.version), "", &[], Some(&job));
    let Ok(Some(d)) = t.join() else { return };
    let data = match d { Ok(d) if d.len() == r.size && d.starts_with(b"MZ") && sha256(&d) == r.sha => d,
        Ok(_) => return tell("The download was damaged", "Nothing was changed. Try again in a moment."),
        Err(_) => return tell("The download did not finish", "Nothing was changed. Check your internet connection and try again.") };
    match setup::swap(&data, &r.version) {
        Ok(()) => { dialog(&format!("Plume is now version {}", r.version), "Your settings, themes, pins and widgets are as you left them.", &plain(&r.notes), &[], None); }
        Err(e) => tell("The update did not go through", &format!("{e}\n\nYou still have version {VERSION}, with all your settings.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FROM: &str = "https://github.com/JustComix/Plume/releases/download/";
    fn json(url: &str, digest: &str, extra: &str) -> String {
        format!(r#"{{"tag_name":"v0.6.0","draft":false,"prerelease":false,{extra}"body":"Hi","assets":[{{"name":"notes.txt"}},{{"name":"Plume-Setup.exe","size":1400000,"digest":"{digest}","browser_download_url":"{url}"}}]}}"#)
    }
    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("0.10.0", "0.9.9") && newer("v1.0", "0.99.99") && newer("0.5.1", "0.5.0"));
        assert!(!newer("0.5.0", "0.5.0") && !newer("0.4.9", "0.5.0"));
        for bad in ["", "v", "1", "1.2.3.4", "0.6.0-beta", "+1.2.3", "9.9.x", "99999999999.0.0"] { assert!(!newer(bad, "0.0.1"), "{bad}") }
    }
    #[test]
    fn only_our_own_checked_downloads_are_accepted() {
        let sha = format!("sha256:{}", "a".repeat(64));
        let good = format!("{FROM}v0.6.0/Plume-Setup.exe");
        let r = read_release(&json(&good, &sha, ""), FROM).unwrap();
        assert_eq!((r.version.as_str(), r.size), ("0.6.0", 1400000));
        for (u, d) in [("https://evil.example/Plume-Setup.exe", sha.as_str()), ("https://github.com/JustComix/Plume/releases/downloadx/a", &sha), (&good, ""), (&good, "sha256:12"), (&good, "md5:aaaa")] { assert!(read_release(&json(u, d, ""), FROM).is_none(), "{u} {d}") }
        assert!(read_release("{}", FROM).is_none() && read_release("<html>", FROM).is_none());
        assert!(read_release(&json(&good, &sha, "").replace("\"prerelease\":false", "\"prerelease\":true"), FROM).is_none());
    }
    #[test]
    fn checksum_matches_the_standard() { assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad") }
    #[test]
    fn remembered_versions_survive_nonsense() {
        assert_eq!(read_state("latest=0.6.0\nskip=0.5.9\n"), State { latest: "0.6.0".into(), skip: "0.5.9".into() });
        assert_eq!(read_state("latest=<script>\nxx"), State::default());
    }
    #[test]
    fn notes_lose_their_marks() { assert_eq!(plain("## New\n- **Fonts**: `lots`\n"), "New\n\u{2022} Fonts: lots") }
}

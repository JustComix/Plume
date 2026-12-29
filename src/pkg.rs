//! Keeps pinned apps working when an update moves or renames them.
//!
//! Store apps are pinned by their lasting id. Other apps are pinned through their Start menu shortcut where they have one,
//! because every installer keeps that up to date. A pin that still ends up pointing nowhere is looked for: the next version
//! folder, then the Start menu, then the folder it was in. Pins are checked while Plume runs, on a short-lived thread.
use crate::com;
use crate::win::*;
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicBool, Ordering::*}, Mutex};
use windows_sys::Win32::Storage::Packaging::Appx::*;

const STORE: &str = "shell:AppsFolder\\";

/// Splits a path inside a Store package into its family name and the part below the package folder.
fn split(path: &str) -> Option<(String, String)> {
    let i = path.to_ascii_lowercase().find("\\windowsapps\\")? + 13;
    let (full, rest) = path[i..].split_once('\\')?;
    // Name_Version_Architecture_Resource_Publisher
    let p: Vec<&str> = full.split('_').collect();
    (p.len() == 5).then(|| (format!("{}_{}", p[0], p[4]), rest.to_string()))
}
/// True when a window's program belongs to a Store pin or is another version of the same program.
pub fn same(launch: &str, exe: &str, app: &str) -> bool {
    let fam = |s: &str| s.strip_prefix(STORE).and_then(|a| a.split_once('!')).map(|a| a.0.to_lowercase());
    let of = |s: &str| fam(s).or_else(|| split(s).map(|p| p.0.to_lowercase()));
    let Some(a) = of(app) else { return false };
    if let (Some(x), Some(y)) = (split(exe), split(app)) { return x.0.eq_ignore_ascii_case(&y.0) && x.1.eq_ignore_ascii_case(&y.1) }
    of(launch) == Some(a)
}

fn text(f: impl Fn(*mut u32, *mut u16) -> u32) -> Option<String> {
    let mut n = 0;
    f(&mut n, std::ptr::null_mut());
    if n == 0 || n > 4096 { return None }
    let mut b = vec![0u16; n as usize];
    (f(&mut n, b.as_mut_ptr()) == 0).then(|| unwide(&b))
}
/// The installed version of a package, as its full name.
fn current(family: &str) -> Option<String> {
    let (fam, mut n, mut len) = (wide(family), 0u32, 0u32);
    unsafe {
        GetPackagesByPackageFamily(fam.as_ptr(), &mut n, std::ptr::null_mut(), &mut len, std::ptr::null_mut());
        if n == 0 || len == 0 { return None }
        let (mut names, mut b) = (vec![std::ptr::null_mut::<u16>(); n as usize], vec![0u16; len as usize]);
        if GetPackagesByPackageFamily(fam.as_ptr(), &mut n, names.as_mut_ptr(), &mut len, b.as_mut_ptr()) != 0 { return None }
        Some(unwide(&b))
    }
}
/// Launch ids of the apps in a package.
fn ids(full: &str) -> Vec<String> {
    let mut v = vec![];
    unsafe {
        let mut r = std::ptr::null_mut();
        if OpenPackageInfoByFullName(wide(full).as_ptr(), 0, &mut r) != 0 { return v }
        let (mut len, mut n) = (0u32, 0u32);
        GetPackageApplicationIds(r, &mut len, std::ptr::null_mut(), &mut n);
        // Pointers come first in the buffer, so it has to be aligned for them.
        let mut b = vec![0u64; len as usize / 8 + 1];
        if len > 0 && GetPackageApplicationIds(r, &mut len, b.as_mut_ptr() as _, &mut n) == 0 {
            for i in 0..n as usize {
                let p = *(b.as_ptr() as *const *const u16).add(i);
                let l = (0..).take_while(|k| *p.add(*k) != 0).count();
                v.push(String::from_utf16_lossy(std::slice::from_raw_parts(p, l)));
            }
        }
        ClosePackageInfo(r);
    }
    v
}

/// The newest folder beside a missing versioned one, such as "version-1a2b" or "app-1.2.3", that holds the same program.
fn sibling(exe: &str) -> Option<PathBuf> {
    let p = Path::new(exe);
    let (file, ver) = (p.file_name()?, p.parent()?);
    let name = ver.file_name()?.to_string_lossy().to_lowercase();
    if !name.contains(|c: char| c.is_ascii_digit()) { return None }
    let kind = name.split(|c: char| c == '-' || c.is_ascii_digit()).next().unwrap_or("").to_string();
    std::fs::read_dir(ver.parent()?).ok()?.flatten()
        .filter(|d| d.file_name().to_string_lossy().to_lowercase().starts_with(&kind))
        .map(|d| d.path().join(file))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f)))
        .max().map(|m| m.1)
}

/// The quick repairs: Store apps and version folders. Gives (launch, exe), or None when nothing has to change.
pub fn moved(launch: &str, exe: &str) -> Option<(String, String)> {
    let at = if split(exe).is_some() { exe } else { launch };
    if let Some((fam, rest)) = split(at) {
        // A Store pin that already uses the lasting id only needs its program path kept up to date.
        let lasting = launch.starts_with(STORE);
        if lasting && Path::new(exe).exists() { return None }
        let full = current(&fam)?;
        let dir = text(|n, b| unsafe { GetPackagePathByFullName(wide(&full).as_ptr(), n, b) })?;
        let new = Path::new(&dir).join(&rest).to_string_lossy().into_owned();
        let stem = Path::new(&rest).file_stem()?.to_string_lossy().to_lowercase();
        let ids = ids(&full);
        let id = ids.iter().find(|i| i.split('!').nth(1).is_some_and(|a| a.to_lowercase() == stem)).or(ids.first());
        let launch = if lasting { launch.to_string() } else { id.map_or(new.clone(), |i| format!("{STORE}{i}")) };
        return Some((launch, new));
    }
    if !gone(exe) { return None }
    let new = sibling(exe)?.to_string_lossy().into_owned();
    Some((new.clone(), new))
}

/// A file that is certainly missing. An unplugged drive or a folder Plume may not look into does not count.
fn gone(p: &str) -> bool { p.get(1..3) == Some(":\\") && Path::new(&p[..3]).exists() && matches!(Path::new(p).try_exists(), Ok(false)) }
fn plain(s: &str) -> String { s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() }
fn stem(p: &str) -> String { plain(&Path::new(p).file_stem().unwrap_or_default().to_string_lossy()) }
fn folder(p: &str) -> String { Path::new(p).parent().map(|d| d.to_string_lossy().to_lowercase()).unwrap_or_default() }
/// Programs that sit beside an app without being the app.
fn helper(p: &str) -> bool { let s = stem(p); ["unins", "update", "setup", "install", "crash", "helper", "report"].iter().any(|w| s.contains(w)) || s.ends_with("cli") }

/// A Start menu shortcut.
#[derive(Clone, Debug)]
struct Link { file: String, target: String, args: String }
impl Link { fn name(&self) -> String { stem(&self.file) } }
fn links() -> Vec<Link> {
    fn walk(d: &Path, deep: u32, v: &mut Vec<Link>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) { if deep > 0 { walk(&p, deep - 1, v) } continue }
            if v.len() > 3000 || !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) { continue }
            let file = p.to_string_lossy().into_owned();
            if let Some((target, args)) = com::lnk(&file) { if target.to_lowercase().ends_with(".exe") { v.push(Link { file, target, args }) } }
        }
    }
    let mut v = vec![];
    for k in ["APPDATA", "ProgramData"] { if let Some(d) = std::env::var_os(k) { walk(&Path::new(&d).join("Microsoft\\Windows\\Start Menu"), 5, &mut v) } }
    v
}

/// The shortcut that stands for a working program, so the pin survives its next move. Shortcuts with arguments start something special.
fn anchor<'a>(name: &str, exe: &str, all: &'a [Link]) -> Option<&'a Link> {
    let fit = || all.iter().filter(|l| l.args.is_empty() && l.target.eq_ignore_ascii_case(exe));
    fit().find(|l| l.name() == plain(name)).or_else(|| fit().next())
}
/// The shortcut of an app whose program is missing.
fn find<'a>(name: &str, exe: &str, all: &'a [Link]) -> Option<&'a Link> {
    let (n, s, dir) = (plain(name), stem(exe), folder(exe));
    let ok = |l: &&Link| !helper(&l.target) && !helper(&l.file) && Path::new(&l.target).exists();
    let here = |l: &Link| !dir.is_empty() && folder(&l.target) == dir;
    let mut named: Vec<&Link> = all.iter().filter(|l| n.len() > 1 && l.name() == n).filter(ok).collect();
    named.sort_by_key(|l| (!here(l), !l.args.is_empty()));
    if let Some(l) = named.first() { return Some(l) }
    // Pinned under another name: accept what is in its old folder if there is only one choice, or one with a related name.
    let near: Vec<&Link> = all.iter().filter(|l| here(l) && l.args.is_empty()).filter(ok).collect();
    let kin = |l: &&&Link| { let t = stem(&l.target); s.len() > 2 && (t.starts_with(&s) || s.starts_with(&t)) };
    near.iter().find(kin).copied().or_else(|| near.first().copied().filter(|a| near.iter().all(|l| l.target.eq_ignore_ascii_case(&a.target))))
}
/// A renamed program in the same folder, for apps without a shortcut. Only when there is exactly one that fits.
fn renamed(exe: &str) -> Option<String> {
    let s = stem(exe);
    if s.len() < 3 { return None }
    let mut v = std::fs::read_dir(Path::new(exe).parent()?).ok()?.flatten().map(|e| e.path().to_string_lossy().into_owned())
        .filter(|p| p.to_lowercase().ends_with(".exe") && !helper(p) && { let t = stem(p); t.starts_with(&s) || (t.len() > 2 && s.starts_with(&t)) });
    let one = v.next()?;
    v.next().is_none().then_some(one)
}

/// True when starting this pin would fail.
fn dead(launch: &str, exe: &str) -> bool {
    if gone(exe) { return true }
    match launch.strip_prefix(STORE) { Some(id) => gone(id) || !com::exists(launch), None => gone(launch) }
}
fn search(name: &str, launch: &str, exe: &str, all: &[Link]) -> Option<(String, String)> {
    // The program is fine and only the shortcut went away.
    if !exe.is_empty() && !gone(exe) && Path::new(exe).exists() { return Some((exe.into(), exe.into())) }
    // The shortcut itself may already know the new place.
    if launch.to_lowercase().ends_with(".lnk") && !gone(launch) { if let Some(t) = com::lnk_target(launch) { if !t.is_empty() && !t.eq_ignore_ascii_case(exe) && Path::new(&t).exists() { return Some((launch.into(), t)) } } }
    let old = if exe.is_empty() { launch.strip_prefix(STORE).filter(|i| i.contains(":\\")).unwrap_or("") } else { exe };
    if let Some(l) = find(name, old, all) { return Some((l.file.clone(), l.target.clone())) }
    renamed(old).map(|n| (n.clone(), n))
}
/// Where a pinned app starts from now, as (launch, exe). None when nothing has to change or nothing was found.
pub fn heal(name: &str, launch: &str, exe: &str) -> Option<(String, String)> {
    moved(launch, exe).or_else(|| if dead(launch, exe) { search(name, launch, exe, &links()) } else { None }).filter(|n| n.0 != launch || n.1 != exe)
}

/// A pin to look at, and what became of it.
pub struct Check { pub id: String, pub name: String, pub launch: String, pub exe: String, pub new: Option<(String, String)> }
static BUSY: AtomicBool = AtomicBool::new(false);
static DONE: Mutex<Vec<Check>> = Mutex::new(vec![]);
static LOST: Mutex<(Vec<String>, u32)> = Mutex::new((vec![], 0));
pub fn checked() -> Vec<Check> { std::mem::take(&mut DONE.lock().unwrap()) }
/// Looks after every pin in the background. Repairs arrive as M_PINS. `all` also moves healthy pins to their Start menu shortcut.
pub fn check(mut pins: Vec<Check>, all: bool, bar: H) {
    if BUSY.swap(true, AcqRel) { return }
    let ok = std::thread::Builder::new().stack_size(512 << 10).spawn(move || {
        com::init();
        let mut menu: Option<Vec<Link>> = None;
        let mut lost = vec![];
        for p in &mut pins {
            p.new = moved(&p.launch, &p.exe);
            if p.new.is_none() && dead(&p.launch, &p.exe) { lost.push(p.launch.clone()) }
        }
        // An app that was removed for good is not worth reading the whole Start menu for every time.
        let again = { let mut l = LOST.lock().unwrap(); let same = l.0 == lost; l.1 = if same { l.1 + 1 } else { 0 }; l.0 = lost.clone(); !same || l.1 % 10 == 0 };
        for p in &mut pins {
            if p.new.is_some() || p.launch.starts_with(STORE) && !lost.contains(&p.launch) { continue }
            if lost.contains(&p.launch) {
                if again { p.new = search(&p.name, &p.launch, &p.exe, menu.get_or_insert_with(links)) }
            } else if all && p.exe.contains(":\\") && split(&p.exe).is_none() && !folder(&p.exe).ends_with("\\windows") {
                let menu = menu.get_or_insert_with(links);
                let lnk = p.launch.to_lowercase().ends_with(".lnk");
                // Leave shortcuts alone that are in the Start menu already or start the app in a special way.
                if menu.iter().any(|l| l.file.eq_ignore_ascii_case(&p.launch)) || lnk && com::lnk(&p.launch).is_none_or(|l| !l.1.is_empty()) { continue }
                p.new = anchor(&p.name, &p.exe, menu).map(|l| (l.file.clone(), p.exe.clone()));
            }
        }
        pins.retain(|p| p.new.as_ref().is_some_and(|n| n.0 != p.launch || n.1 != p.exe));
        let news = !pins.is_empty();
        *DONE.lock().unwrap() = pins;
        BUSY.store(false, Release);
        if news { unsafe { PostMessageW(bar as _, M_PINS, 0, 0); } }
    }).is_ok();
    if !ok { BUSY.store(false, Release) }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OLD: &str = "C:\\Program Files\\WindowsApps\\Acme_1.2.0.0_x64__abc123\\app\\Acme.exe";
    const NEW: &str = "C:\\Program Files\\WindowsApps\\Acme_1.3.0.0_x64__abc123\\app\\acme.exe";
    #[test]
    fn an_update_keeps_the_same_app() {
        assert!(same(OLD, OLD, NEW));
        assert!(same("shell:AppsFolder\\Acme_abc123!App", "", NEW));
        assert!(same("shell:AppsFolder\\Acme_abc123!App", OLD, NEW));
        assert!(!same(OLD, OLD, &NEW.replace("acme.exe", "helper.exe")));
        assert!(!same(OLD, OLD, &NEW.replace("abc123", "zzz")));
        assert!(!same("C:\\a.exe", "C:\\a.exe", "C:\\b.exe"));
        assert!(!same("", "", "C:\\b.exe"));
    }
    #[test]
    fn a_missing_version_folder_finds_the_next_one() {
        let d = std::env::temp_dir().join(format!("plume-pkg-{}", std::process::id()));
        for v in ["version-aa1", "version-bb2", "other-3"] { std::fs::create_dir_all(d.join(v)).unwrap() }
        std::fs::write(d.join("version-bb2\\x.exe"), "").unwrap();
        std::fs::write(d.join("other-3\\x.exe"), "").unwrap();
        let old = d.join("version-aa1\\x.exe").to_string_lossy().into_owned();
        let got = moved("x.lnk", &old).unwrap();
        assert!(got.0.ends_with("version-bb2\\x.exe") && got.0 == got.1, "{got:?}");
        assert!(moved("x.lnk", &got.1).is_none());
        // A folder without a version in its name is never swapped for its neighbor.
        assert!(moved("y.lnk", &d.join("plain\\x.exe").to_string_lossy()).is_none());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_renamed_or_moved_program_is_found_again() {
        let d = std::env::temp_dir().join(format!("plume-ren-{}", std::process::id()));
        let at = |p: &str| d.join(p).to_string_lossy().into_owned();
        for v in ["open", "new place", "multi", "solo"] { std::fs::create_dir_all(d.join(v)).unwrap() }
        for f in ["open\\opencode-desktop.exe", "open\\opencode-cli.exe", "new place\\thing.exe", "multi\\alpha.exe", "multi\\beta.exe", "solo\\tool-desktop.exe", "solo\\tool-cli.exe", "solo\\unins000.exe"] { std::fs::write(d.join(f), "").unwrap() }
        let l = |n: &str, t: &str, a: &str| Link { file: format!("C:\\Start\\{n}.lnk"), target: at(t), args: a.into() };
        let all = [l("Uninstall OpenCode", "open\\opencode-cli.exe", ""), l("OpenCode", "open\\opencode-desktop.exe", ""), l("Thing", "new place\\thing.exe", ""), l("Alpha", "multi\\alpha.exe", ""), l("Beta", "multi\\beta.exe", ""), l("Mail", "multi\\beta.exe", "--app=mail"), l("Dead", "nowhere\\dead.exe", "")];
        let go = |n: &str, e: &str| search(n, &at(e), &at(e), &all).map(|x| x.0);
        let lnk = |n: &str| Some(format!("C:\\Start\\{n}.lnk"));
        assert_eq!(go("OpenCode", "open\\OpenCode.exe"), lnk("OpenCode"));
        assert_eq!(go("Some title", "open\\OpenCode.exe"), lnk("OpenCode"));
        assert_eq!(go("Thing", "old place\\thing-old.exe"), lnk("Thing"));
        assert_eq!(go("tool", "solo\\tool.exe"), Some(at("solo\\tool-desktop.exe")));
        // Two equal candidates, a shortcut that is dead too, and an app that is simply not there any more.
        assert_eq!(go("Gamma", "multi\\gamma.exe"), None);
        assert_eq!(go("Dead", "nowhere\\dead0.exe"), None);
        assert_eq!(go("Gone", "gone\\gone.exe"), None);
        assert_eq!(anchor("Mail", &at("multi\\beta.exe"), &all).map(|l| l.name()), Some("beta".into()));
        assert!(gone(&at("open\\OpenCode.exe")) && !gone(&at("open\\opencode-cli.exe")) && !gone("shell:AppsFolder\\x"));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn every_installed_store_program_resolves() {
        // Windows Calculator is there on practically every PC, but not on build servers.
        let Some(full) = current("Microsoft.WindowsCalculator_8wekyb3d8bbwe") else { return };
        let old = "C:\\Program Files\\WindowsApps\\Microsoft.WindowsCalculator_1.0.0.0_x64__8wekyb3d8bbwe\\CalculatorApp.exe";
        let (l, e) = moved(old, old).unwrap();
        assert_eq!(l, "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
        assert!(e.contains(&full) && Path::new(&e).exists(), "{e}");
    }
}

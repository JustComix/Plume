//! Installs and removes Plume for the current user. The setup file is Plume itself under another name.
use crate::win::*;
use crate::{com, settings, wins};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::Duration;

const TEST: bool = cfg!(feature = "test-input");
const NAME: &str = if TEST { "PlumeTest" } else { "Plume" };
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// Everything Plume ever writes beside itself.
const FILES: &[&str] = &["Plume.old.exe", "Plume.failed.exe", "plume.ini", "plume.ini.tmp", settings::DAMAGED, "native.state", "plume.log", "Plume.new", "update.state", "files.state"];
/// Names for an old version that still runs, such as in an open file explorer.
const OLD: [&str; 6] = ["Plume.old.exe", "Plume.old2.exe", "Plume.old3.exe", "Plume.old4.exe", "Plume.old5.exe", "Plume.old6.exe"];
/// Clears away old versions that are no longer in use.
pub fn tidy() { for f in OLD.iter().chain(&["Plume.failed.exe"]) { let _ = std::fs::remove_file(settings::dir().join(f)); } }
/// The first of those names that is free, or can be made free.
fn aside(dir: &Path) -> PathBuf { OLD.iter().map(|n| dir.join(n)).find(|p| std::fs::remove_file(p).is_ok() || !p.exists()).unwrap_or(dir.join(OLD[0])) }

fn uninst() -> String { format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{NAME}") }
fn env(k: &str) -> PathBuf { PathBuf::from(std::env::var(k).unwrap_or_default()) }
fn home() -> PathBuf { env("LOCALAPPDATA").join("Programs").join(NAME) }
fn menu() -> PathBuf { env("APPDATA").join("Microsoft\\Windows\\Start Menu\\Programs").join(NAME) }
fn quiet() -> bool { std::env::args().any(|a| a.eq_ignore_ascii_case("/S")) }
fn say(text: &str, title: &str, style: u32) -> bool {
    quiet() || unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), style | MB_SETFOREGROUND) == IDOK }
}
fn same(a: &Path, b: &Path) -> bool { a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()) }

// ---- starting at sign-in ----

fn escape(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") }
/// Whether Plume starts at sign-in.
pub fn starts() -> bool { com::get_task(NAME).is_some() || reg_get_str(RUN, NAME).is_some() }
/// Windows holds back ordinary startup apps until the desktop has settled. A sign-in task starts right away.
pub fn set_start(on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let e = exe.display().to_string();
    if on {
        let user = escape(&format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default()));
        let dir = exe.parent().map(|d| d.display().to_string()).unwrap_or_default();
        let xml = format!(r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Description>Starts Plume when you sign in.</Description></RegistrationInfo>
<Triggers><LogonTrigger><UserId>{user}</UserId></LogonTrigger></Triggers>
<Principals><Principal id="A"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>4</Priority></Settings>
<Actions Context="A"><Exec><Command>"{}"</Command><Arguments>--startup</Arguments><WorkingDirectory>{}</WorkingDirectory></Exec></Actions>
</Task>"#, escape(&e), escape(&dir));
        // Where tasks are not allowed, the ordinary startup list still works.
        if !com::set_task(NAME, Some(&xml)) { reg_str(RUN, NAME, &format!("\"{e}\"")); return }
    } else { com::set_task(NAME, None); }
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(NAME).as_ptr()); }
}
/// Moves an entry made by an older version to the faster kind, unless it was switched off in Task Manager.
pub fn upgrade_start() {
    let Ok(exe) = std::env::current_exe() else { return };
    if !reg_get_str(RUN, NAME).is_some_and(|v| same(Path::new(v.trim_matches('"')), &exe)) { return }
    let (mut b, mut n) = ([0u8; 12], 12u32);
    let k = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
    unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(k).as_ptr(), wide(NAME).as_ptr(), RRF_RT_REG_BINARY, null_mut(), b.as_mut_ptr() as _, &mut n); }
    if b[0] & 1 == 0 { set_start(true) }
}

/// True for a file such as "Plume-Setup.exe" or "Plume-Setup (1).exe".
pub fn is_setup() -> bool { std::env::current_exe().ok().and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase().contains("setup"))).unwrap_or(false) }

/// Closes the icon editors, one for each app at most, and waits until they are gone: while one runs, Plume.exe cannot be deleted.
fn close_editors() {
    let mut all: Vec<(u32, HANDLE)> = vec![];
    for _ in 0..40 {
        let mut h = null_mut();
        for _ in 0..200 {
            unsafe {
                h = FindWindowExW(null_mut(), h, wide(ICON).as_ptr(), std::ptr::null());
                if h.is_null() { break }
                let mut id = 0;
                GetWindowThreadProcessId(h, &mut id);
                if !all.iter().any(|p| p.0 == id) { let p = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, id); if !p.is_null() { all.push((id, p)) } }
                // A window for choosing a picture has to go first, or its editor stays behind without a window.
                let top = GetLastActivePopup(h);
                PostMessageW(if top.is_null() { h } else { top }, WM_CLOSE, 0, 0);
            }
        }
        all.retain(|p| unsafe { WaitForSingleObject(p.1, 0) == WAIT_TIMEOUT || { CloseHandle(p.1); false } });
        if all.is_empty() { return }
        std::thread::sleep(Duration::from_millis(100));
    }
    // One that hangs has nothing to lose: icons are only written by its Save button.
    for (_, p) in all { unsafe { TerminateProcess(p, 1); WaitForSingleObject(p, 1000); CloseHandle(p); } }
}
/// Closes a running bar and settings window, and waits for the Windows taskbar to come back.
fn stop() -> bool {
    for _ in 0..80 {
        close_editors();
        let (b, s) = unsafe { (FindWindowW(wide(BAR).as_ptr(), std::ptr::null()), FindWindowW(wide(SETTINGS).as_ptr(), std::ptr::null())) };
        if b.is_null() && s.is_null() { std::thread::sleep(Duration::from_millis(300)); return true }
        unsafe { if !b.is_null() { PostMessageW(b, M_QUIT, 0, 0); } if !s.is_null() { PostMessageW(s, WM_CLOSE, 0, 0); } }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Closes the file explorer. A window that still copies or moves files stays until it is done.
fn stop_files() -> bool {
    for i in 0..80 {
        let v = crate::files::windows();
        if v.is_empty() { std::thread::sleep(Duration::from_millis(if i > 0 { 500 } else { 0 })); return true }
        if i % 20 == 0 { for h in v { unsafe { PostMessageW(h as _, WM_CLOSE, 0, 0); } } }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

pub fn install() {
    com::init();
    let (dir, exe) = (home(), home().join("Plume.exe"));
    let ask = if exe.exists() { concat!("Update Plume to version ", env!("CARGO_PKG_VERSION"), "?\n\nYour settings stay as they are.") } else {
        "Install Plume?\n\nPlume replaces the Windows taskbar with its own. To get the Windows one back, right-click an empty part of the bar and choose Quit Plume.\n\nIt installs for your account only and does not need administrator rights."
    };
    if !say(ask, "Plume Setup", MB_OKCANCEL) { return }
    if !stop() { say("Plume is still running. Quit it, then run Setup again.", "Plume Setup", MB_ICONWARNING); return }
    if let Err(e) = copy(&dir, &exe) { say(&format!("Plume could not be installed.\n\n{e}"), "Plume Setup", MB_ICONERROR); return }
    let _ = std::fs::create_dir_all(menu());
    com::make_lnk(&menu().join("Plume.lnk"), &exe, "", "Taskbar, dock and Start menu");
    com::make_lnk(&menu().join("Restore Windows taskbar.lnk"), &exe, "--restore", "Brings the Windows taskbar back if Plume was force-closed");
    let k = uninst();
    let q = format!("\"{}\"", exe.display());
    for (n, v) in [("DisplayName", NAME.to_string()), ("DisplayVersion", env!("CARGO_PKG_VERSION").into()), ("DisplayIcon", exe.display().to_string()), ("InstallLocation", dir.display().to_string()), ("UninstallString", format!("{q} --uninstall")), ("QuietUninstallString", format!("{q} --uninstall /S"))] { reg_str(&k, n, &v) }
    for (n, v) in [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", std::fs::metadata(&exe).map_or(0, |m| m.len() / 1024) as u32)] { reg_set(&k, n, v); }
    let _ = std::process::Command::new(&exe).current_dir(&dir).spawn();
}
fn copy(dir: &Path, exe: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let data = std::fs::read(std::env::current_exe()?)?;
    let tmp = dir.join("Plume.new");
    std::fs::write(&tmp, data)?;
    // The old copy can stay locked for a moment after it quits.
    for _ in 0..20 { if std::fs::rename(&tmp, exe).is_ok() { return Ok(()) } std::thread::sleep(Duration::from_millis(150)) }
    // An open file explorer may run for hours. It keeps its old copy under another name.
    let old = aside(dir);
    if std::fs::rename(exe, &old).is_ok() {
        if std::fs::rename(&tmp, exe).is_ok() { return Ok(()) }
        let _ = std::fs::rename(&old, exe);
    }
    let r = std::fs::rename(&tmp, exe);
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

/// Puts a downloaded, already checked version in place of the running copy and restarts it. Only Plume.exe changes.
/// Windows lets a running program be renamed, so the old version stays at hand until the new one is up.
pub fn swap(data: &[u8], version: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = settings::dir();
    let (new, old) = (dir.join("Plume.new"), aside(&dir));
    let start = || std::process::Command::new(&exe).current_dir(&dir).spawn();
    let up = || unsafe { !FindWindowW(wide(BAR).as_ptr(), std::ptr::null()).is_null() };
    // A running program cannot be deleted, but it can be renamed out of the way. The bar clears it at its next start.
    let back = || -> bool {
        if std::fs::remove_file(&exe).is_err() && exe.exists() {
            let bad = dir.join("Plume.failed.exe");
            let _ = std::fs::remove_file(&bad);
            let _ = std::fs::rename(&exe, &bad);
        }
        !exe.exists() && std::fs::rename(&old, &exe).is_ok()
    };
    std::fs::write(&new, data).map_err(|e| format!("The new version could not be saved. {e}"))?;
    if let Err(e) = std::fs::rename(&exe, &old) { let _ = std::fs::remove_file(&new); return Err(format!("The old version could not be set aside. {e}")) }
    if let Err(e) = std::fs::rename(&new, &exe) { back(); let _ = std::fs::remove_file(&new); return Err(format!("The new version could not be put in place. {e}")) }
    if !stop() { back(); return Err("Plume did not close.".into()) }
    let mut child = start();
    if let Ok(c) = &mut child {
        for _ in 0..150 {
            std::thread::sleep(Duration::from_millis(100));
            if c.try_wait().is_ok_and(|x| x.is_some()) { break }
            if up() {
                // Up is not enough: it also has to stay up.
                std::thread::sleep(Duration::from_millis(1500));
                if !up() || c.try_wait().is_ok_and(|x| x.is_some()) { break }
                if same(&dir, &home()) {
                    let k = uninst();
                    if reg_get_str(&k, "DisplayVersion").is_some() { reg_str(&k, "DisplayVersion", version); reg_set(&k, "EstimatedSize", (data.len() / 1024) as u32); }
                }
                return Ok(())
            }
        }
        let _ = c.kill();
        let _ = c.wait();
    }
    wins::restore_native();
    // A settings window of the new version would keep running without its bar.
    unsafe { let h = FindWindowW(wide(SETTINGS).as_ptr(), std::ptr::null()); if !h.is_null() { PostMessageW(h, WM_CLOSE, 0, 0); } }
    close_editors();
    if !back() { return Err("The new version did not start, and the old one could not be put back. Run Plume-Setup.exe again to repair it. Your settings are safe.".into()) }
    let _ = start();
    Err("The new version did not start, so the old one is back.".into())
}

pub fn uninstall() {
    let dir = settings::dir();
    // Only ever removes what Setup put in place, never a copy kept somewhere else.
    if !same(&dir, &home()) { say("This copy was not installed by Setup. To remove it, quit Plume and delete its folder.", "Plume", MB_ICONINFORMATION); return }
    if !say("Remove Plume, along with its settings and your saved themes?", "Uninstall Plume", MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2) { return }
    if !stop_files() { say("Plume Files is still busy with your files. Let it finish, then try again.", "Uninstall Plume", MB_ICONWARNING); return }
    if !stop() { say("Plume is still running. Quit it, then try again.", "Uninstall Plume", MB_ICONWARNING); return }
    wins::restore_native();
    let _ = std::fs::remove_file(menu().join("Plume.lnk"));
    let _ = std::fs::remove_file(menu().join("Restore Windows taskbar.lnk"));
    let _ = std::fs::remove_dir(menu());
    let exe = dir.join("Plume.exe");
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, wide(&uninst()).as_ptr());
        // Leave the startup entry alone if it starts a different copy.
        if reg_get_str(RUN, NAME).is_some_and(|v| same(Path::new(v.trim_matches('"')), &exe)) { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(NAME).as_ptr()); }
        if com::get_task(NAME).is_some_and(|x| x.to_lowercase().contains(&escape(&exe.to_string_lossy()).to_lowercase())) { com::set_task(NAME, None); }
    }
    tidy();
    // Unchanged copies out of zip files do not stay behind either.
    crate::zipdir::sweep(Duration::ZERO);
    let _ = std::fs::remove_dir(std::env::temp_dir().join("Plume Files"));
    for f in FILES { let _ = std::fs::remove_file(dir.join(f)); }
    for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() { let n = f.file_name().to_string_lossy().to_lowercase(); if n.starts_with("plume.ini.") && n.ends_with(".tmp") { let _ = std::fs::remove_file(f.path()); } }
    for d in ["pins", "themes"] { let _ = std::fs::remove_dir_all(dir.join(d)); }
    crate::looks::clear(&dir.join("icons"));
    say("Plume was removed.", "Uninstall Plume", MB_ICONINFORMATION);
    // A running program cannot delete itself, so a hidden command does it a moment later. The folder goes only if it is empty.
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd.exe").raw_arg("/D /C \"ping -n 3 127.0.0.1 >nul & del /F /Q \"%PLUME_EXE%\" & rmdir \"%PLUME_DIR%\"\"")
        .env("PLUME_EXE", &exe).env("PLUME_DIR", &dir).current_dir(std::env::temp_dir()).creation_flags(0x08000000).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A file explorer left open keeps its program file locked. Updating must still work, more than once.
    #[test]
    fn a_running_copy_does_not_block_updates() {
        let dir = std::env::temp_dir().join(format!("plume-aside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Plume.exe");
        let ping = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("System32\\ping.exe");
        let run = || std::process::Command::new(&exe).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::fs::copy(&ping, &exe).unwrap();
        let mut a = run();
        assert_eq!(aside(&dir), dir.join(OLD[0]));
        copy(&dir, &exe).unwrap();
        assert!(dir.join(OLD[0]).exists() && std::fs::metadata(&exe).unwrap().len() > 100_000 && a.try_wait().unwrap().is_none());
        // The first old copy still runs, so the next one needs another name.
        assert_eq!(aside(&dir), dir.join(OLD[1]));
        std::fs::copy(&ping, &exe).unwrap();
        let mut b = run();
        copy(&dir, &exe).unwrap();
        assert!(dir.join(OLD[1]).exists() && !dir.join("Plume.new").exists());
        for c in [&mut a, &mut b] { let _ = c.kill(); let _ = c.wait(); }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

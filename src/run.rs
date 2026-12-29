//! Starts and stops the scripts behind launcher widgets, and works out whether they are running.
//! Only files the user picked in settings are ever started, and only on a click. It finds a running script by looking at
//! the processes, so scripts started by hand, or before Plume was restarted, show up and can be stopped too.
use crate::win::*;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Threading::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum St { Off, Starting, On, Stopping, Failed }
/// What a widget shows about one script. `mins` is how long it has been running.
#[derive(Clone, Debug, PartialEq)]
pub struct Run { pub path: String, pub st: St, pub mins: u64 }

/// `hold` means a start or stop is under way. `ours` is when Plume started it. `ready` is the process already seen working.
struct Job { run: Run, hold: bool, ours: Option<Instant>, ready: u32 }
struct Jobs { all: Vec<Job>, on: bool }
static JOBS: Mutex<Jobs> = Mutex::new(Jobs { all: vec![], on: false });
static WAKE: Condvar = Condvar::new();

pub fn states() -> Vec<Run> { JOBS.lock().unwrap().all.iter().map(|j| j.run.clone()).collect() }
fn tell(bar: H) { unsafe { PostMessageW(bar as _, M_WIDGET, 0, 0); } }
fn is_script(path: &str) -> bool { let p = path.to_lowercase(); p.ends_with(".bat") || p.ends_with(".cmd") }

/// Watches these scripts. The thread exists only while there is something to watch.
pub fn want(paths: &[&str], bar: H) {
    let mut g = JOBS.lock().unwrap();
    g.all.retain(|j| j.hold || paths.contains(&j.run.path.as_str()));
    for p in paths { if !g.all.iter().any(|j| j.run.path == *p) { g.all.push(Job { run: Run { path: p.to_string(), st: St::Off, mins: 0 }, hold: false, ours: None, ready: 0 }) } }
    if g.on || g.all.is_empty() { return }
    g.on = std::thread::Builder::new().stack_size(256 << 10).spawn(move || watch(bar)).is_ok();
}

fn watch(bar: H) {
    loop {
        let ask: Vec<(String, u32)> = {
            let mut g = JOBS.lock().unwrap();
            if g.all.is_empty() { g.on = false; return }
            g.all.iter().map(|j| (j.run.path.clone(), j.ready)).collect()
        };
        let snap = snapshot();
        let seen: Vec<_> = ask.into_iter().map(|(p, ready)| { let s = look(&p, &snap, ready); (p, s) }).collect();
        let mut g = JOBS.lock().unwrap();
        let mut news = false;
        for (p, s) in seen {
            let Some(j) = g.all.iter_mut().find(|j| j.run.path == p && !j.hold) else { continue };
            let fresh = j.ours.is_some_and(|t| t.elapsed().as_secs() < 3);
            let now = Run { st: next(j.run.st, s.as_ref().map(|s| s.ready), fresh), mins: s.as_ref().map_or(0, |s| s.age / 60), path: p };
            j.ready = s.filter(|s| s.ready).map_or(0, |s| s.root);
            if now != j.run { j.run = now; news = true }
        }
        if news { tell(bar) }
        let quick = g.all.iter().any(|j| matches!(j.run.st, St::Starting | St::Stopping));
        drop(WAKE.wait_timeout(g, Duration::from_millis(if quick { 500 } else { 2000 })));
    }
}

/// `seen` is None when it is not running, otherwise whether it is ready. `fresh` means Plume started it a moment ago.
fn next(was: St, seen: Option<bool>, fresh: bool) -> St {
    match (seen, was) {
        (Some(true), _) => St::On,
        (Some(false), _) => St::Starting,
        (None, St::Starting) if fresh => St::Starting,
        (None, St::Starting | St::Failed) => St::Failed,
        _ => St::Off,
    }
}

/// Stops every script in `stop`, waits until they are gone, then starts `start`.
pub fn switch(stop: Vec<String>, start: Option<String>, show: bool, bar: H) {
    {
        let mut g = JOBS.lock().unwrap();
        if g.all.iter().any(|j| j.hold && (stop.contains(&j.run.path) || start.as_ref() == Some(&j.run.path))) { return }
        for j in &mut g.all {
            if start.as_ref() == Some(&j.run.path) { j.run.st = St::Starting }
            else if !stop.contains(&j.run.path) { continue }
            else { j.run.st = if matches!(j.run.st, St::On | St::Starting) { St::Stopping } else { St::Off } }
            (j.hold, j.ours, j.ready, j.run.mins) = (true, None, 0, 0);
        }
    }
    std::thread::spawn(move || {
        for p in &stop { kill(p) }
        let ok = start.as_ref().map(|p| spawn(p, show));
        let mut g = JOBS.lock().unwrap();
        for j in &mut g.all {
            if start.as_ref() == Some(&j.run.path) {
                if ok == Some(true) { j.ours = Some(Instant::now()) } else { j.run.st = St::Failed }
            } else if stop.contains(&j.run.path) { j.run.st = St::Off } else { continue }
            j.hold = false;
        }
        drop(g);
        WAKE.notify_all();
        tell(bar);
    });
}

fn spawn(path: &str, show: bool) -> bool {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut c = Command::new(path);
    if let Some(d) = std::path::Path::new(path).parent() { c.current_dir(d); }
    if show { c.creation_flags(CREATE_NEW_CONSOLE); }
    // Without a window nobody could answer a "Press any key", so give it an empty input and it ends by itself.
    else { c.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()); }
    c.spawn().is_ok()
}

// ---- processes ----

struct Proc { id: u32, parent: u32, exe: String }
struct Seen { root: u32, age: u64, ready: bool }

fn snapshot() -> Vec<Proc> {
    let mut v = vec![];
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if s == INVALID_HANDLE_VALUE { return v }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(s, &mut e);
        while ok != 0 { v.push(Proc { id: e.th32ProcessID, parent: e.th32ParentProcessID, exe: unwide(&e.szExeFile).to_lowercase() }); ok = Process32NextW(s, &mut e) }
        CloseHandle(s);
    }
    v
}
fn with<T>(id: u32, access: u32, f: impl FnOnce(HANDLE) -> Option<T>) -> Option<T> {
    unsafe { let h = OpenProcess(access, 0, id); if h.is_null() { return None } let r = f(h); CloseHandle(h); r }
}
fn ticks(f: FILETIME) -> u64 { (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64 }
fn born(id: u32) -> Option<u64> {
    with(id, PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe { let mut t: [FILETIME; 4] = std::mem::zeroed(); let p = t.as_mut_ptr(); (GetProcessTimes(h, p, p.add(1), p.add(2), p.add(3)) != 0).then(|| ticks(t[0])) })
}
fn age(born: u64) -> u64 { unsafe { let mut n: FILETIME = std::mem::zeroed(); windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut n); ticks(n).saturating_sub(born) / 10_000_000 } }
fn command_line(id: u32) -> Option<String> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
    with(id, PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe {
        // A UNICODE_STRING header followed by its text.
        let mut b = vec![0u64; 8300];
        let mut n = 0;
        if NtQueryInformationProcess(h, ProcessCommandLineInformation, b.as_mut_ptr() as _, (b.len() * 8) as u32, &mut n) < 0 { return None }
        let u = &*(b.as_ptr() as *const UNICODE_STRING);
        if u.Buffer.is_null() { return None }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(u.Buffer, u.Length as usize / 2)))
    })
}
fn image(id: u32) -> Option<String> {
    with(id, PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe { let (mut b, mut n) = ([0u16; 1024], 1024); (QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n) != 0).then(|| unwide(&b)) })
}

/// The processes that are the script itself: the command prompt running it, or the program.
fn roots(path: &str, snap: &[Proc]) -> Vec<u32> {
    let p = path.to_lowercase();
    let file = p.rsplit('\\').next().unwrap_or(&p);
    let script = is_script(path);
    snap.iter().filter(|q| if script { q.exe == "cmd.exe" && command_line(q.id).is_some_and(|c| c.to_lowercase().contains(&p)) } else { q.exe == file && image(q.id).is_some_and(|i| i.to_lowercase() == p) }).map(|q| q.id).collect()
}
/// The roots and everything they started. Windows reuses process numbers, so a child must be younger than its parent.
fn tree(roots: &[u32], snap: &[Proc]) -> Vec<u32> {
    let mut v = roots.to_vec();
    let mut i = 0;
    while i < v.len() {
        let (id, t) = (v[i], born(v[i]));
        for c in snap.iter().filter(|c| c.parent == id && c.id != 0) { if !v.contains(&c.id) && t.is_some() && born(c.id) >= t { v.push(c.id) } }
        i += 1;
    }
    v
}
fn look(path: &str, snap: &[Proc], ready: u32) -> Option<Seen> {
    let r = roots(path, snap);
    let (root, t) = r.iter().filter_map(|r| born(*r).map(|t| (*r, t))).max_by_key(|x| x.1)?;
    let (all, age) = (tree(&r, snap), age(t));
    // A command prompt with nothing left under it has finished and is only waiting for a key.
    let works = all.iter().any(|id| !r.contains(id) && snap.iter().any(|p| p.id == *id && !matches!(p.exe.as_str(), "conhost.exe" | "openconsole.exe")));
    if is_script(path) && !works && age >= 3 { return None }
    let ready = ready == root || match port(&all.into_iter().collect()) { Some(p) => answers(p, age > 60), None => age >= 15 };
    Some(Seen { root, age, ready })
}
fn kill(path: &str) {
    // Again, in case something was being started just then.
    for _ in 0..3 {
        let snap = snapshot();
        let all = tree(&roots(path, &snap), &snap);
        if all.is_empty() { return }
        unsafe {
            let h: Vec<HANDLE> = all.iter().map(|id| OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, *id)).filter(|h| !h.is_null()).collect();
            for h in &h { TerminateProcess(*h, 1); }
            for h in &h { WaitForSingleObject(*h, 5000); CloseHandle(*h); }
        }
    }
}

/// The port one of these processes takes connections on.
fn port(ids: &HashSet<u32>) -> Option<u16> {
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    unsafe {
        let mut n = 0u32;
        GetExtendedTcpTable(std::ptr::null_mut(), &mut n, 0, 2, TCP_TABLE_OWNER_PID_LISTENER, 0);
        let mut b = vec![0u32; n as usize / 4 + 256];
        n = (b.len() * 4) as u32;
        if GetExtendedTcpTable(b.as_mut_ptr() as _, &mut n, 0, 2, TCP_TABLE_OWNER_PID_LISTENER, 0) != 0 { return None }
        let rows = std::slice::from_raw_parts(b.as_ptr().add(1) as *const MIB_TCPROW_OWNER_PID, b[0] as usize);
        rows.iter().find(|r| ids.contains(&r.dwOwningPid)).map(|r| u16::from_be(r.dwLocalPort as u16))
    }
}
/// Asks the server on this computer whether it is ready. Model servers answer 503 while they load.
fn answers(port: u16, late: bool) -> bool {
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)) else { return late };
    let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = s.write_all(b"GET /health HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n");
    let mut b = [0u8; 16];
    match s.read(&mut b) { Ok(n) if n > 0 => !b[..n].windows(4).any(|w| w == b" 503"), _ => late }
}

/// Lets the user pick scripts. Returns full paths.
pub fn pick(owner: H) -> Vec<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    unsafe {
        let mut b = vec![0u16; 32_000];
        let filter = wide("Scripts and programs\0*.bat;*.cmd;*.exe\0");
        let title = wide("Choose what to start");
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = owner as _;
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = b.as_mut_ptr();
        o.nMaxFile = b.len() as u32;
        o.lpstrTitle = title.as_ptr();
        o.Flags = OFN_EXPLORER | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut o) == 0 { return vec![] }
        // One file comes as a full path, several as the folder followed by each name.
        let mut p = b.split(|c| *c == 0).take_while(|s| !s.is_empty()).map(String::from_utf16_lossy);
        let first = p.next().unwrap_or_default();
        let rest: Vec<String> = p.map(|f| format!("{}\\{f}", first.trim_end_matches('\\'))).collect();
        if rest.is_empty() { vec![first] } else { rest }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn states_follow_the_process() {
        assert_eq!(next(St::Off, Some(false), false), St::Starting);
        assert_eq!(next(St::Starting, Some(true), false), St::On);
        assert_eq!(next(St::Starting, None, true), St::Starting);
        assert_eq!(next(St::Starting, None, false), St::Failed);
        assert_eq!(next(St::Failed, None, false), St::Failed);
        assert_eq!(next(St::On, None, false), St::Off);
    }
    #[test]
    fn a_script_is_found_and_stopped_with_everything_it_started() {
        let d = std::env::temp_dir().join(format!("plume run & test {}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (a, b) = (d.join("Go (Fast).bat"), d.join("Go.bat"));
        for f in [&a, &b] { std::fs::write(f, "@echo off\r\nping -n 40 127.0.0.1 >nul\r\npause\r\n").unwrap() }
        let (a, b) = (a.to_string_lossy().to_string(), b.to_string_lossy().to_string());
        assert!(spawn(&a, false));
        std::thread::sleep(Duration::from_millis(700));
        let s = snapshot();
        let all = tree(&roots(&a, &s), &s);
        assert!(s.iter().any(|p| all.contains(&p.id) && p.exe == "ping.exe"));
        assert!(look(&a, &s, 0).is_some_and(|x| !x.ready));
        assert!(look(&b, &s, 0).is_none());
        kill(&b);
        assert!(look(&a, &snapshot(), 0).is_some());
        kill(&a);
        let s = snapshot();
        assert!(look(&a, &s, 0).is_none() && !s.iter().any(|p| all.contains(&p.id)));
        std::fs::remove_dir_all(&d).unwrap();
    }
}

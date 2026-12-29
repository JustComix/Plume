//! The file explorer's side of Windows: reading folders, icons, file actions, clipboard, drag and drop and the Windows menu.
//! Everything that can be slow runs on its own thread and answers through a channel, so the window never waits for a disk.
use crate::canvas::Image;
use crate::fmodel::*;
use crate::win::{unwide, wide, H, M_FILES};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::mem::{size_of, zeroed, ManuallyDrop};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::{implement, Interface, Ref, HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, HGLOBAL, HWND, LPARAM, LRESULT, POINT, POINTL, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::System::Com::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::*;
use windows::Win32::UI::Controls::IImageList;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging as wm;
use windows_sys::Win32::Storage::FileSystem as fs;

/// Answers from the background.
pub enum Msg {
    /// Folder contents: for which view generation, whether that is all, and what went wrong.
    List { gen: u64, items: Vec<Entry>, done: bool, err: Option<String>, zip: bool },
    /// More search results.
    Found { gen: u64, items: Vec<Entry>, done: bool, scanned: usize },
    Icon { key: IconKey, size: i32, image: Option<Image> },
    TypeName { ext: String, name: String },
    Drives(Vec<Entry>),
    Space { path: String, free: u64, total: u64 },
    /// Something in this folder changed.
    Changed(String),
    /// A file action ended.
    Done(Outcome),
    /// Open this folder in the focused view, or in a new tab.
    Go { path: String, tab: bool },
    /// The Windows menu asked for something Plume does itself, with the items that menu was opened for.
    Verb { verb: String, dir: String, paths: Vec<String>, fixed: bool },
    /// A new folder or file in `dir`, with its name.
    Made { dir: String, folder: bool, name: Result<String, String> },
    /// Search results that no longer exist.
    Gone { gen: u64, paths: HashSet<String> },
    Note(String),
    /// Something is being extracted: how far it is, or nothing when it has ended. The flag stops it.
    Busy { stop: Arc<AtomicBool>, text: Option<String> },
    /// These came out of a zip file. Goes there if the window still shows that zip.
    Out { zip: String, made: Vec<String> },
    /// Copies of files from a zip, ready for the clipboard as it was when they were asked for.
    Copied { paths: Vec<String>, turn: u32 },
}

/// Where answers go. Sending also wakes the window.
#[derive(Clone)]
pub struct Port { pub tx: Sender<Msg>, pub h: H }
impl Port {
    pub fn send(&self, m: Msg) -> bool {
        let ok = self.tx.send(m).is_ok();
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(self.h as _, M_FILES, 0, 0); }
        ok
    }
}

/// File actions that are still running. The program does not end before they do.
pub static WORKING: AtomicUsize = AtomicUsize::new(0);
struct Working;
impl Working { fn new() -> Working { WORKING.fetch_add(1, SeqCst); Working } }
impl Drop for Working { fn drop(&mut self) { WORKING.fetch_sub(1, SeqCst); } }

/// A thread that may use COM and shell objects.
fn spawn(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().stack_size(1 << 20).spawn(move || unsafe {
        let ok = OleInitialize(None).is_ok();
        f();
        if ok { OleUninitialize() }
    });
}

fn hwnd(h: H) -> HWND { HWND(h as _) }
fn why(code: u32) -> String {
    match code {
        2 | 3 => "This folder does not exist anymore.".into(),
        5 => "Windows does not let you open this folder without administrator rights.".into(),
        21 => "This drive is empty or not ready.".into(),
        53 | 67 | 1231 | 1232 => "This computer or network folder cannot be reached.".into(),
        _ => std::io::Error::from_raw_os_error(code as i32).to_string().split(" (os error").next().unwrap_or("").to_string(),
    }
}

/// Lets paths go past 260 characters.
pub fn long(p: &str) -> String {
    if p.starts_with("\\\\?\\") || p.len() < 240 { p.into() } else if let Some(r) = p.strip_prefix("\\\\") { format!("\\\\?\\UNC\\{r}") } else { format!("\\\\?\\{p}") }
}

// Folder contents

fn scan(dir: &str, mut each: impl FnMut(Entry) -> bool) -> Result<(), u32> {
    unsafe {
        let mut d: fs::WIN32_FIND_DATAW = zeroed();
        let h = fs::FindFirstFileExW(wide(&long(&join(dir, "*"))).as_ptr(), fs::FindExInfoBasic, &mut d as *mut _ as _, fs::FindExSearchNameMatch, null(), fs::FIND_FIRST_EX_LARGE_FETCH);
        if h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            // An empty drive has no entries at all, which is not a problem.
            let e = windows_sys::Win32::Foundation::GetLastError();
            return if e == 2 && is_root(dir) { Ok(()) } else { Err(e) };
        }
        loop {
            let name = unwide(&d.cFileName);
            if name != "." && name != ".." {
                let t = |f: windows_sys::Win32::Foundation::FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
                let e = Entry { key: sort_key(&name), name, attr: d.dwFileAttributes, size: (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64, time: t(d.ftLastWriteTime), full: None, free: None };
                if !each(e) { break }
            }
            if fs::FindNextFileW(h, &mut d) == 0 {
                let e = windows_sys::Win32::Foundation::GetLastError();
                fs::FindClose(h);
                return if e == 18 { Ok(()) } else { Err(e) };
            }
        }
        fs::FindClose(h);
        Ok(())
    }
}

/// Reads a folder in the background. Long ones show up in parts, ever larger, so a slow disk still shows something soon.
pub fn list(port: Port, gen: u64, path: String, sort: Sort, live: Arc<AtomicBool>) {
    spawn(move || {
        if let Some((zip, inner)) = crate::zipdir::locate(&path) {
            let r = crate::zipdir::open(&zip).and_then(|(z, fresh)| {
                if let Some(t) = crate::zipdir::left_out(z.skipped).filter(|_| fresh) { port.send(Msg::Note(t)); }
                z.list(&inner)
            });
            if !live.load(SeqCst) { return }
            let (mut items, err) = match r { Ok(v) => (v, None), Err(e) => (vec![], Some(e)) };
            items.sort_by(|a, b| compare(a, b, sort));
            port.send(Msg::List { gen, items, done: true, err, zip: true });
            return;
        }
        let start = Instant::now();
        let mut next = Duration::from_millis(120);
        let mut v: Vec<Entry> = vec![];
        let r = scan(&path, |e| {
            v.push(e);
            if v.len() % 64 == 0 {
                if !live.load(SeqCst) { return false }
                if start.elapsed() > next {
                    next = start.elapsed() * 2;
                    let mut part = v.clone();
                    part.sort_by(|a, b| compare(a, b, sort));
                    port.send(Msg::List { gen, items: part, done: false, err: None, zip: false });
                }
            }
            true
        });
        if !live.load(SeqCst) { return }
        v.sort_by(|a, b| compare(a, b, sort));
        port.send(Msg::List { gen, items: v, done: true, err: r.err().map(why), zip: false });
        space(&port, &path);
    });
}

fn space(port: &Port, path: &str) {
    unsafe {
        let (mut free, mut total) = (0u64, 0u64);
        if fs::GetDiskFreeSpaceExW(wide(&join(path, "")).as_ptr(), &mut free, &mut total, null_mut()) != 0 { port.send(Msg::Space { path: path.into(), free, total }); }
    }
}

/// Looks for names in every folder below. Links to other folders are not followed, so it cannot run in circles.
pub fn search(port: Port, gen: u64, path: String, words: String, hidden: bool, live: Arc<AtomicBool>) {
    spawn(move || {
        let words = words.to_lowercase();
        let words: Vec<&str> = words.split_whitespace().collect();
        if let Some((zip, inner)) = crate::zipdir::locate(&path) {
            let (items, scanned) = crate::zipdir::open(&zip).map(|(z, _)| z.search(&inner, &words, 20_000)).unwrap_or_default();
            if live.load(SeqCst) { port.send(Msg::Found { gen, items, done: true, scanned }); }
            return;
        }
        let (mut todo, mut batch, mut scanned, mut total) = (std::collections::VecDeque::from([path.clone()]), vec![], 0usize, 0usize);
        let mut sent = Instant::now();
        while let Some(dir) = todo.pop_front() {
            let _ = scan(&dir, |mut e| {
                scanned += 1;
                if e.hidden() && !hidden { return live.load(SeqCst) }
                let full = join(&dir, &e.name);
                if e.is_dir() && e.attr & fs::FILE_ATTRIBUTE_REPARSE_POINT == 0 { todo.push_back(full.clone()) }
                let n = e.name.to_lowercase();
                if words.iter().all(|w| matches(&n, w)) { e.full = Some(full); batch.push(e); total += 1 }
                if sent.elapsed() > Duration::from_millis(200) {
                    sent = Instant::now();
                    port.send(Msg::Found { gen, items: std::mem::take(&mut batch), done: false, scanned });
                }
                live.load(SeqCst) && total < 20_000
            });
            if !live.load(SeqCst) { return }
            if total >= 20_000 { break }
        }
        port.send(Msg::Found { gen, items: batch, done: true, scanned });
    });
}

fn known(id: &windows::core::GUID) -> Option<String> {
    unsafe { let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s }
}
/// The folders everybody has, wherever they were moved to.
pub fn home_folders() -> Vec<String> {
    [&FOLDERID_Desktop, &FOLDERID_Downloads, &FOLDERID_Documents, &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos].iter().filter_map(|g| known(g)).collect()
}

/// Lists the drives at once by letter, then fills in names and sizes as each one answers.
pub fn drives(port: Port) {
    spawn(move || unsafe {
        let mask = fs::GetLogicalDrives();
        let all: Vec<Entry> = (0..26u8).filter(|i| mask >> i & 1 == 1).map(|i| {
            let root = format!("{}:\\", (b'A' + i) as char);
            let kind = match fs::GetDriveTypeW(wide(&root).as_ptr()) { 2 => "Removable drive", 4 => "Network drive", 5 => "Disc drive", _ => "Local disk" };
            Entry { name: format!("{kind} ({}:)", (b'A' + i) as char), attr: fs::FILE_ATTRIBUTE_DIRECTORY, full: Some(root), ..Default::default() }
        }).collect();
        port.send(Msg::Drives(all.clone()));
        let all = Arc::new(Mutex::new(all));
        for i in 0..all.lock().unwrap().len() {
            let (all, port) = (all.clone(), port.clone());
            spawn(move || {
                let root = all.lock().unwrap()[i].full.clone().unwrap_or_default();
                let (mut name, mut free, mut total) = ([0u16; 262], 0u64, 0u64);
                let w = wide(&root);
                let named = fs::GetVolumeInformationW(w.as_ptr(), name.as_mut_ptr(), 262, null_mut(), null_mut(), null_mut(), null_mut(), 0) != 0;
                let sized = fs::GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, null_mut()) != 0;
                let mut a = all.lock().unwrap();
                let label = unwide(&name);
                if named && !label.is_empty() { a[i].name = format!("{label} ({})", &root[..2]) }
                if sized { a[i].size = total; a[i].free = Some(free) }
                port.send(Msg::Drives(a.clone()));
            });
        }
    });
}
pub fn removable(path: &str) -> bool { unsafe { path.as_bytes().get(1) == Some(&b':') && matches!(fs::GetDriveTypeW(wide(&format!("{}:\\", path.as_bytes()[0] as char)).as_ptr()), 2 | 5) } }

/// Tells when anything in a folder changes, until dropped.
pub struct Watch { stop: Arc<AtomicIsize> }
impl Watch {
    pub fn new(port: Port, path: String) -> Watch {
        use windows_sys::Win32::System::Threading::*;
        let ev = unsafe { CreateEventW(null(), 1, 0, null()) } as isize;
        let stop = Arc::new(AtomicIsize::new(ev));
        spawn(move || unsafe {
            // For a place in a zip, the zip itself is what can change.
            let dir = crate::zipdir::locate(&path).map_or_else(|| path.clone(), |z| parent(&z.0));
            // An open watch keeps a USB stick from being ejected, so those refresh when the window gets the focus.
            let h = if removable(&path) { windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE } else {
                fs::FindFirstChangeNotificationW(wide(&long(&dir)).as_ptr(), 0, fs::FILE_NOTIFY_CHANGE_FILE_NAME | fs::FILE_NOTIFY_CHANGE_DIR_NAME | fs::FILE_NOTIFY_CHANGE_SIZE | fs::FILE_NOTIFY_CHANGE_LAST_WRITE | fs::FILE_NOTIFY_CHANGE_ATTRIBUTES)
            };
            if h != windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
                while WaitForMultipleObjects(2, [ev as _, h].as_ptr(), 0, INFINITE) == 1 {
                    if !port.send(Msg::Changed(path.clone())) { break }
                    // A folder that changes all the time is reported a few times a second at most.
                    if WaitForSingleObject(ev as _, 200) == 0 || fs::FindNextChangeNotification(h) == 0 { break }
                }
                fs::FindCloseChangeNotification(h);
            } else { WaitForSingleObject(ev as _, INFINITE); }
            windows_sys::Win32::Foundation::CloseHandle(ev as _);
        });
        Watch { stop }
    }
}
impl Drop for Watch { fn drop(&mut self) { unsafe { windows_sys::Win32::System::Threading::SetEvent(self.stop.swap(0, SeqCst) as _); } } }

// Icons

/// Most files share the icon of their type. Programs, shortcuts, pictures and special folders have their own.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum IconKey { Folder, Ext(String), Own(String, u64), Thumb(String, u64) }

const PICTURES: [&str; 26] = ["jpg", "jpeg", "png", "gif", "bmp", "webp", "tif", "tiff", "heic", "avif", "jfif", "svg", "mp4", "mkv", "mov", "avi", "webm", "wmv", "m4v", "pdf", "psd", "dng", "cr2", "nef", "arw", "ico"];
pub fn icon_key(e: &Entry, full: &str, thumbs: bool) -> IconKey {
    if e.is_dir() {
        // Windows marks folders that carry an icon of their own as read-only or system.
        if is_root(full) || e.full.is_some() && e.key.is_empty() || (e.attr & (fs::FILE_ATTRIBUTE_READONLY | fs::FILE_ATTRIBUTE_SYSTEM) != 0 && !e.away()) { return IconKey::Own(full.into(), e.time) }
        return IconKey::Folder;
    }
    let x = e.ext();
    if e.away() { return IconKey::Ext(x) }
    if thumbs && PICTURES.contains(&x.as_str()) { return IconKey::Thumb(full.into(), e.time) }
    if ["exe", "lnk", "ico", "url", "msi", "scr", "cur", "appref-ms"].contains(&x.as_str()) { return IconKey::Own(full.into(), e.time) }
    IconKey::Ext(x)
}

/// The picture of an ordinary folder.
pub fn folder_image(size: i32) -> Option<Image> { type_icon(None, size) }
fn type_icon(ext: Option<&str>, size: i32) -> Option<Image> {
    unsafe {
        let (name, attr) = match ext { None => ("folder".to_string(), fs::FILE_ATTRIBUTE_DIRECTORY), Some(x) => (format!("file.{x}"), fs::FILE_ATTRIBUTE_NORMAL) };
        let mut i: SHFILEINFOW = zeroed();
        let w = wide(&name);
        if SHGetFileInfoW(PCWSTR(w.as_ptr()), windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(attr), Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES) == 0 { return None }
        let get = |list: i32, n: i32| -> Option<Image> {
            let l: IImageList = SHGetImageList(list).ok()?;
            let ic = l.GetIcon(i.iIcon, 1).ok()?;
            let im = Image::from_hicon(ic.0 as _, n);
            let _ = wm::DestroyIcon(ic);
            im
        };
        // 4 is 256 px, 2 is 48 px, 0 is 32 px. Types without large artwork come as a small icon in an empty square.
        get(4, 256).filter(|m| m.fills()).map(|m| m.shrink(size)).or_else(|| if size > 32 { get(2, 48) } else { get(0, 32) }.map(|m| if m.w > size { m.shrink(size) } else { m }))
    }
}
fn type_name(ext: &str) -> String {
    unsafe {
        let mut i: SHFILEINFOW = zeroed();
        let w = wide(&if ext.is_empty() { "file".into() } else { format!("file.{ext}") });
        SHGetFileInfoW(PCWSTR(w.as_ptr()), windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL, Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
        unwide(&i.szTypeName)
    }
}
fn thumb(path: &str, size: i32) -> Option<Image> {
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(wide(path).as_ptr()), None).ok()?;
        let b = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_THUMBNAILONLY | SIIGBF_RESIZETOFIT).ok()?;
        let im = Image::from_hbitmap(b.0 as _);
        let _ = DeleteObject(b.into());
        im.map(|m| if m.w > size || m.h > size { m.shrink(size) } else { m })
    }
}

/// Icon workers. The window replaces the whole list on every draw, so whatever scrolled away is not loaded for nothing.
#[derive(Clone)]
pub struct Icons { q: Arc<(Mutex<Vec<(IconKey, i32)>>, Condvar)> }
impl Icons {
    pub fn new(port: Port) -> Icons {
        let q: Arc<(Mutex<Vec<(IconKey, i32)>>, Condvar)> = Arc::default();
        // The first one only does icons by type, so a picture that takes ages never holds those up.
        for n in 0..4 {
            let (q, port) = (q.clone(), port.clone());
            spawn(move || loop {
                let quick = |k: &IconKey| matches!(k, IconKey::Folder | IconKey::Ext(_));
                let (key, size) = {
                    let mut g = q.0.lock().unwrap();
                    loop {
                        if let Some(i) = g.iter().position(|r| n > 0 || quick(&r.0)) { break g.remove(i) }
                        g = q.1.wait(g).unwrap();
                    }
                };
                let image = match &key {
                    IconKey::Folder => type_icon(None, size),
                    IconKey::Ext(x) => { if !port.send(Msg::TypeName { ext: x.clone(), name: type_name(x) }) { return } type_icon(Some(x), size) }
                    IconKey::Own(p, _) => crate::com::icon(p, size),
                    IconKey::Thumb(p, _) => thumb(p, size).or_else(|| type_icon(Some(&ext_of(p).to_lowercase()), size)),
                };
                if !port.send(Msg::Icon { key, size, image }) { return }
            });
        }
        Icons { q }
    }
    pub fn want(&self, v: Vec<(IconKey, i32)>) { *self.q.0.lock().unwrap() = v; self.q.1.notify_all() }
    /// Takes back what no worker has started on.
    pub fn waiting(&self) -> Vec<(IconKey, i32)> { std::mem::take(&mut *self.q.0.lock().unwrap()) }
}

// File actions. Windows does the work, with its own progress, conflict and permission windows.

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Copy(Vec<String>, String),
    Move(Vec<String>, String),
    Recycle(Vec<String>),
    /// Deletes for good. Windows always asks first.
    Erase(Vec<String>),
    Rename(String, String),
    /// Puts things back: from where they are now, to where they were.
    Back(Vec<(String, String)>),
}
/// How to take back the last action.
#[derive(Clone, Debug, PartialEq)]
pub struct Undo {
    pub what: String, pub job: Job,
    /// How many items of that action cannot be taken back, because they replaced or joined something.
    pub left: usize,
}
#[derive(Debug, Default)]
pub struct Outcome { pub made: Vec<String>, pub undo: Option<Undo>, pub err: Option<String>, pub undid: bool, pub stopped: bool, pub left: usize }

/// Opens a path as a shell item and makes sure Windows understood it literally. It drops trailing dots and
/// spaces, and an action on the file that is left would hit the wrong one.
fn item(path: &str) -> Result<IShellItem, String> {
    unsafe {
        let i: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide(path).as_ptr()), None).map_err(|e| format!("{}: {}", leaf(path), e.message().trim()))?;
        let back = item_path(&i).unwrap_or_default();
        if !same(&back, path) { return Err(format!("Windows cannot handle the name \"{}\" safely.", leaf(path))) }
        Ok(i)
    }
}
fn item_path(i: &IShellItem) -> Option<String> { unsafe { let p = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s } }
/// False only when it surely does not exist. A folder that cannot be read right now counts as there.
fn there(p: &str) -> bool { unsafe { fs::GetFileAttributesW(wide(&long(p)).as_ptr()) != fs::INVALID_FILE_ATTRIBUTES || !matches!(windows_sys::Win32::Foundation::GetLastError(), 2 | 3) } }
/// One form for all the ways to write the same path, for looking it up.
fn low(p: &str) -> String { p.trim_end_matches('\\').to_lowercase() }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Did { Copy, Move, Delete, Rename }
type Record = Rc<RefCell<Vec<(Did, String, Option<String>)>>>;
/// Writes down what really happened, for undo and to select the results.
#[implement(IFileOperationProgressSink)]
struct Sink { log: Record }
#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> windows::core::Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, i: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> windows::core::Result<()> { self.note(Did::Rename, i, hr, new) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, i: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> windows::core::Result<()> { self.note(Did::Move, i, hr, new) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, i: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> windows::core::Result<()> { self.note(Did::Copy, i, hr, new) }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> windows::core::Result<()> { Ok(()) }
    fn PostDeleteItem(&self, _: u32, i: Ref<IShellItem>, hr: HRESULT, new: Ref<IShellItem>) -> windows::core::Result<()> { self.note(Did::Delete, i, hr, new) }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> windows::core::Result<()> { Ok(()) }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> { Ok(()) }
    fn ResetTimer(&self) -> windows::core::Result<()> { Ok(()) }
    fn PauseTimer(&self) -> windows::core::Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> windows::core::Result<()> { Ok(()) }
}
impl Sink_Impl {
    fn note(&self, d: Did, i: Ref<IShellItem>, hr: HRESULT, new: Ref<IShellItem>) -> windows::core::Result<()> {
        if hr.is_ok() { if let Some(p) = i.as_ref().and_then(item_path) { self.log.borrow_mut().push((d, p, new.as_ref().and_then(item_path))) } }
        Ok(())
    }
}

fn plural(n: usize) -> String { if n == 1 { "1 item".into() } else { format!("{n} items") } }

/// Runs one action and waits for it. `silent` answers no questions and shows no windows; only tests use it.
pub fn act(h: H, job: &Job, silent: bool) -> Outcome {
    let mut out = Outcome::default();
    let log: Record = Default::default();
    // What was in the way before. Those are merged or replaced, and taking that back would drag older files along.
    let mut old: HashSet<String> = HashSet::new();
    // Why something could not be put back.
    let mut kept: Vec<String> = vec![];
    let r = (|| -> Result<bool, String> { unsafe {
        let say = |e: windows::core::Error| e.message().trim().to_string();
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(say)?;
        let mut flags = FOF_ALLOWUNDO.0 | FOF_NOCONFIRMMKDIR.0;
        if silent { flags |= FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0 } else if h != 0 { let _ = op.SetOwnerWindow(hwnd(h)); }
        let target = |dst: &str| item(dst);
        match job {
            Job::Copy(src, dst) | Job::Move(src, dst) => {
                let to = target(dst)?;
                let copy = matches!(job, Job::Copy(..));
                if src.iter().any(|s| within(dst, s)) { return Err("A folder cannot go inside itself.".into()) }
                let here = src.iter().all(|s| same(&parent(s), dst));
                if here && !copy { return Ok(false) }
                if here { flags |= FOF_RENAMEONCOLLISION.0 }
                for s in src {
                    let i = item(s)?;
                    let there_now = join(dst, &leaf(s));
                    if !here && there(&there_now) { old.insert(low(&there_now)); }
                    if copy { op.CopyItem(&i, &to, PCWSTR::null(), None) } else { op.MoveItem(&i, &to, PCWSTR::null(), None) }.map_err(say)?;
                }
            }
            Job::Recycle(v) | Job::Erase(v) => {
                // Where there is no Recycle Bin, Windows asks before anything is gone for good.
                if matches!(job, Job::Recycle(_)) { flags |= FOF_WANTNUKEWARNING.0 | FOFX_RECYCLEONDELETE.0 } else { flags &= !FOF_ALLOWUNDO.0 }
                for p in v {
                    if is_root(p) { return Err("A whole drive cannot be deleted here.".into()) }
                    op.DeleteItem(&item(p)?, None).map_err(say)?;
                }
            }
            Job::Rename(p, new) => {
                if let Some(e) = bad_name(new) { return Err(e.into()) }
                if is_root(p) { return Err("A drive cannot be renamed here.".into()) }
                let to = join(&parent(p), new);
                // Changing only upper and lower case is not a collision.
                if there(&to) && !same(&to, p) { return Err(format!("There already is something called \"{new}\" here.")) }
                let w = wide(new);
                op.RenameItem(&item(p)?, PCWSTR(w.as_ptr()), None).map_err(say)?;
            }
            Job::Back(v) => {
                // One item that is stuck must not hold back the others.
                let mut n = 0;
                for (from, to) in v {
                    if there(to) { kept.push(format!("There is something else called \"{}\" now.", leaf(to))); continue }
                    let w = wide(&leaf(to));
                    match item(from).and_then(|i| Ok((i, target(&parent(to))?))) {
                        Ok((i, d)) => { op.MoveItem(&i, &d, PCWSTR(w.as_ptr()), None).map_err(say)?; n += 1 }
                        Err(e) => kept.push(e),
                    }
                }
                if n == 0 { return Ok(false) }
            }
        }
        op.SetOperationFlags(FILEOPERATION_FLAGS(flags)).map_err(say)?;
        let sink: IFileOperationProgressSink = Sink { log: log.clone() }.into();
        let cookie = op.Advise(&sink).map_err(say)?;
        let r = op.PerformOperations();
        let _ = op.Unadvise(cookie);
        let stopped = op.GetAnyOperationsAborted().is_ok_and(|b| b.as_bool());
        // Windows has already shown what went wrong, or the person pressed Cancel.
        if stopped { return Ok(true) }
        r.map(|_| false).map_err(say)
    } })();
    match r { Err(e) => out.err = Some(e), Ok(s) => out.stopped = s }
    let log = log.borrow();
    let set = |v: &[String]| v.iter().map(|s| low(s)).collect::<HashSet<String>>();
    match job {
        Job::Copy(src, _) | Job::Move(src, _) => {
            // Windows reports every file inside a folder too. Only what was asked for counts.
            let (src, mut seen) = (set(src), HashSet::new());
            let done: Vec<(String, String)> = log.iter().filter(|l| l.0 != Did::Delete && src.contains(&low(&l.1))).filter_map(|l| Some((l.1.clone(), l.2.clone()?))).filter(|d| seen.insert((low(&d.0), low(&d.1)))).collect();
            // Two items with the same name that ended up in the same place: one took the place of the other, so neither is a plain new item.
            let mut times: HashMap<String, usize> = HashMap::new();
            for d in &done { *times.entry(low(&d.1)).or_default() += 1 }
            out.made = done.iter().map(|d| d.1.clone()).collect();
            let all = done.len();
            let copy = matches!(job, Job::Copy(..));
            let fresh: Vec<(String, String)> = done.into_iter().filter(|d| { let k = low(&d.1); !old.contains(&k) && times[&k] == 1 && (copy || !there(&d.0)) }).collect();
            out.left = all - fresh.len();
            if !fresh.is_empty() {
                let (n, left) = (plural(fresh.len()), out.left);
                out.undo = Some(if copy { Undo { what: format!("copying {n}"), job: Job::Recycle(fresh.into_iter().map(|f| f.1).collect()), left } }
                    else { Undo { what: format!("moving {n}"), job: Job::Back(fresh.into_iter().map(|f| (f.1, f.0)).collect()), left } });
            }
        }
        Job::Recycle(src) => {
            let src = set(src);
            let v: Vec<(String, String)> = log.iter().filter(|l| l.0 == Did::Delete && src.contains(&low(&l.1))).filter_map(|l| Some((l.2.clone()?, l.1.clone()))).collect();
            // Without a Recycle Bin, Windows deletes for good after asking.
            out.left = log.iter().filter(|l| l.0 == Did::Delete && l.2.is_none() && src.contains(&low(&l.1))).count();
            if !v.is_empty() { out.undo = Some(Undo { what: format!("deleting {}", plural(v.len())), job: Job::Back(v), left: out.left }) }
        }
        Job::Erase(src) => { let src = set(src); out.left = log.iter().filter(|l| l.0 == Did::Delete && src.contains(&low(&l.1))).count() }
        Job::Rename(p, new) => if log.iter().any(|l| l.0 == Did::Rename) {
            let now = join(&parent(p), new);
            out.undo = Some(Undo { what: "renaming".into(), job: Job::Rename(now.clone(), leaf(p)), left: 0 });
            out.made = vec![now];
        },
        Job::Back(v) => {
            // Something else may have the old name by now, so only what really moved counts.
            let moved: HashSet<String> = log.iter().filter(|l| l.0 == Did::Move).map(|l| low(&l.1)).collect();
            for (from, to) in v {
            if !moved.contains(&low(from)) || !there(to) || there(from) { continue }
            out.made.push(to.clone());
            // The Recycle Bin keeps a note next to each file about where it came from. That one is out of date now.
            if let Some(i) = from.rfind("\\$R").filter(|_| from.to_lowercase().contains("\\$recycle.bin\\")) {
                let note = format!("{}\\$I{}", &from[..i], &from[i + 3..]);
                if !note[i + 1..].contains('\\') { let _ = std::fs::remove_file(note); }
            }
        }
            let n = v.len() - out.made.len();
            if n > 0 && !out.stopped {
                let why = out.err.take().or(kept.into_iter().next()).unwrap_or_default();
                out.err = Some(format!("{} not put back. {why}", if v.len() == 1 { "It was".into() } else { format!("{n} of {} items were", v.len()) }).trim_end().to_string());
            }
        }
    }
    out
}

/// Takes an action back. Whatever did not work can be tried again.
pub fn take_back(h: H, u: &Undo, silent: bool) -> Outcome {
    let mut o = act(h, &u.job, silent);
    let job = match &u.job {
        Job::Back(v) => Job::Back(v.iter().filter(|x| there(&x.0)).cloned().collect()),
        Job::Recycle(v) => Job::Recycle(v.iter().filter(|x| there(x)).cloned().collect()),
        Job::Rename(p, _) if o.made.is_empty() && there(p) => u.job.clone(),
        _ => Job::Recycle(vec![]),
    };
    let n = match &job { Job::Back(v) => v.len(), Job::Recycle(v) => v.len(), _ => 1 };
    let what = match u.what.split_once(' ') { Some((a, _)) => format!("{a} {}", plural(n)), None => u.what.clone() };
    (o.undid, o.left) = (true, u.left);
    o.undo = (n > 0).then_some(Undo { what, job, left: u.left });
    o
}

/// Starts an action in the background.
pub fn start(port: Port, job: Job) -> Arc<AtomicBool> { work(port, move |h| act(h, &job, false)) }
pub fn start_back(port: Port, u: Undo) { work(port, move |h| take_back(h, &u, false)); }
fn work(port: Port, f: impl FnOnce(H) -> Outcome + Send + 'static) -> Arc<AtomicBool> {
    let done = Arc::new(AtomicBool::new(false));
    let (d, w) = (done.clone(), Working::new());
    spawn(move || {
        let o = f(port.h);
        drop(w);
        d.store(true, SeqCst);
        port.send(Msg::Done(o));
    });
    done
}
/// Finds out which of these no longer exist.
pub fn gone(port: Port, gen: u64, paths: Vec<String>) {
    spawn(move || { let paths: HashSet<String> = paths.into_iter().filter(|p| !there(p)).collect(); if !paths.is_empty() { port.send(Msg::Gone { gen, paths }); } });
}

/// Makes a new folder or text file in the background.
pub fn make(port: Port, dir: String, folder: bool) {
    let w = Working::new();
    spawn(move || { let name = create(&dir, if folder { "New folder" } else { "New text file.txt" }, folder); drop(w); port.send(Msg::Made { dir, folder, name }); });
}
/// Makes a folder or an empty file with a free name. Never touches something that is already there.
pub fn create(dir: &str, base: &str, folder: bool) -> Result<String, String> {
    let (stem, ext) = if folder { (base, String::new()) } else { let x = ext_of(base); (&base[..base.len() - x.len() - 1], format!(".{x}")) };
    for n in 1..1000 {
        let name = if n == 1 { base.to_string() } else { format!("{stem} ({n}){ext}") };
        let p = long(&join(dir, &name));
        let r = if folder { std::fs::create_dir(&p) } else { std::fs::OpenOptions::new().write(true).create_new(true).open(&p).map(|_| ()) };
        match r {
            Ok(_) => return Ok(name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(why(e.raw_os_error().unwrap_or(0) as u32).replace("open this folder", "add anything here")),
        }
    }
    Err("Too many items with that name.".into())
}

/// Opens files with their own programs, and folders or links to folders in Plume.
pub fn open(port: Port, paths: Vec<String>, verb: &'static str) {
    let w = Working::new();
    spawn(move || unsafe {
        let _w = w;
        let mut tab = false;
        for p in paths {
            if verb.is_empty() && (ext_of(&p).eq_ignore_ascii_case("lnk") || p.to_lowercase().starts_with("shell:")) {
                if let Some(path) = crate::com::folder_of(&p) { port.send(Msg::Go { path, tab }); tab = true; continue }
            }
            let (f, d, v) = (wide(&p), wide(&parent(&p)), wide(verb));
            let mut x: SHELLEXECUTEINFOW = zeroed();
            x.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            x.fMask = SEE_MASK_NOASYNC | if verb == "openas" { SEE_MASK_INVOKEIDLIST } else { 0 };
            x.hwnd = hwnd(port.h);
            x.lpFile = PCWSTR(f.as_ptr());
            x.lpDirectory = PCWSTR(d.as_ptr());
            if !verb.is_empty() { x.lpVerb = PCWSTR(v.as_ptr()) }
            x.nShow = 1;
            if ShellExecuteExW(&mut x).is_err() { let e = windows_sys::Win32::Foundation::GetLastError(); if e != 1223 { port.send(Msg::Note(format!("{} did not open: {}", leaf(&p), why(e)))); } }
        }
    });
}

/// What to do with things from a zip file.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Take { /// Into a new folder next to the zip.
    Beside, /// Into a folder the person chooses.
    Ask, /// Copies, to look at.
    Open(bool), /// Copies, for the clipboard.
    Copy }
/// Takes things out of a zip file in the background. A zip file itself stands for everything in it.
pub fn unzip(port: Port, paths: Vec<String>, how: Take) {
    use crate::zipdir as z;
    let (w, turn) = (Working::new(), clip_turn());
    spawn(move || {
        let _w = w;
        let stop = Arc::new(AtomicBool::new(false));
        let r = (|| -> Result<(), String> {
            let (zip, _) = paths.first().and_then(|p| z::locate(p)).ok_or("This zip file does not exist anymore.")?;
            let picks: Vec<String> = paths.iter().filter_map(|p| p.get(zip.len() + 1..)).filter(|p| !p.is_empty()).map(String::from).collect();
            let look = matches!(how, Take::Open(_) | Take::Copy);
            if matches!(how, Take::Open(_)) && paths.iter().any(|p| z::runs(p)) { return Err("Programs, scripts and links do not start from inside a zip file. Extract it first.".into()) }
            let (all, _) = z::open(&zip)?;
            // A zip from inside another one is only a copy that goes away again, so nothing is put next to it.
            let dest = if look { z::copy_room()? } else if how == Take::Ask || z::passing(&zip) { match choose_folder(port.h, &if z::passing(&zip) { String::new() } else { parent(&zip) })? { Some(d) => d, None => return Ok(()) } } else { parent(&zip) };
            // One folder stays one folder. Loose items get a folder around them, except where the person chose both the items and the place.
            let alone = if picks.is_empty() { all.only_folder().is_some() } else { picks.len() == 1 && all.is_dir(&picks[0]) };
            let stem = z::stem(&zip);
            let around = (!look && !alone && (picks.is_empty() || how != Take::Ask)).then_some(stem.as_str());
            let (word, name) = (if look { "Opening" } else { "Extracting" }, if picks.len() == 1 { leaf(&picks[0]) } else { leaf(&zip) });
            let (start, mut said) = (Instant::now(), Instant::now());
            let o = all.extract(&picks, &dest, around, &stop, &mut |done, all| {
                if start.elapsed() < Duration::from_millis(400) || said.elapsed() < Duration::from_millis(150) { return }
                said = Instant::now();
                port.send(Msg::Busy { stop: stop.clone(), text: Some(format!("{word} {name}: {} of {}", size_text(done), size_text(all.max(done)))) });
            });
            port.send(Msg::Busy { stop: stop.clone(), text: None });
            let bad = o.bad.first().map(|(n, e)| if o.bad.len() == 1 { format!("\"{n}\" could not be extracted: {e}.") } else { format!("{} items could not be extracted. The first is \"{n}\": {e}.", o.bad.len()) });
            if look {
                z::note_copies(&dest, &o.wrote);
                if o.stopped { return Ok(()) }
                if let Some(e) = o.err.or(bad) { return Err(e) }
                if how == Take::Copy { port.send(Msg::Copied { paths: o.made, turn }); return Ok(()) }
                let Take::Open(mut tab) = how else { return Ok(()) };
                let (zips, files): (Vec<String>, Vec<String>) = o.made.into_iter().partition(|p| z::is_zip(p));
                for path in zips { port.send(Msg::Go { path, tab }); tab = true }
                if files.is_empty() { return Ok(()) }
                // Read-only, so a program says so at once instead of losing changes in a copy.
                for p in &files { if let Ok(m) = std::fs::metadata(long(p)) { let mut m = m.permissions(); m.set_readonly(true); let _ = std::fs::set_permissions(long(p), m); } }
                port.send(Msg::Note("Opened as a copy to look at. To change it, extract it first.".into()));
                open(port.clone(), files, "");
                return Ok(());
            }
            let err = o.err.or_else(|| if o.stopped { Some(if o.made.is_empty() { "Stopped. Nothing was extracted.".into() } else { "Stopped. What was extracted so far is still there.".into() }) } else { bad });
            // Said every time, as the zip may be deleted next.
            let err = match (err, z::left_out(all.skipped)) { (Some(a), Some(b)) => Some(format!("{a} {b}")), (a, b) => a.or(b) };
            let undo = (!o.made.is_empty()).then(|| Undo { what: format!("extracting {}", if o.files == 1 { "1 file".into() } else { format!("{} files", o.files) }), job: Job::Recycle(o.made.clone()), left: 0 });
            if err.is_none() || !o.stopped { port.send(Msg::Out { zip, made: o.made.clone() }); }
            port.send(Msg::Done(Outcome { made: o.made, undo, err, ..Default::default() }));
            Ok(())
        })();
        if let Err(e) = r { port.send(Msg::Note(e)); }
    });
}
/// Lets the person choose a folder. Nothing when they cancel.
fn choose_folder(h: H, start: &str) -> Result<Option<String>, String> {
    unsafe {
        let say = |e: windows::core::Error| e.message().trim().to_string();
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(say)?;
        d.SetOptions(d.GetOptions().map_err(say)? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR).map_err(say)?;
        let _ = d.SetTitle(windows::core::w!("Extract to"));
        let _ = d.SetOkButtonLabel(windows::core::w!("Extract here"));
        if let Ok(i) = item(start) { let _ = d.SetFolder(&i); }
        if d.Show(Some(hwnd(h))).is_err() { return Ok(None) }
        Ok(d.GetResult().ok().and_then(|i| item_path(&i)))
    }
}

/// Runs a command that Windows wants to finish on its own thread, with a message loop.
pub fn pump(mut until: impl FnMut() -> bool) {
    unsafe {
        let mut m = zeroed();
        while !until() {
            wm::MsgWaitForMultipleObjectsEx(None, 30, windows::Win32::UI::WindowsAndMessaging::QS_ALLINPUT, wm::MWMO_INPUTAVAILABLE);
            while wm::PeekMessageW(&mut m, None, 0, 0, wm::PM_REMOVE).as_bool() {
                // The end of the program is for the main loop to see.
                if m.message == wm::WM_QUIT { return wm::PostQuitMessage(m.wParam.0 as i32) }
                let _ = wm::TranslateMessage(&m);
                wm::DispatchMessageW(&m);
            }
        }
    }
}

/// Runs something of Windows that may go on after it returns. It holds a reference to this thread for as long as it needs it, and the thread answers until then.
unsafe fn held<T>(h: H, f: impl FnOnce() -> T) -> T {
    let count = Box::leak(Box::new(0i32));
    let mut hold = None;
    if SHCreateThreadRef(count, &mut hold).is_ok() { let _ = SHSetThreadRef(hold.as_ref()); }
    let r = f();
    drop(hold.take());
    let _ = SHSetThreadRef(None);
    let c = std::sync::atomic::AtomicI32::from_ptr(count);
    let (t, mut look, mut quiet) = (Instant::now(), Instant::now(), None::<Instant>);
    pump(|| {
        if t.elapsed() < Duration::from_millis(300) { return false }
        if c.load(SeqCst) <= 0 { return true }
        // An add-on that forgets its reference must not keep a closed program alive forever.
        if look.elapsed() > Duration::from_secs(1) { look = Instant::now(); if showing() { quiet = None } else { quiet.get_or_insert_with(Instant::now); } }
        quiet.is_some_and(|q| q.elapsed() > Duration::from_secs(60)) && h != 0
    });
    r
}
/// Whether this program has any window on screen.
fn showing() -> bool {
    unsafe extern "system" fn see(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let mut p = 0;
        wm::GetWindowThreadProcessId(h, Some(&mut p));
        let mine = p == std::process::id() && wm::IsWindowVisible(h).as_bool();
        if mine { *(l.0 as *mut bool) = true }
        (!mine).into()
    }
    let mut yes = false;
    unsafe { let _ = wm::EnumWindows(Some(see), LPARAM(&mut yes as *mut bool as isize)); }
    yes
}
/// Runs something when it goes out of scope.
struct After<F: FnMut()>(F);
impl<F: FnMut()> Drop for After<F> { fn drop(&mut self) { (self.0)() } }
/// Item IDs from Windows, given back at the end.
struct Ids(Vec<*const ITEMIDLIST>);
impl Ids { unsafe fn of<'a>(paths: impl Iterator<Item = &'a String>) -> Result<Ids, String> { let mut v = Ids(vec![]); for p in paths { v.0.push(SHGetIDListFromObject(&item(p)?).map_err(|e| e.message())?) } Ok(v) } }
impl Drop for Ids { fn drop(&mut self) { for i in &self.0 { unsafe { CoTaskMemFree(Some(*i as _)) } } } }

// Clipboard and drag and drop

/// The list of files as Windows passes it between programs. Made from the names alone, so no disk or server is asked.
fn drop_list(paths: &[String]) -> Result<Vec<u8>, String> {
    let mut b: Vec<u8> = vec![];
    for n in [20u32, 0, 0, 0, 1] { b.extend(n.to_le_bytes()) }
    for p in paths {
        // Windows drops trailing dots and spaces, and the name that is left would be another file.
        if !std::path::absolute(p).is_ok_and(|a| same(&a.to_string_lossy(), p)) { return Err(format!("Windows cannot handle the name \"{}\" safely.", leaf(p))) }
        for u in p.encode_utf16().chain([0]) { b.extend(u.to_le_bytes()) }
    }
    b.extend([0, 0]);
    Ok(b)
}
fn global(b: &[u8]) -> Option<HGLOBAL> {
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, b.len()).ok()?;
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() { let _ = windows::Win32::Foundation::GlobalFree(Some(g)); return None }
        std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
        let _ = GlobalUnlock(g);
        Some(g)
    }
}
/// The names in such a list. It can come from any program, so nothing about it is taken for granted.
fn drop_names(b: &[u8]) -> Vec<String> {
    let n = |i: usize| b.get(i..i + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let Some(rest) = b.get(n(0) as usize..).filter(|_| b.len() >= 20) else { return vec![] };
    let text: Vec<u16> = if n(16) != 0 { rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() } else {
        use windows_sys::Win32::Globalization::*;
        // An old program with names in the code page of this PC.
        let end = rest.windows(2).position(|w| w == [0, 0]).map_or(rest.len(), |p| p + 2);
        let rest = &rest[..end];
        if rest.is_empty() { return vec![] }
        let mut v = vec![0u16; rest.len()];
        let k = unsafe { MultiByteToWideChar(CP_ACP, 0, rest.as_ptr(), rest.len() as i32, v.as_mut_ptr(), v.len() as i32) };
        v.truncate(k.max(0) as usize);
        v
    };
    text.split(|u| *u == 0).take_while(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}
/// What other programs get when files are dragged out.
fn data_object(paths: &[String]) -> Result<IDataObject, String> {
    unsafe {
        let g = global(&drop_list(paths)?).ok_or("There is not enough memory.")?;
        let d: IDataObject = SHCreateDataObject(None, None, None::<&IDataObject>).map_err(|e| e.message())?;
        put(&d, CF_HDROP.0, g).map_err(|e| e.message())?;
        Ok(d)
    }
}
unsafe fn put(d: &IDataObject, format: u16, g: HGLOBAL) -> windows::core::Result<()> {
    let f = FORMATETC { cfFormat: format, ptd: null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    let m = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: g }, pUnkForRelease: ManuallyDrop::new(None) };
    d.SetData(&f, &m, true).inspect_err(|_| { let _ = windows::Win32::Foundation::GlobalFree(Some(g)); })
}
fn format_id(name: PCWSTR) -> u16 { unsafe { windows::Win32::System::DataExchange::RegisterClipboardFormatW(name) as u16 } }
fn set_number(d: &IDataObject, format: PCWSTR, v: u32) { if let Some(g) = global(&v.to_le_bytes()) { unsafe { let _ = put(d, format_id(format), g); } } }
fn get_number(d: &IDataObject, format: PCWSTR) -> Option<u32> {
    unsafe {
        let f = FORMATETC { cfFormat: format_id(format), ptd: null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut m = d.GetData(&f).ok()?;
        let g: HGLOBAL = m.u.hGlobal;
        let p = GlobalLock(g) as *const u32;
        let v = (!p.is_null() && GlobalSize(g) >= 4).then(|| *p);
        let _ = GlobalUnlock(g);
        ReleaseStgMedium(&mut m);
        v
    }
}
fn files_in(d: &IDataObject) -> Vec<String> {
    unsafe {
        let f = FORMATETC { cfFormat: CF_HDROP.0, ptd: null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let Ok(mut m) = d.GetData(&f) else { return vec![] };
        // Read directly, because DragQueryFile starts from the first name for every file, and that takes seconds for a long list.
        let g: HGLOBAL = m.u.hGlobal;
        let p = GlobalLock(g) as *const u8;
        let v = if p.is_null() { vec![] } else { drop_names(std::slice::from_raw_parts(p, GlobalSize(g))) };
        let _ = GlobalUnlock(g);
        ReleaseStgMedium(&mut m);
        v
    }
}

/// Replaces what is on the clipboard.
fn board(h: H, v: Vec<(u16, Vec<u8>)>) -> Result<(), String> {
    use windows::Win32::System::DataExchange::*;
    unsafe {
        // Another program can have it open for a moment.
        let mut n = 0;
        while OpenClipboard(Some(hwnd(h))).is_err() { n += 1; if n > 10 { return Err("Another program is using the clipboard. Try again.".into()) } std::thread::sleep(Duration::from_millis(10)) }
        let _shut = After(|| { let _ = CloseClipboard(); });
        EmptyClipboard().map_err(|e| e.message())?;
        for (f, b) in v {
            let g = global(&b).ok_or("There is not enough memory.")?;
            if let Err(e) = SetClipboardData(f as u32, Some(windows::Win32::Foundation::HANDLE(g.0))) { let _ = windows::Win32::Foundation::GlobalFree(Some(g)); let _ = EmptyClipboard(); return Err(e.message()) }
        }
        Ok(())
    }
}
/// Copies or cuts files. Nothing moves until they are pasted somewhere.
pub fn clip(h: H, paths: &[String], cut: bool) -> Result<(), String> {
    let how = if cut { DROPEFFECT_MOVE.0 } else { DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0 };
    board(h, vec![(CF_HDROP.0, drop_list(paths)?), (format_id(CFSTR_PREFERREDDROPEFFECT), how.to_le_bytes().to_vec())])
}
/// Changes with every new content of the clipboard.
pub fn clip_turn() -> u32 { unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() } }
/// Pastes files into a folder. The program that owns the clipboard can take its time, so this waits beside the window.
pub fn paste(port: Port, dir: String) {
    static MOVING: AtomicBool = AtomicBool::new(false);
    let (w, turn) = (Working::new(), clip_turn());
    spawn(move || {
        let _w = w;
        if clip_turn() != turn { port.send(Msg::Note("Something else was copied in the meantime. Paste again.".into())); return }
        match clipboard() {
            Clip::Files(v, cut) => {
                if cut && MOVING.swap(true, SeqCst) { port.send(Msg::Note("Those files are already being moved.".into())); return }
                let _free = After(|| if cut { MOVING.store(false, SeqCst) });
                // Emptied by the paste before this one, or replaced.
                if cut && clip_turn() != turn { port.send(Msg::Note("The clipboard has changed. Paste again.".into())); return }
                let o = act(port.h, &if cut { Job::Move(v, dir) } else { Job::Copy(v, dir) }, false);
                // The clipboard points at files that are gone now. After a cancel or an error the cut can be pasted again.
                if cut && o.err.is_none() && !o.stopped { clip_clear(turn) }
                port.send(Msg::Done(o));
            }
            Clip::Other => verb(&port, &dir, "paste"),
            Clip::Nothing => { port.send(Msg::Note("There are no files to paste.".into())); }
        }
    });
}
enum Clip { Nothing, Files(Vec<String>, bool), Other }
fn clipboard() -> Clip {
    unsafe {
        let Ok(d) = OleGetClipboard() else { return Clip::Nothing };
        let v = files_in(&d);
        if !v.is_empty() { return Clip::Files(v, get_number(&d, CFSTR_PREFERREDDROPEFFECT).is_some_and(|e| e & DROPEFFECT_MOVE.0 != 0 && e & DROPEFFECT_COPY.0 == 0)) }
        let f = FORMATETC { cfFormat: format_id(CFSTR_FILEDESCRIPTORW), ptd: null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        if d.QueryGetData(&f).is_ok() { Clip::Other } else { Clip::Nothing }
    }
}
/// Cheap enough to ask on every menu.
pub fn can_paste() -> bool {
    use windows::Win32::System::DataExchange::IsClipboardFormatAvailable;
    unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() || IsClipboardFormatAvailable(format_id(CFSTR_FILEDESCRIPTORW) as u32).is_ok() }
}
fn clip_clear(turn: u32) {
    use windows::Win32::System::DataExchange::*;
    unsafe { if OpenClipboard(None).is_ok() { if GetClipboardSequenceNumber() == turn { let _ = EmptyClipboard(); } let _ = CloseClipboard(); } }
}
/// Text from the clipboard, or nothing when the program it comes from does not answer.
pub fn text_get() -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn(move || { let _ = tx.send(text_read()); });
    rx.recv_timeout(Duration::from_millis(500)).ok()
}
fn text_read() -> String {
    unsafe {
        let Ok(d) = OleGetClipboard() else { return String::new() };
        let f = FORMATETC { cfFormat: CF_UNICODETEXT.0, ptd: null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let Ok(mut m) = d.GetData(&f) else { return String::new() };
        let g: HGLOBAL = m.u.hGlobal;
        let p = GlobalLock(g) as *const u16;
        let s = if p.is_null() { String::new() } else { unwide(std::slice::from_raw_parts(p, (GlobalSize(g) / 2).min(32_768))) };
        let _ = GlobalUnlock(g);
        ReleaseStgMedium(&mut m);
        s
    }
}
pub fn text_set(h: H, s: &str) -> Result<(), String> { board(h, vec![(CF_UNICODETEXT.0, wide(s).iter().flat_map(|u| u.to_le_bytes()).collect())]) }

pub const COPY: u32 = 1;
pub const MOVE: u32 = 2;
/// What the window says about a drag above it.
pub trait DropHost {
    /// The folder under the pointer, if something can land there. `None` leaves the drag.
    fn over(&self, at: Option<(i32, i32)>, files: &[String], keys: u32) -> Option<(String, u32)>;
    fn dropped(&self, files: Vec<String>, to: String, effect: u32) -> Option<Arc<AtomicBool>>;
    /// Waits, and keeps the window alive meanwhile.
    fn wait(&self, done: &AtomicBool);
    fn say(&self, s: String);
}
#[implement(IDropTarget)]
struct Target { host: Box<dyn DropHost>, files: RefCell<Vec<String>>, foreign: Cell<bool>, helper: Option<IDropTargetHelper>, h: H }
#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
        let v = d.as_ref().map(files_in).unwrap_or_default();
        let other = v.is_empty() && d.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&FORMATETC { cfFormat: format_id(CFSTR_FILEDESCRIPTORW), ptd: null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }).is_ok() });
        self.foreign.set(other);
        *self.files.borrow_mut() = v;
        let ef = self.effect(k, p, e);
        if let (Some(h), Some(d)) = (&self.helper, d.as_ref()) { unsafe { let _ = h.DragEnter(hwnd(self.h), d, &POINT { x: p.x, y: p.y }, ef); } }
        Ok(())
    }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
        let ef = self.effect(k, p, e);
        if let Some(h) = &self.helper { unsafe { let _ = h.DragOver(&POINT { x: p.x, y: p.y }, ef); } }
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        self.host.over(None, &[], 0);
        if let Some(h) = &self.helper { unsafe { let _ = h.DragLeave(); } }
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe {
            let ok = *e;
            let files = std::mem::take(&mut *self.files.borrow_mut());
            let to = self.pick(&files, k, p, ok);
            if let (Some(h), Some(d)) = (&self.helper, d.as_ref()) { let _ = h.Drop(d, &POINT { x: p.x, y: p.y }, DROPEFFECT(to.as_ref().map_or(0, |t| t.1))); }
            self.host.over(None, &[], 0);
            // "None" tells the source that there is nothing left for it to do. After "Move" it would delete its files, while they may still be on their way.
            *e = DROPEFFECT_NONE;
            let (Some((dir, effect)), Some(d)) = (to, d.as_ref()) else { return Ok(()) };
            if self.foreign.get() {
                // Mail attachments and files inside archives: Windows knows how to unpack those into a folder.
                // The program they come from may be slow to hand them over, so that happens on another thread.
                let done = Arc::new(AtomicBool::new(false));
                let (tx, rx) = std::sync::mpsc::channel();
                let Ok(far) = windows::core::AgileReference::new(d) else { return Ok(()) };
                let (end, w, at, main) = (done.clone(), Working::new(), *p, self.h);
                spawn(move || {
                    let _w = w;
                    let _end = After(|| end.store(true, SeqCst));
                    let r = (|| -> Result<(), String> {
                        let say = |e: windows::core::Error| e.message();
                        let t: IDropTarget = item(&dir)?.BindToHandler(None, &BHID_SFUIObject).map_err(say)?;
                        let d = far.resolve().map_err(say)?;
                        let mut ef = DROPEFFECT_COPY;
                        t.DragEnter(&d, k, at, &mut ef).map_err(say)?;
                        ef = DROPEFFECT_COPY;
                        held(main, || { let r = t.Drop(&d, k, at, &mut ef); end.store(true, SeqCst); r }).map_err(say)
                    })();
                    if let Err(e) = r { let _ = tx.send(e); }
                });
                self.host.wait(&done);
                if let Ok(e) = rx.try_recv() { self.host.say(e) }
                return Ok(());
            }
            if effect == MOVE { set_number(d, CFSTR_PERFORMEDDROPEFFECT, 0); set_number(d, CFSTR_LOGICALPERFORMEDDROPEFFECT, MOVE) }
            // Archive programs unpack to a temporary folder and clear it as soon as this returns, so those wait here.
            let tmp = std::env::temp_dir().to_string_lossy().trim_end_matches('\\').to_string();
            let brief = files.iter().any(|f| within(f, &tmp));
            if let Some(done) = self.host.dropped(files, dir, effect) { if brief { self.host.wait(&done) } }
            Ok(())
        }
    }
}
impl Target_Impl {
    fn pick(&self, files: &[String], k: MODIFIERKEYS_FLAGS, p: &POINTL, allowed: DROPEFFECT) -> Option<(String, u32)> {
        if files.is_empty() && !self.foreign.get() { return None }
        let (dir, mut ef) = self.host.over(Some((p.x, p.y)), files, k.0)?;
        if self.foreign.get() { ef = COPY }
        // Take the other way when the source does not allow this one.
        if allowed.0 & ef == 0 { ef = COPY }
        (allowed.0 & ef != 0).then_some((dir, ef))
    }
    fn effect(&self, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> DROPEFFECT {
        let r = DROPEFFECT(self.pick(&self.files.borrow(), k, p, unsafe { *e }).map_or(0, |t| t.1));
        unsafe { *e = r }
        r
    }
}
pub fn accept_drops(h: H, host: Box<dyn DropHost>) {
    unsafe {
        let helper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let t: IDropTarget = Target { host, files: Default::default(), foreign: Cell::new(false), helper, h }.into();
        let _ = RegisterDragDrop(hwnd(h), &t);
    }
}
/// Drags files out of the window. Returns when the button is up. The files themselves are never touched here.
pub fn drag(h: H, paths: &[String]) -> Result<(), String> {
    unsafe {
        let d = data_object(paths)?;
        match SHDoDragDrop(Some(hwnd(h)), &d, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK) { Ok(_) => Ok(()), Err(e) if e.code() == DRAGDROP_S_CANCEL => Ok(()), Err(e) => Err(e.message()) }
    }
}

// The Windows right-click menu, with whatever other programs have added to it

thread_local! { static MENU: RefCell<Option<IContextMenu>> = const { RefCell::new(None) }; }
unsafe extern "system" fn menu_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if matches!(m, wm::WM_INITMENUPOPUP | wm::WM_DRAWITEM | wm::WM_MEASUREITEM | wm::WM_MENUCHAR) {
        if let Some(c) = MENU.with(|c| c.borrow().clone()) {
            if let Ok(c) = c.cast::<IContextMenu3>() { let mut r = LRESULT(0); if c.HandleMenuMsg2(m, w, l, Some(&mut r)).is_ok() { return if m == wm::WM_MENUCHAR { r } else { LRESULT((m != wm::WM_INITMENUPOPUP) as isize) } } }
            else if let Ok(c) = c.cast::<IContextMenu2>() { if c.HandleMenuMsg(m, w, l).is_ok() { return LRESULT((m != wm::WM_INITMENUPOPUP) as isize) } }
        }
    }
    wm::DefWindowProcW(h, m, w, l)
}
/// Makes Windows' own menus follow the dark look. Not documented, so it does nothing where it is missing.
pub fn dark_menus(dark: bool) {
    use windows_sys::Win32::System::LibraryLoader::*;
    unsafe {
        let u = LoadLibraryExW(wide("uxtheme.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if u.is_null() { return }
        if let (Some(mode), Some(flush)) = (GetProcAddress(u, 135 as _), GetProcAddress(u, 136 as _)) {
            let mode: extern "system" fn(i32) -> i32 = std::mem::transmute(mode);
            let flush: extern "system" fn() = std::mem::transmute(flush);
            mode(if dark { 2 } else { 3 });
            flush();
        }
    }
}

/// Shows the Windows menu for these items, or for the folder's empty space. Runs beside the window, so a slow add-on cannot freeze it.
pub fn windows_menu(port: Port, dir: String, paths: Vec<String>, fixed: bool, at: (i32, i32), extended: bool) {
    let w = Working::new();
    spawn(move || unsafe {
        let _w = w;
        let r = (|| -> Result<(), String> {
            let say = |e: windows::core::Error| e.message().trim().to_string();
            let name = wide("PlumeShellMenu");
            let wc = wm::WNDCLASSW { lpfnWndProc: Some(menu_proc), lpszClassName: PCWSTR(name.as_ptr()), ..Default::default() };
            wm::RegisterClassW(&wc);
            let own = wm::CreateWindowExW(wm::WS_EX_TOOLWINDOW, PCWSTR(name.as_ptr()), PCWSTR::null(), wm::WS_POPUP, at.0, at.1, 0, 0, None, None, None, None).map_err(say)?;
            let _own = After(|| { let _ = wm::DestroyWindow(own); });
            let cm: IContextMenu = if paths.is_empty() {
                let f: IShellFolder = item(&dir)?.BindToHandler(None, &BHID_SFObject).map_err(say)?;
                f.CreateViewObject(own).map_err(say)?
            } else {
                let ids = Ids::of(paths.iter())?;
                SHCreateShellItemArrayFromIDLists(&ids.0).map_err(say)?.BindToHandler(None, &BHID_SFUIObject).map_err(say)?
            };
            let menu = wm::CreatePopupMenu().map_err(say)?;
            let _menu = After(|| { MENU.with(|m| *m.borrow_mut() = None); let _ = wm::DestroyMenu(menu); });
            cm.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL | CMF_CANRENAME | if extended { CMF_EXTENDEDVERBS } else { 0 }).ok().map_err(say)?;
            MENU.with(|m| *m.borrow_mut() = Some(cm.clone()));
            // Windows ties the input of a window and its owner together, so the two are linked only while the menu is open. A slow add-on would stop both.
            wm::SetWindowLongPtrW(own, wm::GWLP_HWNDPARENT, port.h);
            let _ = wm::SetForegroundWindow(own);
            let id = wm::TrackPopupMenuEx(menu, (wm::TPM_RETURNCMD | wm::TPM_RIGHTBUTTON).0, at.0, at.1, own, None).0;
            if wm::GetForegroundWindow() == own { let _ = wm::SetForegroundWindow(hwnd(port.h)); }
            wm::SetWindowLongPtrW(own, wm::GWLP_HWNDPARENT, 0);
            if id > 0 {
                let mut b = [0u16; 128];
                let _ = cm.GetCommandString(id as usize - 1, GCS_VERBW, None, windows::core::PSTR(b.as_mut_ptr() as _), 128);
                let verb = unwide(&b).to_lowercase();
                if ["rename", "delete", "cut", "copy", "paste"].contains(&verb.as_str()) {
                    // On a folder, "Paste" means into that folder.
                    let dir = match &paths[..] { [p] if verb == "paste" && std::path::Path::new(p).is_dir() => p.clone(), _ => dir.clone() };
                    port.send(Msg::Verb { verb, dir, paths: paths.clone(), fixed });
                }
                else {
                    let v = PCSTR((id as usize - 1) as *const u8);
                    let d = std::ffi::CString::new(dir.as_str()).unwrap_or_default();
                    let dw = wide(&dir);
                    let i = CMINVOKECOMMANDINFOEX { cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32, fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE, hwnd: own, lpVerb: v, lpVerbW: PCWSTR((id as usize - 1) as *const u16), lpDirectory: PCSTR(d.as_ptr() as _), lpDirectoryW: PCWSTR(dw.as_ptr()), nShow: 1, ptInvoke: POINT { x: at.0, y: at.1 }, ..Default::default() };
                    let r = held(port.h, || cm.InvokeCommand(&i as *const _ as *const CMINVOKECOMMANDINFO));
                    if let Err(e) = r { if !matches!(e.code().0 as u32, 0x800704C7 | 0x80270000) { port.send(Msg::Note(say(e))); } }
                }
            }
            Ok(())
        })();
        if let Err(e) = r { port.send(Msg::Note(e)); }
    });
}
/// Runs one command of a folder's Windows menu by name, such as pasting something only Windows understands.
fn verb(port: &Port, dir: &str, verb: &str) {
    let run = || -> windows::core::Result<()> { unsafe {
        let i: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide(dir).as_ptr()), None)?;
        let f: IShellFolder = i.BindToHandler(None, &BHID_SFObject)?;
        let cm: IContextMenu = f.CreateViewObject(hwnd(port.h))?;
        let menu = wm::CreatePopupMenu()?;
        let _menu = After(|| { let _ = wm::DestroyMenu(menu); });
        let _ = cm.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL);
        let v = std::ffi::CString::new(verb).unwrap_or_default();
        let c = CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd: hwnd(port.h), lpVerb: PCSTR(v.as_ptr() as _), nShow: 1, ..Default::default() };
        held(port.h, || cm.InvokeCommand(&c))
    } };
    if let Err(e) = run() { port.send(Msg::Note(e.message())); }
}
/// The Windows properties window. It lives on this thread, which stays until it is closed.
pub fn properties(port: Port, paths: Vec<String>) {
    let w = Working::new();
    spawn(move || unsafe {
        let _w = w;
        if let [p] = &paths[..] {
            // Windows opens the pages on a thread of its own.
            if !held(port.h, || SHObjectProperties(None, SHOP_FILEPATH, PCWSTR(wide(p).as_ptr()), None)).as_bool() { port.send(Msg::Note("Windows has no properties for this item.".into())); }
            return;
        }
        let r = brothers(&paths).and_then(|d| held(port.h, || SHMultiFileProperties(&d, 0)).map_err(|e| e.message()));
        if let Err(e) = r { port.send(Msg::Note(e)); }
    });
}
/// Like `data_object`, but as names inside one folder, which is the only kind the properties pages understand.
fn brothers(paths: &[String]) -> Result<IDataObject, String> {
    let dir = parent(&paths[0]);
    if dir.is_empty() || paths.iter().any(|p| !same(&parent(p), &dir)) { return Err("Windows shows the properties of several items only when they are in the same folder.".into()) }
    unsafe {
        let ids = Ids::of(paths.iter().chain([&dir]))?;
        let names: Vec<*const ITEMIDLIST> = ids.0[..paths.len()].iter().map(|i| ILFindLastID(*i) as *const _).collect();
        SHCreateDataObject(Some(ids.0[paths.len()]), Some(&names), None::<&IDataObject>).map_err(|e| e.message())
    }
}

/// Small cache of finished icons with a size limit. The oldest go first.
#[derive(Default)]
pub struct IconCache { map: HashMap<(IconKey, i32), (Option<Image>, u64)>, bytes: usize, tick: u64 }
impl IconCache {
    pub fn get(&mut self, k: &(IconKey, i32)) -> Option<&Option<Image>> { self.tick += 1; let t = self.tick; self.map.get_mut(k).map(|e| { e.1 = t; &e.0 }) }
    pub fn put(&mut self, k: (IconKey, i32), im: Option<Image>, limit: usize) {
        self.tick += 1;
        let size = |i: &Option<Image>| i.as_ref().map_or(64, |m| m.px.len() * 4 + 64);
        self.bytes += size(&im);
        if let Some(o) = self.map.insert(k, (im, self.tick)) { self.bytes -= size(&o.0) }
        if self.bytes > limit {
            let mut v: Vec<(u64, (IconKey, i32))> = self.map.iter().map(|(k, e)| (e.1, k.clone())).collect();
            v.sort_by_key(|e| e.0);
            // Half at once, so this does not run for every new picture. The newest always stay.
            for (_, k) in v.into_iter().rev().skip(8).collect::<Vec<_>>().into_iter().rev() {
                if self.bytes <= limit / 2 { break }
                if let Some(o) = self.map.remove(&k) { self.bytes -= size(&o.0) }
            }
        }
    }
    pub fn clear(&mut self) { self.map.clear(); self.bytes = 0 }
}

/// These work on folders of their own under the temporary folder, never on anything else.
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs as sf;
    struct Lab(String);
    impl Lab {
        fn new(n: &str) -> Lab { crate::com::init(); let d = std::env::temp_dir().join(format!("plume-lab-{}-{n}", std::process::id())); let _ = sf::remove_dir_all(&d); sf::create_dir_all(&d).unwrap(); Lab(sf::canonicalize(&d).unwrap().to_string_lossy().trim_start_matches("\\\\?\\").to_string()) }
        fn p(&self, s: &str) -> String { join(&self.0, &s.replace('/', "\\")) }
        fn put(&self, s: &str, text: &str) -> String { let p = self.p(s); sf::create_dir_all(parent(&p)).unwrap(); sf::write(&p, text).unwrap(); p }
        fn read(&self, s: &str) -> String { sf::read_to_string(self.p(s)).unwrap_or("-".into()) }
    }
    impl Drop for Lab { fn drop(&mut self) { let _ = sf::remove_dir_all(format!("\\\\?\\{}", self.0)); } }
    fn run(j: Job) -> Outcome { act(0, &j, true) }
    fn back(o: Outcome) -> Outcome { run(o.undo.expect("can be undone").job) }

    #[test]
    fn copies_and_takes_it_back() {
        let l = Lab::new("copy");
        let a = l.put("a.txt", "A"); l.put("d/in/x.txt", "X"); sf::create_dir(l.p("to")).unwrap();
        let o = run(Job::Copy(vec![a, l.p("d")], l.p("to")));
        assert!(o.err.is_none(), "{o:?}");
        assert_eq!((l.read("to\\a.txt"), l.read("to\\d\\in\\x.txt"), l.read("a.txt"), o.made.len()), ("A".into(), "X".into(), "A".into(), 2));
        assert!(back(o).err.is_none());
        assert_eq!((l.read("to\\a.txt"), l.read("a.txt"), l.read("d\\in\\x.txt")), ("-".into(), "A".into(), "X".into()));
        assert!(!there(&l.p("to\\d")));
    }
    #[test]
    fn copy_beside_itself_gets_a_new_name() {
        let l = Lab::new("beside");
        let a = l.put("a.txt", "A");
        let o = run(Job::Copy(vec![a.clone()], l.0.clone()));
        assert_eq!(o.made.len(), 1);
        assert!(!same(&o.made[0], &a) && sf::read_to_string(&o.made[0]).unwrap() == "A" && l.read("a.txt") == "A");
    }
    #[test]
    fn undo_of_a_move_leaves_older_files_alone() {
        let l = Lab::new("move");
        l.put("from/d/new.txt", "N"); l.put("to/d/old.txt", "O"); l.put("from/f.txt", "F");
        let o = run(Job::Move(vec![l.p("from\\d"), l.p("from\\f.txt")], l.p("to")));
        assert_eq!((l.read("to\\d\\new.txt"), l.read("to\\d\\old.txt"), l.read("to\\f.txt")), ("N".into(), "O".into(), "F".into()), "{o:?}");
        assert_eq!(o.undo.as_ref().unwrap().job, Job::Back(vec![(l.p("to\\f.txt"), l.p("from\\f.txt"))]), "a merged folder must stay");
        back(o);
        assert_eq!((l.read("from\\f.txt"), l.read("to\\d\\old.txt"), l.read("to\\d\\new.txt")), ("F".into(), "O".into(), "N".into()));
        let o = run(Job::Move(vec![l.p("to\\d")], l.p("from")));
        let o2 = Outcome { undo: o.undo.clone(), ..Default::default() };
        l.put("to/d/blocker.txt", "B");
        assert!(back(o).err.is_some() && l.read("from\\d\\old.txt") == "O", "something new is in the way");
        sf::remove_dir_all(l.p("to\\d")).unwrap();
        assert!(back(o2).err.is_none() && l.read("to\\d\\old.txt") == "O");
    }
    #[test]
    fn equal_names_in_one_place_are_never_mixed_up() {
        let l = Lab::new("equal");
        let v = vec![l.put("a/x.txt", "from a"), l.put("b/x.txt", "from b"), l.put("a/y.txt", "Y")];
        sf::create_dir(l.p("to")).unwrap();
        let o = run(Job::Move(v, l.p("to")));
        assert_eq!(l.read("to\\x.txt"), "from b", "{o:?}");
        let u = o.undo.clone().unwrap();
        assert_eq!((&u.job, u.left), (&Job::Back(vec![(l.p("to\\y.txt"), l.p("a\\y.txt"))]), 2), "{o:?}");
        let o = take_back(0, &u, true);
        assert_eq!((l.read("a\\x.txt"), l.read("b\\x.txt"), l.read("to\\x.txt"), l.read("a\\y.txt")), ("-".into(), "-".into(), "from b".into(), "Y".into()));
        assert!(o.err.is_none() && o.undo.is_none() && o.left == 2, "{o:?}");
    }
    #[test]
    fn says_what_cannot_be_undone() {
        let l = Lab::new("never");
        let a = l.put("a.txt", "A"); l.put("to/a.txt", "old");
        let o = run(Job::Copy(vec![a.clone()], l.p("to")));
        assert!(l.read("to\\a.txt") == "A" && o.undo.is_none() && o.left == 1, "{o:?}");
        assert_eq!(run(Job::Erase(vec![l.p("to")])).left, 1);
        let o = run(Job::Recycle(vec![a.clone()]));
        let u = o.undo.unwrap();
        let Job::Back(b) = &u.job else { panic!() };
        sf::remove_file(&b[0].0).unwrap();
        l.put("a.txt", "new");
        let o = take_back(0, &u, true);
        assert!(o.err.is_some() && o.made.is_empty() && o.undo.is_none() && l.read("a.txt") == "new", "{o:?}");
        let i = b[0].0.rfind("$R").unwrap();
        sf::remove_file(format!("{}$I{}", &b[0].0[..i], &b[0].0[i + 2..])).unwrap();
    }
    #[test]
    fn undo_can_be_tried_again() {
        let l = Lab::new("again");
        let v = vec![l.put("a.txt", "A"), l.put("b.txt", "B"), l.put("c.txt", "C")];
        let u = run(Job::Recycle(v.clone())).undo.unwrap();
        l.put("b.txt", "new");
        let o = take_back(0, &u, true);
        assert_eq!((l.read("a.txt"), l.read("b.txt"), l.read("c.txt")), ("A".into(), "new".into(), "C".into()));
        assert!(o.err.as_ref().unwrap().starts_with("1 of 3 items were not put back. There is something else"), "{o:?}");
        let u = o.undo.unwrap();
        assert!(matches!(&u.job, Job::Back(b) if b.len() == 1 && b[0].1 == v[1]) && u.what == "deleting 1 item", "{u:?}");
        assert_eq!(take_back(0, &u, true).undo.as_ref(), Some(&u), "still in the way");
        sf::remove_file(&v[1]).unwrap();
        let o = take_back(0, &u, true);
        assert!(l.read("b.txt") == "B" && o.err.is_none() && o.undo.is_none(), "{o:?}");
        let u = run(Job::Rename(v[0].clone(), "z.txt".into())).undo.unwrap();
        l.put("a.txt", "new");
        let o = take_back(0, &u, true);
        assert!(o.err.is_some() && o.undo.as_ref() == Some(&u) && l.read("a.txt") == "new" && l.read("z.txt") == "A", "{o:?}");
        sf::remove_file(&v[0]).unwrap();
        assert!(take_back(0, &u, true).undo.is_none() && l.read("a.txt") == "A");
    }
    #[test]
    fn odd_addresses_do_no_harm() {
        for p in ["", "C", "C:", "C:żfoo", "ż:foo", "ż", "\\\\?\\C:\\x"] { removable(p); there(p); let _ = drop_list(&[p.into()]); }
        assert!(!there("C:\\no such thing\\at all") && there("C:\\"));
    }
    #[test]
    fn bin_and_back() {
        let l = Lab::new("bin");
        let (a, d) = (l.put("a.txt", "A"), l.put("d/x.txt", "X"));
        let o = run(Job::Recycle(vec![a.clone(), parent(&d)]));
        assert!(!there(&a) && !there(&d));
        let Job::Back(v) = o.undo.clone().unwrap().job else { panic!() };
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|x| there(&x.0) && x.0.contains("$R")), "{v:?}");
        let i = v[0].0.rfind("$R").unwrap();
        let note = format!("{}$I{}", &v[0].0[..i], &v[0].0[i + 2..]);
        assert!(there(&note));
        let r = back(o);
        assert!(r.err.is_none() && l.read("a.txt") == "A" && l.read("d\\x.txt") == "X" && !there(&note), "{r:?}");
    }
    #[test]
    fn erase_only_what_was_named() {
        let l = Lab::new("erase");
        let a = l.put("a.txt", "A"); l.put("ab.txt", "B");
        let o = run(Job::Erase(vec![a.clone()]));
        assert!(!there(&a) && l.read("ab.txt") == "B" && o.undo.is_none());
        assert!(run(Job::Erase(vec!["C:\\".into()])).err.is_some());
    }
    #[test]
    fn renames_without_replacing() {
        let l = Lab::new("rename");
        let a = l.put("a.txt", "A"); l.put("b.txt", "B");
        assert!(run(Job::Rename(a.clone(), "b.txt".into())).err.is_some());
        assert!(run(Job::Rename(a.clone(), "x/y".into())).err.is_some());
        assert_eq!((l.read("a.txt"), l.read("b.txt")), ("A".into(), "B".into()));
        let o = run(Job::Rename(a.clone(), "A.TXT".into()));
        assert_eq!(o.made, [l.p("A.TXT")], "{o:?}");
        let o = run(Job::Rename(a, "żółw.txt".into()));
        assert_eq!(l.read("żółw.txt"), "A");
        back(o);
        assert_eq!(l.read("A.TXT"), "A");
    }
    #[test]
    fn odd_names_never_hit_a_neighbor() {
        let l = Lab::new("odd");
        l.put("foo", "keep");
        for n in ["foo.", "foo "] { sf::write(format!("\\\\?\\{}\\{n}", l.0), "odd").unwrap() }
        for n in ["foo.", "foo "] {
            for j in [Job::Recycle(vec![l.p(n)]), Job::Erase(vec![l.p(n)]), Job::Rename(l.p(n), "z".into())] { let o = run(j.clone()); assert!(l.read("foo") == "keep", "{j:?} {o:?}") }
        }
    }
    #[test]
    fn refuses_loops() {
        let l = Lab::new("loop");
        l.put("d/e/x.txt", "X");
        for j in [Job::Move(vec![l.p("d")], l.p("d\\e")), Job::Copy(vec![l.p("d")], l.p("d")), Job::Move(vec![l.p("d")], l.p("d"))] { assert!(run(j).err.is_some()) }
        assert_eq!(l.read("d\\e\\x.txt"), "X");
        let o = run(Job::Move(vec![l.p("d")], l.0.clone()));
        assert!(o.err.is_none() && o.undo.is_none() && l.read("d\\e\\x.txt") == "X");
    }
    #[test]
    fn stops_when_one_of_many_is_gone() {
        let l = Lab::new("gone");
        let a = l.put("a.txt", "A"); sf::create_dir(l.p("to")).unwrap();
        assert!(run(Job::Move(vec![a, l.p("missing.txt")], l.p("to"))).err.is_some());
        assert_eq!(l.read("a.txt"), "A", "nothing happens when the list is out of date");
    }
    #[test]
    fn new_items_never_replace() {
        let l = Lab::new("create");
        l.put("New text file.txt", "mine");
        assert_eq!(create(&l.0, "New text file.txt", false).unwrap(), "New text file (2).txt");
        assert_eq!((create(&l.0, "New folder", true).unwrap(), create(&l.0, "New folder", true).unwrap()), ("New folder".into(), "New folder (2)".into()));
        assert_eq!(l.read("New text file.txt"), "mine");
        assert!(create(&l.p("nowhere"), "x.txt", false).is_err());
    }
    #[test]
    fn lists_deep_and_big_folders() {
        let l = Lab::new("list");
        let mut deep = l.0.clone();
        for _ in 0..8 { deep = join(&deep, &"d".repeat(40)) }
        sf::create_dir_all(format!("\\\\?\\{deep}")).unwrap();
        sf::write(format!("\\\\?\\{deep}\\needle one.txt"), "").unwrap();
        for i in 0..500 { sf::write(l.p(&format!("f{i}")), "").unwrap() }
        let (tx, rx) = std::sync::mpsc::channel();
        let (port, live) = (Port { tx, h: 0 }, Arc::new(AtomicBool::new(true)));
        let s = Sort { by: By::Name, desc: false, dirs: true };
        list(port.clone(), 1, deep.clone(), s, live.clone());
        let Msg::List { items, done: true, err: None, .. } = rx.recv().unwrap() else { panic!() };
        assert_eq!(items[0].name, "needle one.txt");
        list(port.clone(), 2, l.p("nope"), s, live.clone());
        loop { if let Msg::List { gen: 2, err, done: true, .. } = rx.recv().unwrap() { assert!(err.unwrap().contains("does not exist")); break } }
        search(port, 3, l.0.clone(), "NEEDLE *.txt".into(), false, live);
        loop { if let Msg::Found { gen: 3, items, done: true, scanned } = rx.recv().unwrap() { assert_eq!((items.len(), scanned), (1, 509)); break } }
    }
    #[test]
    fn data_objects_carry_paths_and_intent() {
        let l = Lab::new("data");
        let v = vec![l.put("a.txt", "A"), l.put("b ż.txt", "B")];
        // Names are enough. Nothing is looked up, so a server that is gone cannot hold up the window.
        let far = vec!["\\\\no-such-server-here\\share\\a.txt".to_string(), "Q:\\nowhere\\b.txt".into()];
        let t = Instant::now();
        assert_eq!(files_in(&data_object(&far).unwrap()), far);
        let many: Vec<String> = (0..20_000).map(|i| format!("C:\\some folder\\with a name\\file {i}.txt")).collect();
        assert_eq!(files_in(&data_object(&many).unwrap()).len(), many.len());
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        for n in ["foo.", "foo "] { assert!(data_object(&[l.p(n)]).is_err(), "{n}") }
        let head = |wide: u8, rest: &[u8]| { let mut b = vec![0u8; 20]; (b[0], b[16]) = (20, wide); b.extend(rest); b };
        assert_eq!(drop_names(&head(0, b"C:\\a\0C:\\b\0\0C:\\c")), ["C:\\a", "C:\\b"]);
        for b in [vec![], vec![255; 19], vec![255; 40], head(0, b""), head(1, b"C"), head(1, b"\0\0")] { assert_eq!(drop_names(&b).len(), 0, "{b:?}") }
        let d = data_object(&v).unwrap();
        set_number(&d, CFSTR_PREFERREDDROPEFFECT, 2);
        assert_eq!((files_in(&d), get_number(&d, CFSTR_PREFERREDDROPEFFECT)), (v, Some(2)));
    }
    #[test]
    fn cache_stays_within_its_limit() {
        let mut c = IconCache::default();
        for i in 0..200 { c.put((IconKey::Ext(i.to_string()), 32), Some(Image { w: 32, h: 32, px: vec![0; 1024], small: vec![] }), 200_000) }
        assert!(c.bytes <= 200_000 && c.get(&(IconKey::Ext("199".into()), 32)).is_some() && c.get(&(IconKey::Ext("0".into()), 32)).is_none());
    }
}

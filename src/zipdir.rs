//! Zip files as folders: what is inside, and taking it out safely. Nothing in here trusts what a zip says about itself.
//!
//! Names are made harmless once, when the contents are read, so what the window shows is exactly what gets written:
//! no `..`, no drive letters, nothing Windows keeps for itself. Everything written is a new file with a free name.
use crate::fmodel::*;
use crate::fshell::long;
use crate::win::wide;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Storage::FileSystem as fs;

pub const LICENSES: &str = include_str!("../assets/zip/LICENSES.txt");

const BROKEN: &str = "This is not a zip file, or it is damaged.";
/// Limits on the list of contents, so a file made to do harm cannot fill the memory.
const LIST_BYTES: u64 = 128 << 20;
const LIST_ITEMS: usize = 500_000;
const DEPTH: usize = 100;

pub fn is_zip(name: &str) -> bool { ext_of(name.rsplit('\\').next().unwrap_or(name)).eq_ignore_ascii_case("zip") }
/// Whether a path could lead into a zip file, going by its text alone.
pub fn maybe(path: &str) -> bool { path.split('\\').any(is_zip) }
/// Splits a path at the zip file it goes through: the file, and the place inside it. Looks at the disk only when a part ends in .zip.
pub fn locate(path: &str) -> Option<(String, String)> {
    let mut at = 0;
    for c in path.split('\\') {
        let end = at + c.len();
        if is_zip(c) && std::fs::metadata(long(&path[..end])).is_ok_and(|m| m.is_file()) { return Some((path[..end].into(), path[end..].trim_matches('\\').into())) }
        at = end + 1;
    }
    None
}

struct Node { name: String, dir: bool, kids: Vec<u32>, size: u64, packed: u64, crc: u32, method: u16, locked: bool, at: u64, time: u64 }
pub struct Zip {
    path: String,
    nodes: Vec<Node>,
    find: HashMap<(u32, String), u32>,
    /// Items left out because of their name.
    pub skipped: usize,
    /// The note Windows puts on downloads. Whatever comes out of a download is one too.
    zone: Option<Vec<u8>>,
}

fn u16_(b: &[u8], i: usize) -> u64 { b.get(i..i + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as u64) }
fn u32_(b: &[u8], i: usize) -> u64 { b.get(i..i + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64) }
fn u64_(b: &[u8], i: usize) -> u64 { u32_(b, i) | u32_(b, i + 4) << 32 }
fn part(f: &mut File, at: u64, n: usize) -> Option<Vec<u8>> { let mut b = vec![0; n]; f.seek(SeekFrom::Start(at)).ok()?; f.read_exact(&mut b).ok()?; Some(b) }
/// The extra fields of an entry, by number.
fn extra(b: &[u8], id: u64) -> Option<&[u8]> {
    let mut p = 0;
    while p + 4 <= b.len() { let n = u16_(b, p + 2) as usize; if u16_(b, p) == id { return b.get(p + 4..p + 4 + n) } p += 4 + n }
    None
}
fn trouble(e: std::io::Error) -> String {
    match (e.kind(), e.raw_os_error()) {
        (ErrorKind::NotFound, _) => "This zip file does not exist anymore.".into(),
        (_, Some(5)) => "Windows does not let you open this zip file.".into(),
        (_, Some(32 | 33)) => "Another program is still using this zip file. If it is a download, wait until it is finished.".into(),
        _ => format!("This zip file cannot be read: {}", e.to_string().split(" (os error").next().unwrap_or("")),
    }
}

/// One part of a name, as Windows can store it. Nothing for a step upwards.
fn tame(c: &str) -> Option<String> {
    if c.trim_matches(['.', ' ']).is_empty() && c.starts_with("..") { return None }
    let mut n: String = c.chars().map(|c| if "\\/:*?\"<>|".contains(c) || (c as u32) < 32 || matches!(c as u32, 0x7f | 0x202a..=0x202e | 0x2066..=0x2069) { '_' } else { c }).collect();
    let keep = n.trim_end_matches(['.', ' ']).len();
    n = n[..keep].to_string() + &"_".repeat(n.len() - keep);
    if n.encode_utf16().count() > 255 { return None }
    if bad_name(&n).is_some() { n.insert(0, '_') }
    bad_name(&n).is_none().then_some(n)
}
fn text(raw: &[u8], utf8: bool, more: &[u8]) -> String {
    if let Some(x) = extra(more, 0x7075) { if x.first() == Some(&1) && u32_(x, 1) as u32 == sum(raw) { if let Some(Ok(s)) = x.get(5..).map(std::str::from_utf8) { return s.into() } } }
    if let Ok(s) = std::str::from_utf8(raw) { return s.into() }
    if utf8 || raw.is_empty() { return String::from_utf8_lossy(raw).into_owned() }
    // Older programs write names in the language setting of their PC.
    unsafe {
        use windows_sys::Win32::Globalization::*;
        let mut w = vec![0u16; raw.len() * 2];
        let n = MultiByteToWideChar(CP_OEMCP, 0, raw.as_ptr(), raw.len() as i32, w.as_mut_ptr(), w.len() as i32);
        String::from_utf16_lossy(&w[..n.max(0) as usize])
    }
}
fn sum(b: &[u8]) -> u32 { let mut c = flate2::Crc::new(); c.update(b); c.sum() }
/// Windows file time from the clock time in a zip, or from the more exact one some programs add.
fn time(dos: u64, more: &[u8]) -> u64 {
    if let Some(x) = extra(more, 0x5455) { if x.len() >= 5 && x[0] & 1 == 1 { let t = u32_(x, 1) as u32 as i32 as i64; return ((t + 11_644_473_600) * 10_000_000) as u64 } }
    unsafe {
        use windows_sys::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::*};
        let (d, t) = ((dos >> 16) as u16, dos as u16);
        let a = SYSTEMTIME { wYear: 1980 + (d >> 9), wMonth: d >> 5 & 15, wDayOfWeek: 0, wDay: d & 31, wHour: t >> 11, wMinute: t >> 5 & 63, wSecond: (t & 31) * 2, wMilliseconds: 0 };
        let (mut b, mut u): (SYSTEMTIME, FILETIME) = std::mem::zeroed();
        if TzSpecificLocalTimeToSystemTime(std::ptr::null(), &a, &mut b) == 0 || SystemTimeToFileTime(&b, &mut u) == 0 { return 0 }
        (u.dwHighDateTime as u64) << 32 | u.dwLowDateTime as u64
    }
}

/// Collects entries into folders and keeps every name in a folder different, whatever the zip says.
#[derive(Default)]
struct Build { nodes: Vec<Node>, find: HashMap<(u32, String), u32>, dirs: HashMap<(u32, String), u32>, next: HashMap<(u32, String), u32> }
impl Build {
    fn add(&mut self, up: u32, name: String, mut n: Node) -> u32 {
        let key = (up, name.to_lowercase());
        let mut free = name.clone();
        if self.find.contains_key(&key) {
            let c = self.next.entry(key).or_insert(2);
            loop { free = numbered(&name, *c, n.dir); *c += 1; if !self.find.contains_key(&(up, free.to_lowercase())) { break } }
        }
        let i = self.nodes.len() as u32;
        self.find.insert((up, free.to_lowercase()), i);
        n.name = free;
        self.nodes.push(n);
        self.nodes[up as usize].kids.push(i);
        i
    }
    fn dir(&mut self, up: u32, name: &str, time: u64) -> u32 {
        let key = (up, name.to_lowercase());
        if let Some(i) = self.dirs.get(&key) { if time > 0 { self.nodes[*i as usize].time = time } return *i }
        let i = self.add(up, name.into(), folder(time));
        self.dirs.insert(key, i);
        i
    }
}
fn folder(time: u64) -> Node { Node { name: String::new(), dir: true, kids: vec![], size: 0, packed: 0, crc: 0, method: 0, locked: false, at: 0, time } }
fn numbered(name: &str, n: u32, dir: bool) -> String {
    let x = ext_of(name);
    if dir || x.is_empty() || x.len() + 1 >= name.len() { format!("{name} ({n})") } else { format!("{} ({n}).{x}", &name[..name.len() - x.len() - 1]) }
}

/// The last zip that was read stays in memory, so walking through its folders is quick.
static LAST: Mutex<Option<(u64, u64, Arc<Zip>)>> = Mutex::new(None);
/// Reads what is in a zip. Also tells whether it had to be read anew.
pub fn open(path: &str) -> Result<(Arc<Zip>, bool), String> {
    let mut f = File::open(long(path)).map_err(trouble)?;
    let m = f.metadata().map_err(trouble)?;
    let (len, changed) = (m.len(), std::os::windows::fs::MetadataExt::last_write_time(&m));
    let lock = || LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((l, c, z)) = &*lock() { if (*l, *c) == (len, changed) && same(&z.path, path) && z.zone == zone_of(path) { return Ok((z.clone(), false)) } }
    let z = Arc::new(read(&mut f, len, path)?);
    *lock() = Some((len, changed, z.clone()));
    Ok((z, true))
}
fn read(f: &mut File, len: u64, path: &str) -> Result<Zip, String> {
    let bad = || BROKEN.to_string();
    let tail = part(f, len - len.min(65_557), len.min(65_557) as usize).ok_or_else(bad)?;
    let end = (0..(tail.len() + 1).saturating_sub(22)).rev().find(|i| tail[*i..].starts_with(b"PK\x05\x06") && i + 22 + u16_(&tail, i + 20) as usize <= tail.len()).ok_or_else(bad)?;
    let e = &tail[end..];
    if u16_(e, 4) != 0 && u16_(e, 4) != 0xffff { return Err("This is one part of a zip file that was split up. Plume cannot open those.".into()) }
    let (mut stop, mut size, mut off, mut count) = (len - tail.len() as u64 + end as u64, u32_(e, 12), u32_(e, 16), u16_(e, 10));
    if (size == 0xffff_ffff || off == 0xffff_ffff || count == 0xffff) && stop >= 20 {
        if let Some(l) = part(f, stop - 20, 20).filter(|l| l.starts_with(b"PK\x06\x07")) {
            let spots = [u64_(&l, 8), stop.saturating_sub(76)];
            let (at, b) = spots.into_iter().find_map(|p| part(f, p, 56).filter(|b| b.starts_with(b"PK\x06\x06")).map(|b| (p, b))).ok_or_else(bad)?;
            (stop, count, size, off) = (at, u64_(&b, 32), u64_(&b, 40), u64_(&b, 48));
        }
    }
    if size > LIST_BYTES { return Err("This zip file has too many items to show.".into()) }
    // Some programs put something in front of the zip without correcting the positions in it.
    let start = stop.checked_sub(size).ok_or_else(bad)?;
    let mut base = start.checked_sub(off);
    let mut list = part(f, start, size as usize).ok_or_else(bad)?;
    if count > 0 && !list.starts_with(b"PK\x01\x02") { base = Some(0); list = part(f, off, size as usize).ok_or_else(bad)?; if !list.starts_with(b"PK\x01\x02") { return Err(bad()) } }
    let base = base.ok_or_else(bad)?;
    let mut b = Build { nodes: vec![folder(0)], ..Default::default() };
    let (mut p, mut seen, mut skipped) = (0usize, 0u64, 0usize);
    while list[p..].starts_with(b"PK\x01\x02") {
        let h = &list[p..];
        let (n, x, c) = (u16_(h, 28) as usize, u16_(h, 30) as usize, u16_(h, 32) as usize);
        let (Some(raw), Some(more), Some(next)) = (h.get(46..46 + n), h.get(46 + n..46 + n + x), (p + 46 + n + x + c <= list.len()).then_some(p + 46 + n + x + c)) else { return Err(bad()) };
        p = next;
        seen += 1;
        let flags = u16_(h, 8);
        let (mut packed, mut full, mut at) = (u32_(h, 20), u32_(h, 24), u32_(h, 42));
        if let Some(z) = extra(more, 1) {
            let mut k = 0;
            for v in [&mut full, &mut packed, &mut at] { if *v == 0xffff_ffff && k + 8 <= z.len() { *v = u64_(z, k); k += 8 } }
        }
        let name = text(raw, flags & 0x800 != 0, more);
        let dir = name.ends_with(['/', '\\']) || (u32_(h, 38) & 0x10 != 0 && full == 0 && u16_(h, 4) >> 8 == 0);
        let parts: Option<Vec<String>> = name.split(['/', '\\']).filter(|c| !c.is_empty() && *c != ".").map(tame).collect();
        let Some((parts, at)) = parts.filter(|v| v.len() <= DEPTH).zip(base.checked_add(at)) else { skipped += 1; continue };
        let Some((last, ups)) = parts.split_last() else { continue };
        let t = time(u32_(h, 12), more);
        let mut up = 0;
        for d in ups { up = b.dir(up, d, 0) }
        if dir { b.dir(up, last, t); } else { b.add(up, last.clone(), Node { name: String::new(), dir: false, kids: vec![], size: full, packed, crc: u32_(h, 16) as u32, method: u16_(h, 10) as u16, locked: flags & 1 != 0, at, time: t }); }
        if b.nodes.len() > LIST_ITEMS { return Err("This zip file has too many items to show.".into()) }
    }
    // Small zips count up to 65,535 and start over.
    if seen < count { return Err(bad()) }
    Ok(Zip { path: path.into(), nodes: b.nodes, find: b.find, skipped, zone: zone_of(path) })
}
/// The mark Windows puts on downloads.
fn zone_of(path: &str) -> Option<Vec<u8>> {
    let mut zone = vec![];
    File::open(long(path) + ":Zone.Identifier").ok().and_then(|f| f.take(4096).read_to_end(&mut zone).ok()).map(|_| zone)
}

/// What came of taking things out.
#[derive(Default, Debug)]
pub struct Out { pub made: Vec<String>, pub files: usize, pub bad: Vec<(String, String)>, pub stopped: bool, pub err: Option<String>,
    /// Every file written, for copies only: just these are thrown away later.
    pub wrote: Vec<String> }
enum Fail { This(String), All(String), Stop }

impl Zip {
    pub fn at(&self, inner: &str) -> Option<u32> { inner.split('\\').filter(|c| !c.is_empty()).try_fold(0, |up, c| self.find.get(&(up, c.to_lowercase())).copied()) }
    fn entry(&self, i: u32) -> Entry { let n = &self.nodes[i as usize]; Entry { key: sort_key(&n.name), name: n.name.clone(), attr: if n.dir { fs::FILE_ATTRIBUTE_DIRECTORY } else { fs::FILE_ATTRIBUTE_NORMAL }, size: n.size, time: n.time, full: None, free: None } }
    pub fn list(&self, inner: &str) -> Result<Vec<Entry>, String> {
        let i = self.at(inner).filter(|i| self.nodes[*i as usize].dir).ok_or("This folder is not in the zip file.")?;
        Ok(self.nodes[i as usize].kids.iter().map(|k| self.entry(*k)).collect())
    }
    /// Everything below a folder whose name matches, with its full path.
    pub fn search(&self, inner: &str, words: &[&str], most: usize) -> (Vec<Entry>, usize) {
        let (mut v, mut seen) = (vec![], 0);
        let mut todo: Vec<(u32, String)> = self.at(inner).map(|i| (i, if inner.is_empty() { self.path.clone() } else { join(&self.path, inner) })).into_iter().collect();
        while let Some((i, dir)) = todo.pop() {
            for k in &self.nodes[i as usize].kids {
                let n = &self.nodes[*k as usize];
                seen += 1;
                let low = n.name.to_lowercase();
                if v.len() < most && words.iter().all(|w| matches(&low, w)) { v.push(Entry { full: Some(join(&dir, &n.name)), ..self.entry(*k) }) }
                if n.dir { todo.push((*k, join(&dir, &n.name))) }
            }
        }
        (v, seen)
    }
    pub fn is_dir(&self, inner: &str) -> bool { self.at(inner).is_some_and(|i| self.nodes[i as usize].dir) }
    /// The one folder that holds everything, if there is one.
    pub fn only_folder(&self) -> Option<String> { match self.nodes[0].kids[..] { [k] if self.nodes[k as usize].dir => Some(self.nodes[k as usize].name.clone()), _ => None } }

    /// Writes items into `dest`, which has to exist, or into a new folder there. Never writes to anything that was there before.
    pub fn extract(&self, picks: &[String], dest: &str, folder: Option<&str>, stop: &AtomicBool, step: &mut dyn FnMut(u64, u64)) -> Out {
        let (mut out, copy) = (Out::default(), passing(dest));
        let picks: Vec<u32> = if picks.is_empty() { self.nodes[0].kids.clone() } else { picks.iter().filter_map(|p| self.at(p)).filter(|i| *i != 0).collect() };
        let (mut total, mut files, mut locked, mut todo) = (0u64, 0usize, 0usize, picks.clone());
        while let Some(i) = todo.pop() { let n = &self.nodes[i as usize]; todo.extend(&n.kids); if !n.dir { files += 1; locked += n.locked as usize; total = total.saturating_add(n.size) } }
        if picks.is_empty() { out.err = Some("There is nothing in there to extract.".into()); return out }
        if files > 0 && files == locked { out.err = Some("This zip file is locked with a password. Plume cannot open those.".into()); return out }
        let mut free = 0u64;
        if unsafe { fs::GetDiskFreeSpaceExW(wide(&join(dest, "")).as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } != 0 && total > free { out.err = Some(format!("Not enough space: this needs {}, and {} is free.", size_text(total), size_text(free))); return out }
        let mut f = match File::open(long(&self.path)) { Ok(f) => f, Err(e) => { out.err = Some(trouble(e)); return out } };
        let refused = |e: std::io::Error| match e.raw_os_error() { Some(5) => "Windows does not let you add anything there. Choose another place with \"Extract to\".".to_string(), Some(2 | 3) => "The folder to extract to does not exist anymore.".into(), _ => format!("Nothing was extracted: {}", e.to_string().split(" (os error").next().unwrap_or("")) };
        let root = match folder {
            Some(n) => match fresh_dir(dest, n) { Ok(p) => { out.made.push(p.clone()); p } Err(e) => { out.err = Some(refused(e)); return out } },
            None => dest.to_string(),
        };
        let mut done = 0u64;
        let mut buf = vec![0u8; 256 << 10];
        let mut todo: Vec<(u32, String, bool)> = picks.into_iter().rev().map(|i| (i, root.clone(), folder.is_none())).collect();
        while let Some((i, dir, top)) = todo.pop() {
            if stop.load(SeqCst) { out.stopped = true; break }
            let n = &self.nodes[i as usize];
            if n.dir {
                match fresh_dir(&dir, &n.name) {
                    Ok(p) => { if top { out.made.push(p.clone()) } todo.extend(n.kids.iter().rev().map(|k| (*k, p.clone(), false))) }
                    Err(e) => { if top && out.made.is_empty() { out.err = Some(refused(e)); break } out.bad.push((n.name.clone(), e.to_string())) }
                }
                continue;
            }
            let before = done;
            match self.write(n, &mut f, &dir, &mut buf, stop, &mut |k| { done += k; step(done, total) }) {
                Ok(p) => { out.files += 1; if copy { out.wrote.push(p.clone()) } if top { out.made.push(p) } }
                Err(Fail::This(e)) => { done = before + n.size; out.bad.push((n.name.clone(), e)) }
                Err(Fail::All(e)) => { out.err = Some(e); break }
                Err(Fail::Stop) => { out.stopped = true; break }
            }
        }
        out
    }
    /// Writes one file. What could not be finished does not stay behind.
    fn write(&self, n: &Node, f: &mut File, dir: &str, buf: &mut [u8], stop: &AtomicBool, step: &mut dyn FnMut(u64)) -> Result<String, Fail> {
        let this = |s: &str| Fail::This(s.into());
        let broken = || this("it is damaged");
        if n.locked { return Err(this("it is locked with a password")) }
        if !matches!(n.method, 0 | 8 | 9) { return Err(this("it is packed in a way Plume cannot read")) }
        let h = part(f, n.at, 30).filter(|h| h.starts_with(b"PK\x03\x04")).ok_or_else(broken)?;
        f.seek(SeekFrom::Current((u16_(&h, 26) + u16_(&h, 28)) as i64)).map_err(|_| broken())?;
        let raw = BufReader::with_capacity(128 << 10, (&mut *f).take(n.packed));
        let mut from: Box<dyn Read> = match n.method { 0 => Box::new(raw), 8 => Box::new(flate2::bufread::DeflateDecoder::new(raw)), _ => Box::new(deflate64::Deflate64Decoder::with_buffer(raw)) };
        let stuck = |e: std::io::Error| match e.raw_os_error() { Some(39 | 112) => Fail::All("The disk is full. What was extracted before is still there.".into()), _ => Fail::This(e.to_string().split(" (os error").next().unwrap_or("").into()) };
        let (path, mut to) = fresh_file(dir, &n.name).map_err(stuck)?;
        let r = (|| {
            let (mut crc, mut size) = (flate2::Crc::new(), 0u64);
            loop {
                if stop.load(SeqCst) { return Err(Fail::Stop) }
                let k = match from.read(buf) { Ok(0) => break, Ok(k) => k, Err(e) if e.kind() == ErrorKind::Interrupted => continue, Err(_) => return Err(broken()) };
                size += k as u64;
                // More than it promised: damaged, or made to fill the disk.
                if size > n.size { return Err(broken()) }
                crc.update(&buf[..k]);
                to.write_all(&buf[..k]).map_err(stuck)?;
                step(k as u64);
            }
            if size != n.size || crc.sum() != n.crc { return Err(broken()) }
            Ok(())
        })();
        if let Err(e) = r { drop(to); let _ = std::fs::remove_file(long(&path)); return Err(e) }
        // Not every disk can hold these two, and the file is fine without them.
        if let Some(z) = &self.zone { let _ = std::fs::write(long(&path) + ":Zone.Identifier", z); }
        if n.time > 116_444_736_000_000_000 { let _ = to.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_nanos((n.time - 116_444_736_000_000_000).saturating_mul(100))); }
        Ok(path)
    }
}
/// Tries names until one is free. Creating is the test, so nothing can slip in between.
fn fresh<T>(dir: &str, name: &str, folder: bool, make: impl Fn(&str) -> std::io::Result<T>) -> std::io::Result<(String, T)> {
    for n in 1..10_000 {
        let p = join(dir, &if n == 1 { name.to_string() } else { numbered(name, n, folder) });
        match make(&long(&p)) { Ok(t) => return Ok((p, t)), Err(e) if e.kind() == ErrorKind::AlreadyExists || std::fs::symlink_metadata(long(&p)).is_ok() => {} Err(e) => return Err(e) }
    }
    Err(ErrorKind::AlreadyExists.into())
}
fn fresh_dir(dir: &str, name: &str) -> std::io::Result<String> { fresh(dir, name, true, |p| std::fs::create_dir(p)).map(|r| r.0) }
fn fresh_file(dir: &str, name: &str) -> std::io::Result<(String, File)> { fresh(dir, name, false, |p| OpenOptions::new().write(true).create_new(true).share_mode(7).open(p)) }

/// The folder name for everything in a zip.
pub fn stem(zip: &str) -> String { let n = leaf(zip); tame(n.get(..n.len().saturating_sub(4)).unwrap_or("")).filter(|s| !s.is_empty()).unwrap_or("Extracted".into()) }

// Copies for looking at a file inside a zip, or for pasting it somewhere

/// Whether something is only a copy that goes away again.
pub fn passing(path: &str) -> bool { within(path, &copies().to_string_lossy()) }
fn copies() -> std::path::PathBuf { std::env::temp_dir().join(if cfg!(test) { "Plume Files test" } else { "Plume Files" }) }
/// A new empty folder for copies.
pub fn copy_room() -> Result<String, String> {
    let d = copies();
    std::fs::create_dir_all(&d).and_then(|_| fresh_dir(&d.to_string_lossy(), &format!("{}", std::process::id()))).map_err(|e| format!("No copy could be made: {e}"))
}
const LIST: &str = ".list";
fn stamp(p: &str) -> Option<(u64, u64)> { std::fs::symlink_metadata(long(p)).ok().filter(|m| m.is_file()).map(|m| (m.len(), std::os::windows::fs::MetadataExt::last_write_time(&m))) }
/// Writes down which copies were made, beside their folder. Without this list nothing is ever thrown away.
pub fn note_copies(room: &str, wrote: &[String]) {
    let t: String = wrote.iter().filter_map(|p| { let (len, time) = stamp(p)?; Some(format!("{len}|{time}|{}\n", p.get(room.len() + 1..)?)) }).collect();
    let _ = std::fs::write(long(&format!("{room}{LIST}")), t);
}
/// Removes the listed files that are still as they were, then folders with nothing left in them.
fn clear_room(dir: &str, inner: &str, known: &HashMap<&str, (u64, u64)>) {
    for e in std::fs::read_dir(long(dir)).into_iter().flatten().flatten() {
        let Ok(name) = e.file_name().into_string() else { continue };
        let (p, i) = (join(dir, &name), if inner.is_empty() { name } else { join(inner, &name) });
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() { clear_room(&p, &i, known) } else if kind.is_file() && known.get(i.as_str()).is_some_and(|k| stamp(&p) == Some(*k)) { drop_copy(&p) }
    }
    let _ = std::fs::remove_dir(long(dir));
}
/// Copies are read-only, so that goes first. One that is still open stays, and stays read-only.
fn drop_copy(p: &str) {
    let lock = |on: bool| if let Ok(m) = std::fs::metadata(long(p)) { let mut m = m.permissions(); if m.readonly() != on { m.set_readonly(on); let _ = std::fs::set_permissions(long(p), m); } };
    let was = std::fs::metadata(long(p)).is_ok_and(|m| m.permissions().readonly());
    lock(false);
    if std::fs::remove_file(long(p)).is_err() && was { lock(true) }
}
/// Throws away copies from more than two days ago. Files that are still open stay, and so does everything that Plume did not put there or that was changed since.
pub fn sweep(age: std::time::Duration) {
    let d = copies();
    if !std::fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir()) { return }
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t >= age));
        let path = e.path().to_string_lossy().into_owned();
        let Some(room) = path.strip_suffix(LIST).filter(|_| old && e.file_type().is_ok_and(|t| t.is_file())) else { continue };
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let known = text.lines().filter_map(|l| { let mut l = l.splitn(3, '|'); let (a, b) = (l.next()?.parse().ok()?, l.next()?.parse().ok()?); Some((l.next()?, (a, b))) }).collect();
        if std::fs::symlink_metadata(room).is_ok_and(|m| m.is_dir()) { clear_room(room, "", &known) }
        // The list stays for as long as the folder does.
        if matches!(std::fs::symlink_metadata(room), Err(e) if e.kind() == ErrorKind::NotFound) { let _ = std::fs::remove_file(&path); }
    }
}
/// Things that start a program or change settings. Those need the files around them and should not run from a copy.
const RUNS: &str = " exe com scr pif bat cmd ps1 ps1xml psc1 psm1 vbs vbe vb js jse ws wsf wsh wsc sct hta chm hlp lnk url website scf reg inf ins isp cpl jar jnlp msc msi msp msu mst msix msixbundle appx appxbundle appinstaller appref-ms application xbap xll gadget settingcontent-ms library-ms search-ms searchconnector-ms diagcab diagcfg diagpkg theme themepack deskthemepack rdp udl webpnp iso img vhd vhdx py pyw pyz pyzw ahk mdb mde ade adp mda mdw accdb accde accda ";
pub fn runs(name: &str) -> bool {
    let x = ext_of(name).to_lowercase();
    // Windows has a list too, which can grow with updates.
    !x.is_empty() && (RUNS.contains(&format!(" {x} ")) || unsafe { windows_sys::Win32::UI::Shell::AssocIsDangerous(wide(&format!(".{x}")).as_ptr()) != 0 })
}
/// Says what a zip holds that Plume leaves out.
pub fn left_out(n: usize) -> Option<String> { (n > 0).then(|| format!("{} with an unsafe name left out of this zip file.", if n == 1 { "1 item".into() } else { format!("{n} items") })) }

#[cfg(test)]
mod tests {
    use super::*;
    /// A zip put together by hand, so it can lie about anything.
    pub struct Item { name: Vec<u8>, data: Vec<u8>, packed: Vec<u8>, method: u16, flags: u16, crc: Option<u32>, size: Option<u64>, extra: Vec<u8>, attr: u32, by: u16 }
    fn it(name: &str, data: &[u8]) -> Item { Item { name: name.into(), data: data.into(), packed: data.into(), method: 0, flags: 0x800, crc: None, size: None, extra: vec![], attr: 0, by: 0 } }
    fn deflate(d: &[u8]) -> Vec<u8> { let mut e = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::default()); e.write_all(d).unwrap(); e.finish().unwrap() }
    fn z(items: &[Item], front: &[u8], fixed: bool, big: bool) -> Vec<u8> {
        let (mut b, mut dir) = (front.to_vec(), vec![]);
        let shift = if fixed { 0 } else { front.len() };
        let w2 = |b: &mut Vec<u8>, v: u64| b.extend((v as u16).to_le_bytes());
        let w4 = |b: &mut Vec<u8>, v: u64| b.extend((v as u32).to_le_bytes());
        for i in items {
            let at = (b.len() - shift) as u64;
            let (crc, size) = (i.crc.unwrap_or(sum(&i.data)) as u64, i.size.unwrap_or(i.data.len() as u64));
            b.extend(b"PK\x03\x04");
            for v in [20, i.flags as u64, i.method as u64, 0, 0x5b9f] { w2(&mut b, v) }
            for v in [crc, i.packed.len() as u64, size] { w4(&mut b, v) }
            w2(&mut b, i.name.len() as u64); w2(&mut b, 0);
            b.extend(&i.name); b.extend(&i.packed);
            let mut x = i.extra.clone();
            if big { w2(&mut x, 1); w2(&mut x, 24); for v in [size, i.packed.len() as u64, at] { x.extend(v.to_le_bytes()) } }
            dir.extend(b"PK\x01\x02");
            for v in [i.by as u64, 20, i.flags as u64, i.method as u64, 0, 0x5b9f] { w2(&mut dir, v) }
            w4(&mut dir, crc);
            for v in [i.packed.len() as u64, size] { w4(&mut dir, if big { 0xffff_ffff } else { v }) }
            for v in [i.name.len() as u64, x.len() as u64, 0, 0, 0] { w2(&mut dir, v) }
            w4(&mut dir, i.attr as u64); w4(&mut dir, if big { 0xffff_ffff } else { at });
            dir.extend(&i.name); dir.extend(x);
        }
        let at = (b.len() - shift) as u64;
        b.extend(&dir);
        let n = items.len() as u64;
        if big {
            let e = (b.len() - shift) as u64;
            b.extend(b"PK\x06\x06"); b.extend(44u64.to_le_bytes()); w2(&mut b, 45); w2(&mut b, 45); w4(&mut b, 0); w4(&mut b, 0);
            for v in [n, n, dir.len() as u64, at] { b.extend(v.to_le_bytes()) }
            b.extend(b"PK\x06\x07"); w4(&mut b, 0); b.extend(e.to_le_bytes()); w4(&mut b, 1);
        }
        b.extend(b"PK\x05\x06"); w4(&mut b, 0);
        for _ in 0..2 { w2(&mut b, if big { 0xffff } else { n }) }
        for v in [dir.len() as u64, at] { w4(&mut b, if big { 0xffff_ffff } else { v }) }
        w2(&mut b, 0);
        b
    }
    struct Room(String);
    impl Room {
        fn new(n: &str) -> Room { let p = std::env::temp_dir().join(format!("plume zip test {n} {}", std::process::id())); let _ = std::fs::remove_dir_all(&p); std::fs::create_dir_all(p.join("out")).unwrap(); Room(p.to_string_lossy().into()) }
        fn put(&self, b: &[u8]) -> String { let p = join(&self.0, "a.zip"); std::fs::write(&p, b).unwrap(); p }
        fn out(&self) -> String { join(&self.0, "out") }
        /// Everything that exists in the room besides the zip, as paths from the room.
        fn all(&self) -> Vec<String> {
            let (mut v, mut todo) = (vec![], vec![self.0.clone()]);
            while let Some(d) = todo.pop() { for e in std::fs::read_dir(&d).unwrap().flatten() { let p = join(&d, &e.file_name().to_string_lossy()); if e.path().is_dir() { todo.push(p.clone()) } v.push(p[self.0.len() + 1..].to_string()) } }
            v.retain(|p| p != "a.zip" && p != "out");
            v.sort();
            v
        }
        fn go(&self, b: &[u8]) -> Out { let p = self.put(b); let (z, _) = open(&p).unwrap(); z.extract(&[], &self.out(), None, &AtomicBool::new(false), &mut |_, _| {}) }
    }
    impl Drop for Room { fn drop(&mut self) { let _ = std::fs::remove_dir_all(long(&self.0)); } }
    fn names(z: &Zip, at: &str) -> Vec<String> { z.list(at).unwrap().into_iter().map(|e| e.name).collect() }

    #[test]
    fn paths_into_a_zip() {
        let r = Room::new("paths");
        let p = r.put(&z(&[it("a/b.txt", b"hi")], b"", false, false));
        assert_eq!(locate(&p), Some((p.clone(), "".into())));
        assert_eq!(locate(&join(&p, "a\\b.txt")), Some((p.clone(), "a\\b.txt".into())));
        assert_eq!(locate(&r.0), None);
        std::fs::create_dir(join(&r.0, "dir.zip")).unwrap();
        assert_eq!(locate(&join(&r.0, "dir.zip")), None);
        assert_eq!(locate(&join(&r.0, "none.zip")), None);
        assert!(maybe("C:\\A.ZIP\\x") && !maybe("C:\\zip\\x.zipx") && !maybe(""));
    }
    #[test]
    fn nothing_gets_out_of_the_folder() {
        let r = Room::new("slip");
        let bad = ["../up.txt", "..\\up.txt", "a/../../up.txt", "a/..\\../up.txt", ".. /up.txt", "/abs.txt", "\\\\srv\\share\\x.txt", "C:\\win.txt", "C:drive.txt", "D:/x/y.txt", "a.txt:stream", "CON", "nul.txt", "com1.log", "LPT\u{b9}", "dot.", "space ", "..", "...", "a\0b", "q?<>|\"*.txt", "rtl\u{202e}txt.exe", "./here.txt", "//?/C:/z.txt"];
        let o = r.go(&z(&bad.map(|n| it(n, b"x")), b"", false, false));
        assert!(o.err.is_none(), "{o:?}");
        let all = r.all();
        assert!(all.iter().all(|p| p.starts_with("out\\")), "{all:?}");
        assert!(o.bad.is_empty(), "{o:?}");
        for n in ["out\\abs.txt", "out\\srv\\share\\x.txt", "out\\C_\\win.txt", "out\\C_drive.txt", "out\\a.txt_stream", "out\\_CON", "out\\_nul.txt", "out\\_com1.log", "out\\dot_", "out\\space_", "out\\a_b", "out\\rtl_txt.exe", "out\\here.txt"] { assert!(all.iter().any(|p| p == n), "{n} not in {all:?}") }
        let (zip, _) = open(&join(&r.0, "a.zip")).unwrap();
        assert_eq!(zip.skipped, 7);
    }
    #[test]
    fn nothing_is_overwritten() {
        let r = Room::new("over");
        for (n, t) in [("a.txt", "mine"), ("A (2).txt", "mine too")] { std::fs::write(join(&r.out(), n), t).unwrap() }
        std::fs::create_dir(join(&r.out(), "d")).unwrap();
        std::fs::write(join(&r.out(), "d\\in.txt"), "mine").unwrap();
        let o = r.go(&z(&[it("a.txt", b"1"), it("A.TXT", b"2"), it("d/in.txt", b"3"), it("d", b"4"), it("x", b"5"), it("x/y", b"6")], b"", false, false));
        assert_eq!((o.files, o.bad.len()), (6, 0), "{o:?}");
        let read = |n: &str| std::fs::read_to_string(join(&r.out(), n)).unwrap();
        assert_eq!((read("a.txt"), read("A (2).txt"), read("d\\in.txt")), ("mine".into(), "mine too".into(), "mine".into()));
        assert_eq!(r.all().len(), 4 + 8, "{:?}", r.all());
        assert!(o.made.iter().all(|p| std::fs::metadata(p).is_ok()) && o.made.len() == 6);
    }
    #[test]
    fn contents_come_out_right() {
        let r = Room::new("right");
        let text = "Plume ".repeat(200_000).into_bytes();
        for (front, fixed, big) in [(&b""[..], false, false), (b"MZ stub", false, false), (b"MZ stub", true, false), (b"", false, true), (b"MZ stub", false, true), (b"MZ stub", true, true)] {
            // With `fixed` the positions count the part in front.
            let mut t = it("T/big.txt", &text); (t.packed, t.method) = (deflate(&text), 8);
            t.extra = [0x55, 0x54, 5, 0, 1].into_iter().chain(1_700_000_000u32.to_le_bytes()).collect();
            let b = z(&[t, it("T/empty", b""), it("T/none/", b"")], front, fixed, big);
            let p = r.put(&b);
            let (zip, _) = open(&p).unwrap_or_else(|e| panic!("{fixed} {big} {e}"));
            assert_eq!(names(&zip, "t"), ["big.txt", "empty", "none"]);
            assert_eq!(zip.only_folder().as_deref(), Some("T"));
            assert_eq!(zip.list("T").unwrap()[0].size, text.len() as u64);
            let mut last = (0, 0);
            let o = zip.extract(&["T\\big.txt".into()], &r.out(), None, &AtomicBool::new(false), &mut |a, b| last = (a, b));
            assert_eq!((o.files, last), (1, (text.len() as u64, text.len() as u64)), "{o:?}");
            assert!(std::fs::read(&o.made[0]).unwrap() == text);
            assert_eq!(std::fs::metadata(&o.made[0]).unwrap().modified().unwrap(), std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000));
            std::fs::remove_file(&o.made[0]).unwrap();
        }
    }
    /// Written by hand from the format, as nothing here can write Deflate64: "abc", then copies longer than plain Deflate can hold, one of them from farther back than it can reach.
    #[test]
    fn deflate64_comes_out_right() {
        let (mut b, mut n) = (vec![0u8], 0u32);
        let mut bit = |v: u32| { if n == 8 { b.push(0); n = 0 } *b.last_mut().unwrap() |= (v as u8) << n; n += 1 };
        let low = |v: u32, c: u32| (0..c).map(move |i| v >> i & 1);
        let code = |v: u32, c: u32| (0..c).rev().map(move |i| v >> i & 1);
        let mut all: Vec<u32> = low(1, 1).chain(low(1, 2)).collect();
        for c in b"abc" { all.extend(code(0x30 + *c as u32, 8)) }
        let mut want = b"abc".to_vec();
        // Length code 285 is 3 and 16 bits more here, distance code 30 is 32769 and 14 bits more.
        for (len, dist) in [(60_000u32, 3u32), (3, 40_001), (65_538, 49_152)] {
            all.extend(code(0xc5, 8).chain(low(len - 3, 16)));
            if dist == 3 { all.extend(code(2, 5)) } else { all.extend(code(30, 5).chain(low(dist - 32_769, 14))) }
            for _ in 0..len { want.push(want[want.len() - dist as usize]) }
        }
        all.extend([0; 7]);
        all.into_iter().for_each(&mut bit);
        let r = Room::new("d64");
        let mut i = it("x.bin", &want); (i.packed, i.method) = (b, 9);
        let o = r.go(&z(&[i], b"", false, false));
        assert_eq!((o.files, o.bad.len()), (1, 0), "{o:?}");
        assert!(std::fs::read(join(&r.out(), "x.bin")).unwrap() == want);
    }
    #[test]
    fn damaged_parts_do_not_stay() {
        let r = Room::new("bad");
        let v = |f: fn(&mut Item)| { let mut i = it("x.txt", b"hello hello hello"); (i.packed, i.method) = (deflate(&i.data), 8); f(&mut i); i };
        let items = [v(|i| i.crc = Some(1)), v(|i| i.size = Some(3)), v(|i| i.size = Some(900)), v(|i| i.packed.truncate(4)), v(|i| i.packed = vec![0xff; 40]), v(|i| i.method = 14), v(|i| i.flags |= 1), v(|i| { i.method = 9; i.packed = vec![7; 30] }), v(|_| {})];
        let o = r.go(&z(&items, b"", false, false));
        assert_eq!((o.files, o.bad.len()), (1, 8), "{o:?}");
        assert_eq!(r.all().len(), 1);
        let o = r.go(&z(&[v(|i| i.flags |= 1)], b"", false, false));
        assert!(o.err.unwrap().contains("password"));
        let o = r.go(&z(&[v(|i| i.size = Some(0xffff_fff0)), v(|i| i.extra = [1, 0, 8, 0].into_iter().chain((1u64 << 60).to_le_bytes()).collect())], b"", false, false));
        assert!(o.err.is_none());
        let mut huge = v(|i| i.size = Some(0xffff_ffff)); huge.extra = [1, 0, 8, 0].into_iter().chain((1u64 << 60).to_le_bytes()).collect();
        assert!(r.go(&z(&[huge], b"", false, false)).err.unwrap().starts_with("Not enough space"));
    }
    #[test]
    fn broken_files_never_crash() {
        let r = Room::new("fuzz");
        let mut t = it("d/t.txt", &[b'a'; 300]); (t.packed, t.method) = (deflate(&t.data), 8);
        let good = [z(&[t, it("b", b"bb")], b"", false, false), z(&[it("d/x", b"x")], b"", false, true)];
        let mut seed = 7u64;
        let mut rnd = || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed };
        let run = |b: &[u8]| { let p = r.put(b); let mut f = File::open(&p).unwrap(); if let Ok(z) = read(&mut f, b.len() as u64, &p) { let o = z.extract(&[], &r.out(), None, &AtomicBool::new(false), &mut |_, _| {}); for m in o.made { let _ = std::fs::remove_dir_all(long(&m)); let _ = std::fs::remove_file(long(&m)); } } };
        for g in &good {
            for n in (0..g.len()).step_by(3) { run(&g[..n]) }
            for _ in 0..400 { let mut b = g.clone(); for _ in 0..1 + rnd() % 4 { let i = rnd() as usize % b.len(); b[i] = if rnd() % 3 == 0 { 0xff } else { rnd() as u8 } } run(&b) }
        }
        for n in [0, 1, 21, 22, 23, 500] { run(&(0..n).map(|_| rnd() as u8).collect::<Vec<_>>()) }
        assert!(r.all().iter().all(|p| p.starts_with("out\\")));
        assert!(open(&r.put(b"not a zip")).err().unwrap() == BROKEN && open(&join(&r.0, "none.zip")).err().unwrap().contains("exist"));
    }
    #[test]
    fn many_equal_names_are_quick() {
        let r = Room::new("many");
        let t = std::time::Instant::now();
        let items: Vec<Item> = (0..60_000).map(|_| it("same.txt", b"")).collect();
        let (zip, _) = open(&r.put(&z(&items, b"", false, false))).unwrap();
        assert_eq!(zip.list("").unwrap().len(), 60_000);
        assert!(t.elapsed().as_secs() < 20);
        let deep = "a/".repeat(5000);
        let (zip, _) = open(&r.put(&z(&[it(&deep, b"")], b"", false, false))).unwrap();
        assert_eq!(zip.skipped, 1);
    }
    #[test]
    fn names_in_other_alphabets() {
        let r = Room::new("abc");
        let mut old = it("", b"1"); (old.name, old.flags) = (vec![b'G', 0x81, b'n'], 0);
        let mut x = it("", b"1"); (x.name, x.flags) = (b"?.txt".to_vec(), 0);
        x.extra = [0x75, 0x70, 11, 0, 1].into_iter().chain(sum(b"?.txt").to_le_bytes()).chain("ż.txt".bytes()).collect();
        let (zip, _) = open(&r.put(&z(&[it("zażółć/日本.txt", b"1"), old, x], b"", false, false))).unwrap();
        let v = names(&zip, "");
        assert_eq!((v[0].as_str(), v[2].as_str()), ("zażółć", "ż.txt"));
        assert!(v[1].starts_with('G') && v[1].ends_with('n') && v[1].chars().count() == 3);
        assert_eq!(names(&zip, "ZAŻÓŁĆ"), ["日本.txt"]);
        assert_eq!(zip.search("", &["日本"], 10).0[0].full.as_deref(), Some(join(&join(&r.0, "a.zip"), "zażółć\\日本.txt").as_str()));
    }
    #[test]
    fn downloads_stay_marked_and_stop_works() {
        let r = Room::new("zone");
        let p = r.put(&z(&[it("d/a.exe", b"x"), it("b.txt", b"y")], b"", false, false));
        std::fs::write(p.clone() + ":Zone.Identifier", "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        let (zip, _) = open(&p).unwrap();
        let o = zip.extract(&[], &r.out(), Some("Box"), &AtomicBool::new(false), &mut |_, _| {});
        assert_eq!(o.made, [join(&r.out(), "Box")]);
        for n in ["Box\\d\\a.exe", "Box\\b.txt"] { assert!(std::fs::read_to_string(join(&r.out(), n) + ":Zone.Identifier").unwrap().contains("ZoneId=3")) }
        let stop = AtomicBool::new(false);
        let o = zip.extract(&[], &r.out(), Some("Box"), &stop, &mut |_, _| stop.store(true, SeqCst));
        assert!(o.stopped && o.made == [join(&r.out(), "Box (2)")]);
    }
    #[test]
    fn long_paths() {
        let r = Room::new("long");
        let deep = format!("{}/", "a".repeat(200)).repeat(5) + "end.txt";
        let o = r.go(&z(&[it(&deep, b"far")], b"", false, false));
        assert_eq!((o.files, o.bad.len()), (1, 0), "{o:?}");
    }
    #[test]
    fn old_copies_go() {
        let a = copy_room().unwrap();
        let b = copy_room().unwrap();
        assert!(a != b);
        std::fs::write(join(&a, "x"), "x").unwrap();
        // Copies in a folder, one of them changed since, and somebody's own file beside them.
        std::fs::create_dir(join(&b, "d")).unwrap();
        for n in ["d\\copy.txt", "d\\changed.txt"] { std::fs::write(join(&b, n), "abc").unwrap() }
        note_copies(&a, &[join(&a, "x")]);
        note_copies(&b, &["d\\copy.txt", "d\\changed.txt"].map(|n| join(&b, n)));
        std::fs::write(join(&b, "d\\changed.txt"), "abcd").unwrap();
        std::fs::write(join(&b, "d\\My letter.docx"), "mine").unwrap();
        // A folder without a list, as after a crash, is left alone.
        let c = copy_room().unwrap();
        std::fs::write(join(&c, "y"), "y").unwrap();
        let mut p = std::fs::metadata(join(&a, "x")).unwrap().permissions(); p.set_readonly(true);
        std::fs::set_permissions(join(&a, "x"), p).unwrap();
        sweep(std::time::Duration::from_secs(3600));
        assert!(std::fs::metadata(&a).is_ok());
        sweep(std::time::Duration::ZERO);
        assert!(std::fs::metadata(&a).is_err() && std::fs::metadata(format!("{a}{LIST}")).is_err());
        let left = |p: &str| { let mut v: Vec<_> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect(); v.sort(); v };
        assert_eq!((left(&join(&b, "d")), left(&c)), (vec!["My letter.docx".to_string(), "changed.txt".into()], vec!["y".to_string()]));
        // A copy that is still open stays, and goes the next time.
        let o = copy_room().unwrap();
        std::fs::write(join(&o, "x"), "x").unwrap();
        note_copies(&o, &[join(&o, "x")]);
        let held = OpenOptions::new().read(true).share_mode(1).open(join(&o, "x")).unwrap();
        sweep(std::time::Duration::ZERO);
        assert!(std::fs::metadata(join(&o, "x")).is_ok());
        drop(held);
        sweep(std::time::Duration::ZERO);
        assert!(std::fs::metadata(&o).is_err());
        for p in [&b, &c] { std::fs::remove_dir_all(p).unwrap() }
        std::fs::remove_file(format!("{b}{LIST}")).unwrap();
        let _ = std::fs::remove_dir(copies());
    }
    #[test]
    fn programs_are_told_from_documents() {
        for x in RUNS.split_whitespace() { assert!(runs(&format!("a.{x}")) && runs(&format!("A.{}", x.to_uppercase())), "{x}") }
        for x in ["zip", "txt", "pdf", "docx", "xlsx", "pptx", "jpg", "png", "gif", "webp", "svg", "mp3", "mp4", "mkv", "csv", "json", "xml", "htm", "html", "md", "log", "ini", "rtf", "odt", "7z", "rar", "ttf", "psd", "blend", "rbxl", "lua", "rs"] { assert!(!runs(&format!("a.{x}")), "{x}") }
        assert!(!runs("exe") && !runs("Makefile"));
    }
}

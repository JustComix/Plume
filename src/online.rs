//! Weather (Open-Meteo, over HTTPS) and the track Windows says is playing.
//! Nothing is requested unless a weather widget exists and the user picked a city.
use crate::win::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Networking::WinHttp::*;

// ---- JSON ----

#[derive(Debug, Clone, PartialEq)]
pub enum J { Null, Bool(bool), Num(f64), Str(String), Arr(Vec<J>), Obj(Vec<(String, J)>) }
impl J {
    pub fn parse(s: &str) -> Option<J> { let (b, mut i) = (s.as_bytes(), 0); let v = Self::val(b, &mut i, 0)?; Self::ws(b, &mut i); (i == b.len()).then_some(v) }
    pub fn get(&self, k: &str) -> &J { if let J::Obj(o) = self { if let Some(v) = o.iter().find(|x| x.0 == k) { return &v.1 } } &J::Null }
    pub fn num(&self) -> Option<f32> { if let J::Num(n) = self { Some(*n as f32) } else { None } }
    pub fn str(&self) -> &str { if let J::Str(s) = self { s } else { "" } }
    pub fn arr(&self) -> &[J] { if let J::Arr(a) = self { a } else { &[] } }
    fn ws(b: &[u8], i: &mut usize) { while b.get(*i).is_some_and(|c| c.is_ascii_whitespace()) { *i += 1 } }
    fn val(b: &[u8], i: &mut usize, depth: u32) -> Option<J> {
        if depth > 24 { return None }
        Self::ws(b, i);
        let word = |i: &mut usize, w: &str, v: J| if b[*i..].starts_with(w.as_bytes()) { *i += w.len(); Some(v) } else { None };
        match *b.get(*i)? {
            b'"' => Self::string(b, i).map(J::Str),
            b't' => word(i, "true", J::Bool(true)),
            b'f' => word(i, "false", J::Bool(false)),
            b'n' => word(i, "null", J::Null),
            c @ (b'[' | b'{') => {
                *i += 1;
                let (mut a, mut o) = (vec![], vec![]);
                let end = if c == b'[' { b']' } else { b'}' };
                loop {
                    Self::ws(b, i);
                    if *b.get(*i)? == end { *i += 1; break }
                    if !a.is_empty() || !o.is_empty() { if b[*i] != b',' { return None } *i += 1; Self::ws(b, i) }
                    if c == b'[' { a.push(Self::val(b, i, depth + 1)?) } else {
                        let k = Self::string(b, i)?;
                        Self::ws(b, i);
                        if *b.get(*i)? != b':' { return None }
                        *i += 1;
                        o.push((k, Self::val(b, i, depth + 1)?));
                    }
                }
                Some(if c == b'[' { J::Arr(a) } else { J::Obj(o) })
            }
            _ => {
                let s = *i;
                while b.get(*i).is_some_and(|c| c.is_ascii_digit() || b"+-.eE".contains(c)) { *i += 1 }
                std::str::from_utf8(&b[s..*i]).ok()?.parse().ok().map(J::Num)
            }
        }
    }
    fn string(b: &[u8], i: &mut usize) -> Option<String> {
        if *b.get(*i)? != b'"' { return None }
        *i += 1;
        let mut v = vec![];
        loop {
            let c = *b.get(*i)?;
            *i += 1;
            match c {
                b'"' => return String::from_utf8(v).ok(),
                b'\\' => {
                    let e = *b.get(*i)?;
                    *i += 1;
                    match e {
                        b'n' => v.push(b'\n'), b't' => v.push(b'\t'), b'r' | b'b' | b'f' => {}
                        b'u' => {
                            let h = u32::from_str_radix(std::str::from_utf8(b.get(*i..*i + 4)?).ok()?, 16).ok()?;
                            *i += 4;
                            v.extend(char::from_u32(h).unwrap_or('\u{FFFD}').to_string().bytes());
                        }
                        e => v.push(e),
                    }
                }
                c => v.push(c),
            }
        }
    }
}

fn https_get(host: &str, path: &str) -> Option<String> {
    String::from_utf8(fetch(&format!("https://{host}{path}"), 300_000, &|_| true).ok()?).ok()
}
/// Downloads up to `cap` bytes. `on` hears how much has arrived and can stop it by returning false. The error is the HTTP status, or 0.
pub fn fetch(url: &str, cap: usize, on: &dyn Fn(usize) -> bool) -> Result<Vec<u8>, u32> {
    let (tls, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        // Plain HTTP exists for tests against this computer only.
        None if cfg!(feature = "test-input") => (false, url.strip_prefix("http://").ok_or(0u32)?),
        None => return Err(0),
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (host, port) = match host.split_once(':') { Some((h, p)) => (h, p.parse().map_err(|_| 0u32)?), None => (host, if tls { 443 } else { 80 }) };
    unsafe {
        struct Hnd(*mut std::ffi::c_void);
        impl Drop for Hnd { fn drop(&mut self) { if !self.0.is_null() { unsafe { WinHttpCloseHandle(self.0); } } } }
        let nul = std::ptr::null();
        let s = Hnd(WinHttpOpen(wide("Plume").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, nul, nul, 0));
        WinHttpSetTimeouts(s.0, 8000, 8000, 8000, 8000);
        let c = Hnd(WinHttpConnect(s.0, wide(host).as_ptr(), port, 0));
        let r = Hnd(WinHttpOpenRequest(c.0, wide("GET").as_ptr(), wide(path).as_ptr(), nul, nul, std::ptr::null(), if tls { WINHTTP_FLAG_SECURE } else { 0 }));
        if r.0.is_null() || WinHttpSendRequest(r.0, nul, 0, std::ptr::null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(r.0, std::ptr::null_mut()) == 0 { return Err(0) }
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, nul, &mut code as *mut _ as _, &mut n, std::ptr::null_mut());
        if code != 200 { return Err(code) }
        let (mut out, mut b) = (vec![], [0u8; 8192]);
        loop {
            let mut got = 0;
            if WinHttpReadData(r.0, b.as_mut_ptr() as _, b.len() as u32, &mut got) == 0 { return Err(0) }
            if got == 0 { return Ok(out) }
            out.extend(&b[..got as usize]);
            if out.len() > cap || !on(out.len()) { return Err(0) }
        }
    }
}

// ---- weather ----

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Day { pub date: (u16, u16, u16), pub code: i32, pub hi: f32, pub lo: f32 }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weather { pub temp: f32, pub feels: f32, pub code: i32, pub day: bool, pub hum: f32, pub wind: f32, pub days: Vec<Day> }
#[derive(Clone, Debug)]
pub struct Place { pub name: String, pub region: String, pub lat: f32, pub lon: f32 }

struct Wx { now: Option<Weather>, at: Option<Instant>, ok: bool, busy: bool, loc: (f32, f32) }
static WX: Mutex<Wx> = Mutex::new(Wx { now: None, at: None, ok: false, busy: false, loc: (0., 0.) });
static FOUND: Mutex<Option<Vec<Place>>> = Mutex::new(None);

pub fn weather() -> Option<Weather> { WX.lock().unwrap().now.clone() }
pub fn weather_failed() -> bool { let w = WX.lock().unwrap(); !w.ok && !w.busy && w.at.is_some() }

fn read_weather(t: &str) -> Option<Weather> {
    let j = J::parse(t)?;
    let (c, d) = (j.get("current"), j.get("daily"));
    let n = |k: &str| c.get(k).num();
    let days = d.get("time").arr().iter().enumerate().filter_map(|(i, t)| {
        let mut p = t.str().split('-').map(|x| x.parse::<u16>().ok());
        let at = |k: &str| d.get(k).arr().get(i).and_then(J::num);
        Some(Day { date: (p.next()??, p.next()??, p.next()??), code: at("weather_code")? as i32, hi: at("temperature_2m_max")?, lo: at("temperature_2m_min")? })
    }).collect();
    Some(Weather { temp: n("temperature_2m")?, feels: n("apparent_temperature")?, code: n("weather_code")? as i32, day: n("is_day")? != 0., hum: n("relative_humidity_2m").unwrap_or(0.), wind: n("wind_speed_10m").unwrap_or(0.), days })
}

/// Refreshes every 30 minutes, or 3 minutes after a failure. Called once a second.
pub fn want_weather(loc: Option<(f32, f32)>, bar: H) {
    let Some(loc) = loc else { return };
    let mut w = WX.lock().unwrap();
    let moved = w.loc != loc;
    if w.busy || (!moved && w.at.is_some_and(|t| t.elapsed().as_secs() < if w.ok { 1800 } else { 180 })) { return }
    if moved { w.now = None }
    w.busy = true; w.loc = loc; w.at = Some(Instant::now());
    drop(w);
    std::thread::spawn(move || {
        // Two decimals is about a kilometre: enough for a forecast.
        let r = https_get("api.open-meteo.com", &format!("/v1/forecast?latitude={:.2}&longitude={:.2}&current=temperature_2m,apparent_temperature,weather_code,is_day,relative_humidity_2m,wind_speed_10m&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=6", loc.0, loc.1)).and_then(|t| read_weather(&t));
        let mut w = WX.lock().unwrap();
        w.busy = false;
        w.ok = r.is_some();
        if r.is_some() { w.now = r }
        drop(w);
        unsafe { PostMessageW(bar as _, M_WIDGET, 0, 0); }
    });
}

fn encode(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }
/// Looks up a city name. The answer arrives as M_WIDGET, then `found` returns it once.
pub fn search(q: String, h: H) {
    std::thread::spawn(move || {
        let r = https_get("geocoding-api.open-meteo.com", &format!("/v1/search?count=6&language=en&format=json&name={}", encode(q.trim()))).and_then(|t| J::parse(&t)).map(|j| {
            j.get("results").arr().iter().filter_map(|p| Some(Place {
                name: p.get("name").str().replace(['\n', '\r'], " "),
                region: [p.get("admin1").str(), p.get("country").str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(", "),
                lat: p.get("latitude").num()?, lon: p.get("longitude").num()?,
            })).collect()
        });
        *FOUND.lock().unwrap() = Some(r.unwrap_or_else(|| vec![Place { name: String::new(), region: "Could not reach the weather service".into(), lat: 0., lon: 0. }]));
        unsafe { PostMessageW(h as _, M_WIDGET, 0, 0); }
    });
}
pub fn found() -> Option<Vec<Place>> { FOUND.lock().unwrap().take() }

// ---- now playing ----

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media { pub title: String, pub artist: String, pub playing: bool, pub pos: i32, pub len: i32 }
static MEDIA: Mutex<Option<Media>> = Mutex::new(None);
static MON: AtomicBool = AtomicBool::new(false);
static MGEN: AtomicU32 = AtomicU32::new(0);
pub fn media() -> Option<Media> { MEDIA.lock().unwrap().clone() }

static QUIET: AtomicBool = AtomicBool::new(false);
pub fn quiet(on: bool) { QUIET.store(on, Relaxed) }
pub fn want_media(on: bool, bar: H) {
    if MON.swap(on, Relaxed) == on { return }
    let g = MGEN.fetch_add(1, Relaxed) + 1;
    if !on { *MEDIA.lock().unwrap() = None; return }
    std::thread::spawn(move || {
        use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Mgr;
        use windows::Win32::System::Com::*;
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let mut mgr = None;
        while MGEN.load(Relaxed) == g {
            if mgr.is_none() { mgr = Mgr::RequestAsync().and_then(|a| a.join()).ok() }
            let now = mgr.as_ref().and_then(|m| read_media(m).ok()).filter(|m| !m.title.is_empty());
            if MGEN.load(Relaxed) != g { break }
            let mut m = MEDIA.lock().unwrap();
            if *m != now { *m = now; unsafe { PostMessageW(bar as _, M_WIDGET, 0, 0); } }
            drop(m);
            std::thread::sleep(Duration::from_millis(900));
            // Nobody sees the title while a game covers the bar, so look less often.
            for _ in 0..5 { if QUIET.load(Relaxed) && MGEN.load(Relaxed) == g { std::thread::sleep(Duration::from_millis(900)) } }
        }
    });
}
fn read_media(m: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager) -> windows::core::Result<Media> {
    let s = m.GetCurrentSession()?;
    let p = s.TryGetMediaPropertiesAsync()?.join()?;
    let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    let (mut pos, mut len) = (0, 0);
    if let Ok(t) = s.GetTimelineProperties() {
        len = t.EndTime()?.Duration;
        let mut f = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut f); }
        let since = ((f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64) - t.LastUpdatedTime()?.UniversalTime;
        pos = t.Position()?.Duration + if playing && (0..36_000_000_000 * 5).contains(&since) { since } else { 0 };
    }
    Ok(Media { title: p.Title()?.to_string(), artist: p.Artist()?.to_string(), playing, pos: (pos.min(len) / 10_000_000) as i32, len: (len / 10_000_000) as i32 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_a_forecast() {
        let t = r#"{"current":{"temperature_2m":5.9,"apparent_temperature":3.1,"weather_code":61,"is_day":0,"relative_humidity_2m":81,"wind_speed_10m":12.5},"daily":{"time":["2026-12-27","2026-12-28"],"weather_code":[3,71],"temperature_2m_max":[11.0,-1.5],"temperature_2m_min":[4,-6]}}"#;
        let w = read_weather(t).unwrap();
        assert_eq!((w.temp, w.code, w.day, w.days.len()), (5.9, 61, false, 2));
        assert_eq!(w.days[1], Day { date: (2026, 12, 28), code: 71, hi: -1.5, lo: -6. });
    }
    #[test]
    fn bad_json_is_refused_without_a_crash() {
        for t in ["", "{", "[1,", "{\"a\"}", "\"\\u12", "[1 2]", "nul", "{\"a\":1}x", &"[".repeat(5000)] { assert!(J::parse(t).is_none(), "{t:.20}") }
        assert!(read_weather("{\"error\":true}").is_none());
        assert_eq!(J::parse(r#"{"n":"Z\u00fcrich \"x\""}"#).unwrap().get("n").str(), "Zürich \"x\"");
    }
    #[test]
    fn city_names_cannot_add_url_parameters() { assert_eq!(encode("a&b=ü"), "a%26b%3D%C3%BC") }
}

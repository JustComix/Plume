//! Listens to what the PC is playing (WASAPI loopback) and turns it into a spectrum for the visualizers.
//! Sound is analysed in memory and thrown away. The thread exists only while a visualizer is on screen.
use crate::win::{H, M_WIDGET};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

pub const N: usize = 64;
const LEN: usize = 2048;
#[derive(Clone, Copy)]
pub struct Spec { pub bands: [f32; N], pub peaks: [f32; N], pub wave: [f32; 256], pub level: f32 }
pub const SILENT: Spec = Spec { bands: [0.; N], peaks: [0.; N], wave: [0.; 256], level: 0. };

static SPEC: Mutex<Spec> = Mutex::new(SILENT);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static ON: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU32 = AtomicU32::new(0);

pub fn spec() -> Spec { *SPEC.lock().unwrap() }
/// False during silence, so visualizers cost nothing while nothing plays.
pub fn active() -> bool { ACTIVE.load(Relaxed) }

pub fn want(on: bool, bar: H) {
    if ON.swap(on, Relaxed) == on { return }
    let g = GEN.fetch_add(1, Relaxed) + 1;
    if !on { ACTIVE.store(false, Relaxed); *SPEC.lock().unwrap() = SILENT; return }
    let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        while GEN.load(Relaxed) == g {
            // Fails while there is no output device, and when the device goes away. Try again shortly.
            if session(g, bar).is_err() { std::thread::sleep(Duration::from_millis(1000)) }
        }
        unsafe { CoUninitialize() }
    });
}
fn tell(bar: H) { unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(bar as _, M_WIDGET, 1, 0); } }

fn default_device() -> windows::core::Result<(IMMDevice, String)> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let d = e.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let p = d.GetId()?;
        let id = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        Ok((d, id))
    }
}

fn session(g: u32, bar: H) -> windows::core::Result<()> {
    unsafe {
        let (dev, id) = default_device()?;
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let f = client.GetMixFormat()?;
        let (ch, rate, bits) = ((*f).nChannels as usize, (*f).nSamplesPerSec as f32, (*f).wBitsPerSample);
        let r = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 1_000_000, 0, f, None);
        CoTaskMemFree(Some(f as _));
        r?;
        let cap: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let (mut ring, mut at) = (vec![0f32; LEN], 0usize);
        let mut put = |ring: &mut Vec<f32>, v: f32| { ring[at] = v; at = (at + 1) % LEN; at };
        let (mut last, mut packet, mut loud, mut checked) = (Instant::now(), Instant::now(), Instant::now() - Duration::from_secs(9), Instant::now());
        let mut head = 0;
        let mut an = Analyser::new(rate);
        while GEN.load(Relaxed) == g {
            std::thread::sleep(Duration::from_millis(if active() { 15 } else { 70 }));
            let dt = last.elapsed().as_secs_f32().min(0.2);
            last = Instant::now();
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut fl) = (std::ptr::null_mut(), 0u32, 0u32);
                cap.GetBuffer(&mut p, &mut n, &mut fl, None, None)?;
                let quiet = fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || bits != 32 || p.is_null();
                for i in 0..n as usize {
                    let v = if quiet { 0. } else { (0..ch).map(|c| (p as *const f32).add(i * ch + c).read_unaligned()).sum::<f32>() / ch as f32 };
                    if v.abs() > 1e-4 { loud = last }
                    head = put(&mut ring, v);
                }
                cap.ReleaseBuffer(n)?;
                packet = last;
            }
            // Windows sends nothing at all when nothing plays, so fill the gap with silence.
            if packet.elapsed().as_millis() > 60 { for _ in 0..((dt * rate) as usize).min(LEN) { head = put(&mut ring, 0.) } }
            let playing = loud.elapsed().as_millis() < 400;
            if playing || active() {
                let mut s = spec();
                an.step(&ring, head, dt, &mut s);
                if GEN.load(Relaxed) != g { break }
                let done = !playing && s.peaks.iter().chain(&s.bands).all(|b| *b < 0.01);
                *SPEC.lock().unwrap() = if done { SILENT } else { s };
                if ACTIVE.swap(!done, Relaxed) == done { tell(bar) }
            }
            if checked.elapsed().as_secs() >= 3 {
                checked = Instant::now();
                if default_device()?.1 != id { break }
            }
        }
        let _ = client.Stop();
        Ok(())
    }
}

struct Analyser { rate: f32, top: f32, tw: Vec<(f32, f32)>, re: Vec<f32>, im: Vec<f32> }
impl Analyser {
    fn new(rate: f32) -> Analyser {
        let tw = (0..LEN / 2).map(|i| (-std::f32::consts::TAU * i as f32 / LEN as f32).sin_cos()).map(|(s, c)| (c, s)).collect();
        Analyser { rate, top: -30., tw, re: vec![0.; LEN], im: vec![0.; LEN] }
    }
    fn step(&mut self, ring: &[f32], head: usize, dt: f32, s: &mut Spec) {
        let mut raw = [0f32; N];
        self.bands(ring, head, &mut raw);
        // Follow the loudest band slowly, so quiet and loud music both fill the display.
        let max = raw.iter().fold(-90f32, |a, b| a.max(*b));
        self.top = if max > self.top { max } else { (self.top - 3. * dt).max(-48.) };
        for i in 0..N {
            let v = ((raw[i] - self.top + 42.) / 42.).clamp(0., 1.).powf(1.35);
            let b = &mut s.bands[i];
            *b += (v - *b) * (1. - (-dt * if v > *b { 38. } else { 9. }).exp());
            s.peaks[i] = (s.peaks[i] - 0.45 * dt).max(*b).max(0.);
        }
        s.level = s.bands[..12].iter().sum::<f32>() / 12.;
        // Start the trace on a rising edge so it stands still instead of sliding.
        let at = |i: usize| ring[(head + i) % LEN];
        let z = (1..LEN - 1024).find(|i| at(*i - 1) <= 0. && at(*i) > 0.).unwrap_or(0);
        let g = 0.9 / (0..1024).map(|i| at(z + i).abs()).fold(0.04, f32::max);
        for (i, w) in s.wave.iter_mut().enumerate() { *w = at(z + i * 4) * g }
    }
    /// Level of each log-spaced band in dB, with highs lifted the way ears hear music.
    fn bands(&mut self, ring: &[f32], head: usize, out: &mut [f32; N]) {
        let bits = LEN.trailing_zeros();
        for i in 0..LEN {
            let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / LEN as f32).cos();
            let j = i.reverse_bits() >> (usize::BITS - bits);
            self.re[j] = ring[(head + i) % LEN] * w;
            self.im[j] = 0.;
        }
        let mut n = 2;
        while n <= LEN {
            for s in (0..LEN).step_by(n) {
                for k in 0..n / 2 {
                    let (c, d) = self.tw[k * LEN / n];
                    let (a, b) = (s + k, s + k + n / 2);
                    let (x, y) = (self.re[b] * c - self.im[b] * d, self.re[b] * d + self.im[b] * c);
                    self.re[b] = self.re[a] - x; self.im[b] = self.im[a] - y;
                    self.re[a] += x; self.im[a] += y;
                }
            }
            n *= 2;
        }
        let mag = |i: usize| (self.re[i].powi(2) + self.im[i].powi(2)).sqrt() * 4. / LEN as f32;
        for (i, o) in out.iter_mut().enumerate() {
            let hz = |x: f32| 40. * 400f32.powf(x / (N - 1) as f32);
            let bin = |x: f32| (hz(x) * LEN as f32 / self.rate).min(LEN as f32 / 2. - 2.);
            let (lo, hi, mid) = (bin(i as f32 - 0.5), bin(i as f32 + 0.5), bin(i as f32));
            let m = if hi - lo < 1.5 { let k = mid.floor(); mag(k as usize) * (1. - mid + k) + mag(k as usize + 1) * (mid - k) } else { (lo.round() as usize..=hi.round() as usize).map(mag).fold(0., f32::max) };
            *o = 20. * m.max(1e-6).log10() + 2.6 * (hz(i as f32) / 1000.).log2();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_tone_lights_up_its_own_band() {
        for (hz, want) in [(100f32, 9.6f32), (1000., 33.8), (8000., 55.7)] {
            let ring: Vec<f32> = (0..LEN).map(|i| (std::f32::consts::TAU * hz * i as f32 / 48000.).sin() * 0.5).collect();
            let mut out = [0f32; N];
            Analyser::new(48000.).bands(&ring, 0, &mut out);
            let best = (0..N).max_by(|a, b| out[*a].total_cmp(&out[*b])).unwrap();
            assert!((best as f32 - want).abs() < 2.5, "{hz} Hz landed in band {best}");
        }
    }
    #[test]
    fn levels_fall_to_zero_in_silence() {
        let mut s = SILENT;
        let mut a = Analyser::new(48000.);
        let tone: Vec<f32> = (0..LEN).map(|i| (i as f32 * 0.2).sin()).collect();
        for _ in 0..20 { a.step(&tone, 0, 0.016, &mut s) }
        assert!(s.bands.iter().any(|b| *b > 0.7));
        for _ in 0..200 { a.step(&vec![0.; LEN], 0, 0.016, &mut s) }
        assert!(s.peaks.iter().chain(&s.bands).all(|b| *b < 0.01));
    }
}

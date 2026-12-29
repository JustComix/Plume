//! Text fonts. The free ones are built in, so they look the same on every PC and are never installed in Windows.
//! Widgets save a font by its place in this list: only ever add to the end.
use crate::win::*;
#[cfg(test)]
use std::ptr::null_mut;
use std::ptr::null;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

macro_rules! fonts {
    ($($name:literal, $family:literal, $data:expr;)*) => {
        pub const NAMES: &[&str] = &[$($name),*];
        static FONTS: &[(&str, Option<&[u8]>)] = &[$(($family, $data)),*];
    };
}
macro_rules! file { ($p:literal) => { Some(include_bytes!(concat!("../assets/fonts/", $p))) } }

fonts! {
    // Part of Windows.
    "Segoe UI", "Segoe UI", None;
    "Light", "Segoe UI Light", None;
    "Heavy", "Segoe UI Black", None;
    "Monospace", "Consolas", None;
    "Serif", "Georgia", None;
    "Poster", "Impact", None;
    "Handwritten", "Segoe Print", None;
    "Bahnschrift", "Bahnschrift", None;
    "Calibri", "Calibri", None;
    "Candara", "Candara", None;
    "Comic Sans MS", "Comic Sans MS", None;
    "Courier New", "Courier New", None;
    "Ink Free", "Ink Free", None;
    "Segoe Script", "Segoe Script", None;
    "Tahoma", "Tahoma", None;
    "Times New Roman", "Times New Roman", None;
    "Trebuchet MS", "Trebuchet MS", None;
    "Verdana", "Verdana", None;
    // Built in. The licences are in assets/fonts.
    "Poppins", "Poppins", file!("poppins/Poppins-Regular.ttf");
    "Barlow", "Barlow", file!("barlow/Barlow-Regular.ttf");
    "Kanit", "Kanit", file!("kanit/Kanit-Regular.ttf");
    "Rajdhani", "Rajdhani Medium", file!("rajdhani/Rajdhani-Medium.ttf");
    "Fira Sans", "Fira Sans", file!("firasans/FiraSans-Regular.ttf");
    "Lato", "Lato", file!("lato/Lato-Regular.ttf");
    "Varela Round", "Varela Round", file!("varelaround/VarelaRound-Regular.ttf");
    "Poiret One", "Poiret One", file!("poiretone/PoiretOne-Regular.ttf");
    "Bebas Neue", "Bebas Neue", file!("bebasneue/BebasNeue-Regular.ttf");
    "Anton", "Anton", file!("anton/Anton-Regular.ttf");
    "Archivo Black", "Archivo Black", file!("archivoblack/ArchivoBlack-Regular.ttf");
    "Russo One", "Russo One", file!("russoone/RussoOne-Regular.ttf");
    "Black Ops One", "Black Ops One", file!("blackopsone/BlackOpsOne-Regular.ttf");
    "Righteous", "Righteous", file!("righteous/Righteous-Regular.ttf");
    "Titan One", "Titan One", file!("titanone/TitanOne-Regular.ttf");
    "Bungee", "Bungee", file!("bungee/Bungee-Regular.ttf");
    "Bangers", "Bangers", file!("bangers/Bangers-Regular.ttf");
    "Audiowide", "Audiowide", file!("audiowide/Audiowide-Regular.ttf");
    "Michroma", "Michroma", file!("michroma/Michroma-Regular.ttf");
    "Syncopate", "Syncopate", file!("syncopate/Syncopate-Regular.ttf");
    "Zen Dots", "Zen Dots", file!("zendots/ZenDots-Regular.ttf");
    "Chakra Petch", "Chakra Petch", file!("chakrapetch/ChakraPetch-Regular.ttf");
    "Quantico", "Quantico", file!("quantico/Quantico-Regular.ttf");
    "IBM Plex Mono", "IBM Plex Mono", file!("ibmplexmono/IBMPlexMono-Regular.ttf");
    "Space Mono", "Space Mono", file!("spacemono/SpaceMono-Regular.ttf");
    "Share Tech Mono", "Share Tech Mono", file!("sharetechmono/ShareTechMono-Regular.ttf");
    "Courier Prime", "Courier Prime", file!("courierprime/CourierPrime-Regular.ttf");
    "Special Elite", "Special Elite", file!("specialelite/SpecialElite-Regular.ttf");
    "Major Mono Display", "Major Mono Display", file!("majormonodisplay/MajorMonoDisplay-Regular.ttf");
    "VT323", "VT323", file!("vt323/VT323-Regular.ttf");
    "Silkscreen", "Silkscreen", file!("silkscreen/Silkscreen-Regular.ttf");
    "Press Start 2P", "Press Start 2P", file!("pressstart2p/PressStart2P-Regular.ttf");
    "Monoton", "Monoton", file!("monoton/Monoton-Regular.ttf");
    "Limelight", "Limelight", file!("limelight/Limelight-Regular.ttf");
    "Abril Fatface", "Abril Fatface", file!("abrilfatface/AbrilFatface-Regular.ttf");
    "DM Serif Display", "DM Serif Display", file!("dmserifdisplay/DMSerifDisplay-Regular.ttf");
    "Old Standard", "Old Standard TT", file!("oldstandardtt/OldStandard-Regular.ttf");
    "UnifrakturCook", "UnifrakturCook", file!("unifrakturcook/UnifrakturCook-Bold.ttf");
    "MedievalSharp", "MedievalSharp", file!("medievalsharp/MedievalSharp.ttf");
    "Creepster", "Creepster", file!("creepster/Creepster-Regular.ttf");
    "Lobster", "Lobster", file!("lobster/Lobster-Regular.ttf");
    "Pacifico", "Pacifico", file!("pacifico/Pacifico-Regular.ttf");
    "Great Vibes", "Great Vibes", file!("greatvibes/GreatVibes-Regular.ttf");
    "Satisfy", "Satisfy", file!("satisfy/Satisfy-Regular.ttf");
    "Kalam", "Kalam", file!("kalam/Kalam-Regular.ttf");
    "Patrick Hand", "Patrick Hand", file!("patrickhand/PatrickHand-Regular.ttf");
    "Indie Flower", "Indie Flower", file!("indieflower/IndieFlower-Regular.ttf");
    "Shadows Into Light", "Shadows Into Light", file!("shadowsintolight/ShadowsIntoLight.ttf");
    "Gloria Hallelujah", "Gloria Hallelujah", file!("gloriahallelujah/GloriaHallelujah.ttf");
    "Comic Neue", "Comic Neue", file!("comicneue/ComicNeue-Regular.ttf");
    "Permanent Marker", "Permanent Marker", file!("permanentmarker/PermanentMarker-Regular.ttf");
}
pub const LICENSES: &str = include_str!("../assets/fonts/LICENSES.txt");

/// The fonts of the bar and of the menus. The settings window keeps the standard font.
static BAR: AtomicU8 = AtomicU8::new(0);
static MENU: AtomicU8 = AtomicU8::new(0);
pub fn choose(bar: i32, menu: i32) { BAR.store(bar as u8, Relaxed); MENU.store(menu as u8, Relaxed) }
pub fn bar() -> u8 { BAR.load(Relaxed) }
pub fn menu() -> u8 { MENU.load(Relaxed) }

/// Name of a font for Windows. A built-in one is loaded the first time it is used, for this process only.
pub fn family(face: u8) -> &'static str {
    static READY: [AtomicU8; 256] = [const { AtomicU8::new(0) }; 256];
    let Some((name, data)) = FONTS.get(face as usize) else { return "Segoe UI" };
    if let Some(d) = data {
        if READY[face as usize].swap(1, Relaxed) == 0 {
            let mut n = 0u32;
            unsafe { AddFontMemResourceEx(d.as_ptr() as _, d.len() as u32, null(), &mut n) };
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Windows quietly uses another font when a name is wrong, so ask which one it really took.
    #[test]
    fn every_built_in_font_is_really_used() {
        assert!(NAMES.len() < 256);
        for (i, name) in NAMES.iter().enumerate() {
            assert!(!NAMES[..i].contains(name), "{name} is in the list twice");
            if FONTS[i].1.is_none() { continue }
            unsafe {
                let f = CreateFontW(-20, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, ANTIALIASED_QUALITY as u32, 0, wide(family(i as u8)).as_ptr());
                let dc = CreateCompatibleDC(null_mut());
                let old = SelectObject(dc, f as _);
                let mut b = [0u16; 64];
                let n = GetTextFaceW(dc, 64, b.as_mut_ptr()).max(1) as usize;
                SelectObject(dc, old); DeleteDC(dc); DeleteObject(f as _);
                assert_eq!(String::from_utf16_lossy(&b[..n - 1]), FONTS[i].0);
            }
        }
    }
}

//! What the bar and widget cards are made of: colors plus a drawn material.
use crate::canvas::*;
use crate::settings::{Cfg, K};


pub const FINISHES: &[&str] = &["Plain", "Frosted glass", "Liquid glass", "Aero glass", "Glossy plastic", "Brushed metal", "Carbon fiber", "Paper", "Scanlines"];

#[derive(Clone, Copy)]
pub struct Skin { pub c1: u32, c2: u32, dir: i32, finish: i32, border: u32, bw: f32, gloss: bool, pub blur: bool, side: bool, s: f32 }
impl Skin {
    pub fn of(c: &Cfg, s: f32) -> Skin {
        let g = c.get(K::Gradient);
        Skin { c1: c.color(K::Bg), c2: if g == 0 { c.color(K::Bg) } else { c.color(K::Bg2) }, dir: g, finish: c.get(K::Finish), border: c.color(K::Border), bw: c.f(K::BorderW) * s, gloss: c.on(K::Gloss), blur: c.get(K::Blur) != 0, side: false, s }
    }
    /// For a bar on the left or right edge, where the light falls across instead of down.
    pub fn sideways(self, side: bool) -> Skin { Skin { side, ..self } }
    pub fn paint(&self, cv: &mut Canvas, r: R, rad: f32) {
        cv.grad(r, rad, self.c1, self.c2, self.dir == 2);
        if self.finish > 0 { finish(cv, r, rad, self.finish, self.side, self.s) }
        if self.gloss { cv.grad(R::new(r.x + 1., r.y + 1., r.w - 2., r.h * 0.48), rad, 0x38ffffff, 0x08ffffff, false) }
        cv.stroke(r, rad, self.bw, self.border);
    }
}

/// Repeatable noise from -1 to 1.
fn noise(x: i32, y: i32) -> f32 {
    let mut n = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
    ((n ^ (n >> 13)) & 0xffff) as f32 / 32768. - 1.
}
fn bump(x: f32, mid: f32, w: f32) -> f32 { let k = ((x - mid) / w).abs(); if k >= 1. { 0. } else { let q = 1. - k * k; q * q } }

fn finish(cv: &mut Canvas, r: R, rad: f32, kind: i32, side: bool, s: f32) {
    let rad = rad.min(r.w / 2.).min(r.h / 2.).max(0.);
    let (cx, cy) = (r.x + r.w / 2., r.y + r.h / 2.);
    // Light above zero is white, below zero is black.
    cv.light(r, rad, |x, y, d| {
        let (lx, ly) = (x - r.x, y - r.y);
        let v = if side { lx / r.w } else { ly / r.h };
        let (ix, iy) = (lx as i32, ly as i32);
        // One bright line just inside the edge.
        let rim = |at: f32, w: f32| (1. - ((d + at * s).abs() / (w * s))).max(0.);
        match kind {
            1 => 0.13 * (1. - v) * (1. - v) + rim(1.2, 1.2) * (0.42 * (1. - v) + 0.1) + 0.014 * noise(ix, iy),
            2 => {
                let depth = (11. * s).min(r.w.min(r.h) * 0.32);
                let t = (1. + d / depth).clamp(0., 1.);
                let mut l = 0.05 + 0.07 * bump(v, 0., 0.5);
                if t > 0. {
                    // Direction of the nearest edge decides how much light it catches.
                    let (qx, qy) = ((x - cx).abs() - (r.w / 2. - rad), (y - cy).abs() - (r.h / 2. - rad));
                    let (mut nx, mut ny) = if qx > 0. && qy > 0. { let n = qx.hypot(qy).max(0.001); (qx / n, qy / n) } else if qx > qy { (1., 0.) } else { (0., 1.) };
                    if x < cx { nx = -nx }
                    if y < cy { ny = -ny }
                    let lit = (nx * -0.42 + ny * -0.91).powi(2);
                    l += t * t * t * (0.1 + 0.34 * lit) + rim(1.1, 1.3) * (0.12 + 0.5 * lit) - 0.1 * bump(t, 0.42, 0.4);
                }
                l
            }
            3 => {
                let top = if v < 0.48 { 0.36 - 0.36 * v } else { 0.02 + 0.2 * (v - 0.48) };
                let k = ((lx + ly * 0.7) / (120. * s)).rem_euclid(2.6);
                top + 0.08 * bump(k, 0.5, 0.45) + 0.05 * bump(k, 1.25, 0.2) + rim(1.8, 1.) * 0.35
            }
            4 => 0.55 * bump(v, 0.05, 0.09) + 0.24 * bump(v, 0.2, 0.34) + 0.1 * bump(v, 0.7, 0.25) - 0.3 * bump(v, 1., 0.22),
            5 => {
                let (a, b) = if side { (ly, ix) } else { (lx, iy) };
                let p = a / (46. * s) + noise(b, 7) * 9.;
                let (i, f) = (p.floor(), p.fract().abs());
                let n = noise(i as i32, b) * (1. - f) + noise(i as i32 + 1, b) * f;
                0.07 * n + 0.14 * bump((a / (520. * s)).rem_euclid(1.), 0.4, 0.4) + 0.12 * (0.5 - v) + rim(1.2, 1.) * 0.2
            }
            6 => {
                let c = (4. * s).max(3.);
                let (gx, gy) = ((lx / c).floor() as i32, (ly / c).floor() as i32);
                let over = (gx + gy).rem_euclid(4) < 2;
                let f = if over { (ly / c).fract() } else { (lx / c).fract() };
                (if over { 0.1 } else { -0.12 }) + 0.07 * (f - 0.5) + 0.12 * bump(v, 0.1, 0.4)
            }
            7 => 0.03 * noise(ix, iy) + 0.028 * noise(ix / 3, iy / 2) + 0.02 * noise(ix / 9, iy),
            _ => (if (iy as f32 / s.max(1.)) as i32 % 3 == 2 { -0.3 } else { 0. }) + 0.05 * bump(v, 0.5, 0.6),
        }
    });
}

/// A look changes only colors and materials, never size, shape or layout.
/// Name, family, then: finish, blur, background, gradient color, border, text, accent, second accent, indicator style and color, menu background.
type Row = (&'static str, usize, i32, bool, u32, u32, u32, u32, u32, u32, i32, u32, u32);
pub const FAMILIES: &[&str] = &["Glass", "macOS", "Linux", "Windows", "Materials", "Colors"];
pub const LOOKS: &[Row] = &[
    ("Clear glass", 0, 1, true, 0x30FFFFFF, 0x18FFFFFF, 0x50FFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFBFD8FF, 1, 0xFFFFFFFF, 0xF0262A33),
    ("Smoked glass", 0, 1, true, 0x90101218, 0xA0080A0E, 0x38FFFFFF, 0xFFF1F2F6, 0xFF9CC4FF, 0xFFC7B0FF, 3, 0xFF9CC4FF, 0xF4141720),
    ("Liquid glass", 0, 2, true, 0x28FFFFFF, 0x1CFFFFFF, 0x30FFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, 0xFF9FD0FF, 1, 0xFFFFFFFF, 0xF0282C36),
    ("Liquid glass dark", 0, 2, true, 0x70101116, 0x80101116, 0x24FFFFFF, 0xFFF4F5F8, 0xFF7FB6FF, 0xFFB79CFF, 1, 0xFFF4F5F8, 0xF4181A20),
    ("Rose glass", 0, 2, true, 0x60FF8FB8, 0x50B06CFF, 0x50FFFFFF, 0xFFFFFFFF, 0xFFFFC2DA, 0xFFD9B8FF, 3, 0xFFFFFFFF, 0xF43A2038),
    ("Ocean glass", 0, 1, true, 0x700B5A86, 0x70063A5E, 0x507FD6FF, 0xFFF0FAFF, 0xFF6FE0FF, 0xFF7CF2C8, 3, 0xFF6FE0FF, 0xF40A2E48),
    ("macOS light", 1, 1, true, 0x9CF4F6FA, 0x8CE4E8F0, 0x70FFFFFF, 0xFF1A1B20, 0xFF0A6CFF, 0xFF9A4DFF, 1, 0xE0303238, 0xF8F2F3F7),
    ("macOS dark", 1, 1, true, 0x9C26272C, 0x9C1C1D21, 0x34FFFFFF, 0xFFF5F5F7, 0xFF3D8BFF, 0xFFBF5AF2, 1, 0xFFD8D8DC, 0xF827282D),
    ("macOS Tahoe", 1, 2, true, 0x48F2F6FF, 0x30DCE6FF, 0x48FFFFFF, 0xFF16181E, 0xFF0A6CFF, 0xFF00A7B5, 1, 0xE01A1C22, 0xF6EEF2FA),
    ("Mac OS X Aqua", 1, 4, false, 0xFFDDE3EC, 0xFFB4C0D2, 0xFF7D8BA1, 0xFF16202E, 0xFF1B6FE0, 0xFF49A6FF, 4, 0xFF1B6FE0, 0xFFEDF1F6),
    ("Ubuntu", 2, 0, false, 0xF02C001E, 0xF01D0014, 0x30FFFFFF, 0xFFFFFFFF, 0xFFE95420, 0xFFF7A07C, 1, 0xFFE95420, 0xFF35122A),
    ("GNOME", 2, 0, false, 0xFF000000, 0xFF000000, 0x00000000, 0xFFFFFFFF, 0xFF3584E4, 0xFF99C1F1, 1, 0xFFFFFFFF, 0xFF303030),
    ("KDE Breeze", 2, 0, true, 0xD8EFF0F1, 0xD8E3E5E7, 0x40000000, 0xFF232629, 0xFF3DAEE9, 0xFF1D99F3, 2, 0xFF3DAEE9, 0xFFEFF0F1),
    ("KDE Breeze Dark", 2, 0, true, 0xD82A2E32, 0xD8212529, 0x50757B80, 0xFFFCFCFC, 0xFF3DAEE9, 0xFF93CEE9, 2, 0xFF3DAEE9, 0xFF2A2E32),
    ("Linux Mint", 2, 0, false, 0xF82F2F2F, 0xF8252525, 0x308FBF5F, 0xFFF0F0F0, 0xFF8BC34A, 0xFFB8DE8A, 2, 0xFF8BC34A, 0xFF2F2F2F),
    ("elementary", 2, 1, false, 0xFFF7F7F8, 0xFFE4E4E7, 0x38000000, 0xFF333338, 0xFF3689E6, 0xFFA56DE2, 1, 0xFF4D4D55, 0xFFFAFAFA),
    ("Arch terminal", 2, 8, false, 0xF4090D10, 0xF4060A0C, 0xFF1793D1, 0xFF9FE3FF, 0xFF1793D1, 0xFF5CE0C0, 2, 0xFF1793D1, 0xFF0A1014),
    ("Windows 11 light", 3, 0, true, 0xD0F0F3F8, 0xD0E9EDF4, 0x28000000, 0xFF1B1B1F, 0xFF005FB8, 0xFF0099BC, 3, 0xFF005FB8, 0xFFF6F7FA),
    ("Windows 11 dark", 3, 0, true, 0xD0202124, 0xD01C1D20, 0x28FFFFFF, 0xFFFFFFFF, 0xFF60CDFF, 0xFF98A9FF, 3, 0xFF60CDFF, 0xFF2B2C2F),
    ("Windows 7 Aero", 3, 3, true, 0x705A8FC4, 0x80285078, 0x90142A40, 0xFFFFFFFF, 0xFF9FDCFF, 0xFFCBF0FF, 5, 0xB0E8F6FF, 0xF6EAF2FB),
    ("Windows XP", 3, 4, false, 0xFF2C6BE8, 0xFF1C48B8, 0xFF0F2F86, 0xFFFFFFFF, 0xFF4FC13C, 0xFFFFC83D, 2, 0xFFFFC83D, 0xFF2456C4),
    ("Windows 98", 3, 0, false, 0xFFC0C0C0, 0xFFC0C0C0, 0xFFF4F4F4, 0xFF000000, 0xFF000080, 0xFF008080, 5, 0xFF000080, 0xFFC0C0C0),
    ("Brushed steel", 4, 5, false, 0xFFB9BEC6, 0xFF8D939D, 0xFFE4E7EC, 0xFF17191E, 0xFF1F5FA8, 0xFF4B5563, 3, 0xFF1F5FA8, 0xFFD5D8DD),
    ("Gunmetal", 4, 5, false, 0xFF454A53, 0xFF2B2F36, 0xFF6B727E, 0xFFF0F2F5, 0xFFFFB454, 0xFFE0E4EA, 3, 0xFFFFB454, 0xFF2E3239),
    ("Gold", 4, 5, false, 0xFFD9B461, 0xFFA67C2E, 0xFFF6E3AE, 0xFF2A1D05, 0xFF6B3E00, 0xFF8C1C13, 3, 0xFF4A2C00, 0xFFF1DFB2),
    ("Carbon fiber", 4, 6, false, 0xFF1D1F23, 0xFF141518, 0xFF3A3D44, 0xFFEDEEF1, 0xFFFF4545, 0xFFFF9A3D, 2, 0xFFFF4545, 0xFF191B1F),
    ("Parchment", 4, 7, false, 0xFFEFE3C8, 0xFFE0CFA8, 0x60826434, 0xFF3B2A14, 0xFFA3402A, 0xFF4F6F52, 2, 0xFFA3402A, 0xFFF4EAD4),
    ("Black piano", 4, 4, false, 0xFF101114, 0xFF050506, 0xFF33363D, 0xFFF5F6F8, 0xFFDFE4EE, 0xFF8FA3C8, 3, 0xFFFFFFFF, 0xFF101114),
    ("Nord", 5, 0, false, 0xF22E3440, 0xF22A2F3A, 0x404C566A, 0xFFECEFF4, 0xFF88C0D0, 0xFFB48EAD, 3, 0xFF88C0D0, 0xFF3B4252),
    ("Dracula", 5, 0, false, 0xF2282A36, 0xF221222C, 0x50BD93F9, 0xFFF8F8F2, 0xFFBD93F9, 0xFFFF79C6, 3, 0xFFFF79C6, 0xFF282A36),
    ("Catppuccin", 5, 0, false, 0xF21E1E2E, 0xF2181825, 0x50CBA6F7, 0xFFCDD6F4, 0xFFCBA6F7, 0xFFF5C2E7, 3, 0xFFCBA6F7, 0xFF1E1E2E),
    ("Gruvbox", 5, 0, false, 0xF2282828, 0xF21D2021, 0x50D79921, 0xFFEBDBB2, 0xFFFABD2F, 0xFFFE8019, 3, 0xFFFABD2F, 0xFF282828),
    ("Tokyo Night", 5, 0, false, 0xF21A1B26, 0xF216161E, 0x507AA2F7, 0xFFC0CAF5, 0xFF7AA2F7, 0xFFBB9AF7, 3, 0xFF7AA2F7, 0xFF1A1B26),
    ("Rose Pine", 5, 0, false, 0xF2191724, 0xF21F1D2E, 0x50EBBCBA, 0xFFE0DEF4, 0xFFEBBCBA, 0xFFC4A7E7, 3, 0xFFEB6F92, 0xFF1F1D2E),
    ("Synthwave", 5, 8, false, 0xF22B1055, 0xF2150734, 0xFFFF2E97, 0xFFFFE6FA, 0xFFFF2E97, 0xFF2DE2E6, 4, 0xFF2DE2E6, 0xFF210B42),
];

fn luma(c: u32) -> u32 { (((c >> 16) & 255) * 3 + ((c >> 8) & 255) * 6 + (c & 255)) / 10 }

/// Recolors the bar, menus and widgets.
pub fn apply_look(c: &mut Cfg, i: usize) {
    let l = &LOOKS[i];
    let dark_text = luma(l.7) < 110;
    let tint = if dark_text { 0x00000000 } else { 0x00FFFFFF };
    // A dark bar can have light menus, as in Windows 7.
    let menu_text = if luma(l.12) > 140 { 0xFF16181E } else { 0xFFF3F4F8 };
    let menu_accent = if (luma(l.8) as i32 - luma(l.12) as i32).abs() > 60 { l.8 } else if luma(l.12) > 140 { 0xFF0A5CC8 } else { 0xFF9CC4FF };
    let col = |v: u32| v as i32;
    for (k, v) in [
        (K::Finish, l.2), (K::Blur, l.3 as i32), (K::Bg, col(l.4)), (K::Bg2, col(l.5)), (K::Gradient, (l.4 != l.5) as i32),
        (K::Border, col(l.6)), (K::BorderW, (l.6 >> 24 != 0) as i32), (K::Gloss, 0), (K::Text, col(l.7)),
        (K::HoverTile, col(tint | 0x1C000000)), (K::ActiveTile, col(tint | 0x28000000)), (K::Indicator, l.10), (K::IndColor, col(l.11)), (K::IndAuto, 0),
        (K::BarViz1, col(l.8)), (K::BarViz2, col(l.9)),
        (K::MenuBg, col(l.12)), (K::MenuText, col(menu_text)), (K::MenuAccent, col(menu_accent)), (K::MenuBorder, col((menu_text & 0xFFFFFF) | 0x30000000)),
    ] { c.set(k, v) }
    c.dress(l.8, l.9, l.7);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::*;
    #[test]
    fn looks_leave_size_shape_and_layout_alone() {
        let may = ["finish", "blur", "bg", "bg2", "gradient", "border", "border_width", "gloss", "text", "hover_tile", "active_tile", "indicator", "indicator_color", "indicator_auto", "bar_visualizer_color", "bar_visualizer_color2", "menu_bg", "menu_text", "menu_accent", "menu_border"];
        for i in 0..LOOKS.len() {
            let mut a = Cfg::default();
            a.set(K::IconSize, 61); a.set(K::Radius, 3); a.set(K::Style, 2);
            for (n, kind) in [VISUAL, CLOCK].into_iter().enumerate() { a.widgets.push(Widget::new(n as u32 + 1, kind, 5, 6)) }
            let mut b = a.clone();
            apply_look(&mut b, i);
            for (n, m) in META.iter().enumerate() { assert!(a.at(n) == b.at(n) || may.contains(&m.key), "{}: {}", LOOKS[i].0, m.key) }
            assert_eq!(a.zones, b.zones);
            // A widget without a card stays without one.
            assert_eq!((b.widgets[0].v[wf::SKIN], b.widgets[1].v[wf::SKIN]), (0, 1));
            assert_eq!((b.widgets[1].x, b.widgets[1].y, b.widgets[1].v[wf::SIZE]), (5, 6, 100));
            // Everything survives being written to the settings file.
            let mut d = Cfg::default();
            d.apply(&b.to_ini());
            assert_eq!((d.values(), &d.widgets), (b.values(), &b.widgets), "{}", LOOKS[i].0);
        }
    }
    #[test]
    fn text_is_readable_on_every_look() {
        for l in LOOKS {
            // Judge opaque looks only: glass depends on the wallpaper.
            if l.4 >> 24 > 0xC0 { assert!((luma(l.7) as i32 - luma(l.4) as i32).abs() > 95, "{}", l.0) }
        }
    }
    #[test]
    fn every_finish_stays_inside_its_shape() {
        let mut c = Cfg::default();
        c.set(K::BorderW, 0);
        for f in 0..FINISHES.len() as i32 {
            c.set(K::Finish, f);
            for side in [false, true] {
                let mut cv = Canvas::new(90, 50);
                cv.clear(0);
                Skin::of(&c, 1.).sideways(side).paint(&mut cv, R::new(5., 5., 80., 40.), 20.);
                let b = cv.buf();
                assert_eq!((b[0], b[5 * 90 + 5], b[49 * 90 + 89]), (0, 0, 0), "{}", FINISHES[f as usize]);
                for p in b.iter() { let a = p >> 24; assert!((p >> 16) & 255 <= a && (p >> 8) & 255 <= a && p & 255 <= a, "{} is brighter than its alpha", FINISHES[f as usize]) }
                assert!(b[25 * 90 + 45] >> 24 > 150);
            }
        }
    }
}

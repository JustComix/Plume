//! Icon motion. Every effect is a pure function from progress to a transform, so they are cheap and testable.
use std::f32::consts::PI;

/// `up` points away from the screen edge, in icon sizes. `shatter` and `burn` run 0..1.
#[derive(Clone, Copy, Debug)]
pub struct Xf { pub side: f32, pub up: f32, pub sx: f32, pub sy: f32, pub rot: f32, pub alpha: f32, pub burn: f32, pub shatter: f32, pub glow: f32 }
pub const ID: Xf = Xf { side: 0., up: 0., sx: 1., sy: 1., rot: 0., alpha: 1., burn: 0., shatter: 0., glow: 0. };
impl Xf {
    pub fn then(self, o: Xf) -> Xf {
        Xf { side: self.side + o.side, up: self.up + o.up, sx: self.sx * o.sx, sy: self.sy * o.sy, rot: self.rot + o.rot, alpha: self.alpha * o.alpha, burn: self.burn.max(o.burn), shatter: self.shatter.max(o.shatter), glow: self.glow.max(o.glow) }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fx { Click(i32), Launch(i32), Open(i32), Close(i32) }

pub fn out_cubic(t: f32) -> f32 { 1. - (1. - t).powi(3) }
pub fn in_out(t: f32) -> f32 { if t < 0.5 { 4. * t * t * t } else { 1. - (-2. * t + 2.).powi(3) / 2. } }
pub fn out_back(t: f32) -> f32 { let c = 1.9; 1. + (c + 1.) * (t - 1.).powi(3) + c * (t - 1.).powi(2) }
fn elastic(t: f32) -> f32 { if t <= 0. { 0. } else if t >= 1. { 1. } else { 2f32.powf(-9. * t) * ((t * 9. - 0.75) * 2. * PI / 3.).sin() + 1. } }

/// Seconds at 100% speed.
pub fn duration(f: Fx) -> f32 {
    match f {
        Fx::Click(1) => 0.55, Fx::Click(2) => 0.6, Fx::Click(3) => 0.2, Fx::Click(_) => 0.45,
        Fx::Launch(1) => 0.62, Fx::Launch(2) => 0.8, Fx::Launch(3) => 0.9, Fx::Launch(_) => 0.8,
        Fx::Open(4) => 0.3, Fx::Open(_) => 0.5,
        Fx::Close(1 | 2) => 0.25, Fx::Close(4) => 0.4, Fx::Close(6) => 0.7, Fx::Close(_) => 0.5,
    }
}

/// `t` is 0..1. `h` is the user's bounce height in icon sizes.
pub fn eval(f: Fx, t: f32, h: f32) -> Xf {
    let t = t.clamp(0., 1.);
    let hop = |t: f32, h: f32| {
        // Parabolic arc with a squash where it touches down.
        let g = (1. - (t * (1. - t) * 4.) * 3.).max(0.);
        Xf { up: 4. * t * (1. - t) * h, sx: 1. + 0.14 * g, sy: 1. - 0.14 * g, ..ID }
    };
    match f {
        Fx::Click(1) => {
            // The squash fades out over the hop so the icon does not snap back at the end.
            let mut x = if t < 0.62 { hop(t / 0.62, h) } else { hop((t - 0.62) / 0.38, h * 0.3) };
            let k = (t * 8.).min(1.) * (1. - t);
            x.sx = 1. + (x.sx - 1.) * k;
            x.sy = 1. + (x.sy - 1.) * k;
            x
        }
        Fx::Click(2) => { let d = (1. - t).powi(2) * (t * 5. * PI).sin() * 0.28; Xf { sx: 1. + d, sy: 1. - d, ..ID } }
        Fx::Click(3) => { let d = 1. - 0.18 * (t * PI).sin(); Xf { sx: d, sy: d, ..ID } }
        Fx::Click(4) => Xf { rot: out_cubic(t) * 2. * PI, ..ID },
        Fx::Click(5) => Xf { sx: (in_out(t) * 2. * PI).cos(), ..ID },
        Fx::Click(6) => Xf { side: (t * 6. * PI).sin() * 0.12 * (1. - t), ..ID },
        Fx::Click(7) => { let d = 1. + 0.25 * (t * PI).sin(); Xf { sx: d, sy: d, glow: (t * PI).sin(), ..ID } }

        Fx::Launch(1) => hop(t, h),
        Fx::Launch(2) => { let k = (t * PI).sin(); Xf { sx: 1. + 0.14 * k, sy: 1. + 0.14 * k, glow: k, ..ID } }
        Fx::Launch(3) => Xf { rot: in_out(t) * 2. * PI, ..ID },
        Fx::Launch(4) => Xf { rot: (t * 2. * PI).sin() * 0.3, up: 0.06 * (t * PI).sin(), ..ID },
        Fx::Launch(5) => hop(t, h * 0.8).then(Xf { rot: (t * 2. * PI).sin() * 0.22, ..ID }),

        Fx::Open(1) => { let k = out_back(t).max(0.); Xf { sx: k, sy: k, alpha: (t * 3.).min(1.), ..ID } }
        Fx::Open(2) => Xf { up: (out_cubic(t) - 1.) * 0.9, alpha: t, ..ID },
        Fx::Open(3) => {
            // Falls from above and settles with two shrinking bounces.
            let u = if t < 0.4 { 1. - (t / 0.4).powi(2) } else if t < 0.75 { let k = (t - 0.4) / 0.35; k * (1. - k) } else { let k = (t - 0.75) / 0.25; k * (1. - k) * 0.35 };
            Xf { up: u * h.max(0.4) * 1.3, alpha: (t * 5.).min(1.), ..ID }
        }
        Fx::Open(4) => Xf { alpha: t, ..ID },
        Fx::Open(5) => { let k = out_cubic(t); Xf { rot: (k - 1.) * 2. * PI, sx: k, sy: k, alpha: k, ..ID } }
        Fx::Open(6) => { let k = elastic(t); Xf { sx: 2. - k.min(1.8), sy: k.max(0.02), ..ID } }

        Fx::Close(1) => { let k = 1. - t * t; Xf { sx: k, sy: k, alpha: k, ..ID } }
        Fx::Close(2) => Xf { alpha: 1. - t, ..ID },
        Fx::Close(3) => Xf { up: 0.5 * t - 2.6 * t * t, rot: t * 1.4, alpha: 1. - t * t, ..ID },
        Fx::Close(4) => { let k = 1. + t * 0.35; Xf { sx: k, sy: k, alpha: (1. - t * 2.2).max(0.), ..ID } }
        Fx::Close(5) => Xf { shatter: t.max(0.001), alpha: 1. - t * t, ..ID },
        Fx::Close(6) => Xf { burn: t.max(0.001), ..ID },
        Fx::Close(7) => { let k = t * t; Xf { up: -0.08 * (t * PI * 2.).sin().max(0.) + k * 2.6, sy: 1. + k * 0.35, sx: 1. - k * 0.25, alpha: 1. - k * k, ..ID } }
        Fx::Close(8) => { let k = 1. - t; Xf { rot: t * t * 3. * PI, sx: k, sy: k, alpha: k, ..ID } }
        _ => ID,
    }
}

/// Hover is a blend `k` rather than a timeline. `time` drives the looping ones.
pub fn hover(which: i32, k: f32, time: f32) -> Xf {
    match which {
        1 => Xf { up: 0.13 * k, ..ID },
        2 => Xf { sx: 1. + 0.16 * k, sy: 1. + 0.16 * k, ..ID },
        3 => Xf { rot: -0.16 * k, up: 0.05 * k, ..ID },
        4 => Xf { rot: (time * 9.).sin() * 0.13 * k, ..ID },
        5 => Xf { glow: k, ..ID },
        _ => ID,
    }
}

/// Frame-rate independent easing toward a target.
pub fn approach(v: &mut f32, target: f32, rate: f32, dt: f32) -> bool {
    if (*v - target).abs() < 0.002 { let moved = *v != target; *v = target; return moved }
    *v += (target - *v) * (1. - (-rate * dt).exp());
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn effects_end_where_they_should() {
        let near = |x: Xf, n: &str| assert!(x.up.abs() < 0.02 && (x.sx - 1.).abs() < 0.15 && (x.sy - 1.).abs() < 0.15 && x.rot.sin().abs() < 0.02 && x.alpha > 0.98, "{n} {x:?}");
        for i in 0..8 { near(eval(Fx::Click(i), 1., 0.6), "click") }
        for i in 0..6 { near(eval(Fx::Launch(i), 1., 0.6), "launch") }
        for i in 0..7 { near(eval(Fx::Open(i), 1., 0.6), "open") }
        for i in 1..9 {
            let x = eval(Fx::Close(i), 1., 0.6);
            assert!(x.alpha < 0.02 || x.burn >= 1. || x.sx < 0.02, "close {i} {x:?}");
        }
    }
    #[test]
    fn approach_is_frame_rate_independent() {
        let (mut a, mut b) = (0., 0.);
        for _ in 0..60 { approach(&mut a, 1., 5., 1. / 60.); }
        for _ in 0..240 { approach(&mut b, 1., 5., 1. / 240.); }
        assert!((a - b as f32).abs() < 0.01);
    }
}

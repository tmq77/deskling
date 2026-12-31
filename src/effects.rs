//! Short-lived, click-through decoration. The trail is a history of real
//! desktop positions, independent of the character mesh and saved anchor.
use crate::{portrait::Character, state::Settings};
use std::{collections::VecDeque, f32::consts::TAU};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform};

type Pos = (f32, f32);
const LIFE: f32 = 0.42;

#[derive(Default, PartialEq)]
enum Mode {
    #[default]
    Off,
    Press((i32, i32)),
    Drag,
    Land,
    Welcome,
}

struct Mark {
    at: f32,
    point: Pos,
    power: f32,
    distance: f32,
    spark: bool,
}

#[derive(Default)]
pub struct Effects {
    mode: Mode,
    since: f32,
    trail: VecDeque<Mark>,
    layer: Option<Pixmap>,
}

impl Effects {
    pub fn clear(&mut self) {
        self.mode = Mode::Off;
        self.trail.clear();
        self.layer = None;
    }

    pub fn press(&mut self, t: f32, point: (i32, i32)) {
        self.trail.clear();
        self.since = t;
        self.mode = Mode::Press(point);
    }

    pub fn drag(&mut self) {
        self.mode = Mode::Drag;
    }

    pub fn land(&mut self, t: f32) {
        self.since = t;
        self.mode = Mode::Land;
    }

    pub fn welcome(&mut self, t: f32) {
        self.trail.clear();
        self.since = t;
        self.mode = Mode::Welcome;
    }

    fn sample(&mut self, t: f32, point: Pos, scale: f32, power: f32) {
        let mut distance = 0.;
        let mut spark = false;
        if let Some(last) = self.trail.back() {
            let step = (point.0 - last.point.0).hypot(point.1 - last.point.1) / scale;
            if step < 2. || t - last.at < 0.009 {
                return;
            }
            if step < 320. {
                distance = last.distance + step;
                spark = (distance / 42.).floor() != (last.distance / 42.).floor();
            } else {
                // Do not draw across a monitor gap or a teleported window.
                self.trail.clear();
            }
        }
        self.trail.push_back(Mark {
            at: t,
            point,
            power,
            distance,
            spark,
        });
        while self.trail.len() > 28
            || self
                .trail
                .front()
                .is_some_and(|m| distance - m.distance > 320.)
        {
            self.trail.pop_front();
        }
    }

    pub fn frame(
        &mut self,
        t: f32,
        foot: (i32, i32),
        side: i32,
        scale: f32,
        settings: &Settings,
        force: f32,
    ) -> Option<(i32, i32, &Pixmap)> {
        if settings.quiet {
            self.clear();
        }
        let age = t - self.since;
        let duration = match self.mode {
            Mode::Off => return None,
            Mode::Drag => f32::INFINITY,
            Mode::Press(_) => 0.48,
            Mode::Land => 0.56,
            Mode::Welcome => 0.78,
        };
        if age >= duration {
            self.clear();
            return None;
        }
        let scale = scale.clamp(0.5, 3.);
        let size = side as f32 / scale;
        let (x, y) = (foot.0 as f32, foot.1 as f32);
        let center = match self.mode {
            Mode::Press((a, b)) => (a as f32, b as f32),
            Mode::Welcome => (x, y - side as f32 * 0.51),
            _ => (x, y - side as f32 * 0.14),
        };
        while self.trail.front().is_some_and(|m| t - m.at >= LIFE) {
            self.trail.pop_front();
        }
        if self.mode == Mode::Drag {
            self.sample(t, center, scale, force);
            if self.trail.len() < 2 {
                return None;
            }
        }
        let (rx, ry) = match self.mode {
            Mode::Welcome => (size * 0.5 + 16., size * 0.48 + 16.),
            Mode::Press(_) => (72., 72.),
            Mode::Land => (size * 0.48 + 20., size * 0.16 + 44.),
            _ => (15., 15.),
        };
        let mut lo = (center.0 - rx * scale, center.1 - ry * scale);
        let mut hi = (center.0 + rx * scale, center.1 + ry * scale);
        for m in &self.trail {
            lo.0 = lo.0.min(m.point.0 - 40. * scale);
            lo.1 = lo.1.min(m.point.1 - 56. * scale);
            hi.0 = hi.0.max(m.point.0 + 40. * scale);
            hi.1 = hi.1.max(m.point.1 + 40. * scale);
        }
        let (left, top) = (lo.0.floor() as i32, lo.1.floor() as i32);
        // Quantize the backing bitmap, not the path. Avoid allocating a new
        // DIB for every pixel of travel during a drag.
        let dim = |span: f32| (span.ceil() as u32 + 1).min(2048).next_multiple_of(64);
        let (w, h) = (dim(hi.0 - lo.0), dim(hi.1 - lo.1));
        if self
            .layer
            .as_ref()
            .is_none_or(|p| p.width() != w || p.height() != h)
        {
            self.layer = Pixmap::new(w, h);
        }
        let image = self.layer.as_mut()?;
        image.fill(Color::TRANSPARENT);
        let local = |(a, b): Pos| ((a - left as f32) / scale, (b - top as f32) / scale);
        let mut fx = Brush {
            image,
            scale,
            cat: settings.who == Character::Juzi,
        };
        let (cx, cy) = local(center);
        let k = (age / duration).clamp(0., 1.);
        let fade = (1. - k).powi(2);
        let (main, accent) = fx.palette();
        if self.trail.len() >= 2 {
            let mut prev = None;
            for mark in &self.trail {
                let age = (t - mark.at) / LIFE;
                let strength = (0.32 + 0.68 * mark.power) * (1. - age).powi(2);
                let (mx, my) = local(mark.point);
                let phase = mark.distance * 0.038;
                let sway = (phase + age * 3.).sin() * (4. + 8. * mark.power);
                let a = (mx, my + sway - age * 22.);
                let b = (mx, my - sway * 0.7 - age * 14.);
                if let Some((last_a, last_b)) = prev {
                    fx.line(last_a, a, main, 0.22 * strength, 11.);
                    fx.line(last_a, a, main, 0.95 * strength, 3.);
                    fx.line(last_b, b, accent, 0.91 * strength, 2.);
                    fx.line(last_a, a, 0xffffff, 0.85 * strength, 1.);
                }
                if mark.spark {
                    let r = (5. + 5. * mark.power) * (1. - age * 0.65);
                    fx.charm(
                        a.0 + age * phase.sin() * 14.,
                        a.1 - 14. * age,
                        r,
                        (1. - age) * 0.95,
                    );
                }
                prev = Some((a, b));
            }
        }
        match self.mode {
            Mode::Press(_) => {
                let radius = 5. + 49. * (1. - fade);
                fx.ring((cx, cy), radius, radius, main, 0.32 * fade, 8.);
                fx.ring((cx, cy), radius, radius, main, 1. - k, 2.6);
                fx.ring((cx, cy), radius - 1., radius - 1., 0xffffff, 1. - k, 1.2);
                fx.ring((cx, cy), radius * 0.68, radius * 0.68, accent, fade, 1.5);
                for i in 0..6 {
                    let angle = i as f32 * TAU / 6. + 0.26 + k * 0.56;
                    let (sy, sx) = angle.sin_cos();
                    let dist = radius + if i % 2 == 0 { 8. } else { 1. };
                    let pos = (cx + dist * sx, cy + dist * sy - 5. * k);
                    if i % 2 == 0 {
                        fx.charm(pos.0, pos.1, 6.6 - 2. * k, 1. - k);
                    } else {
                        fx.dot(pos.0, pos.1, 2., accent, 1. - k);
                    }
                }
            }
            Mode::Land => {
                let power = self.trail.back().map_or(force, |m| m.power).max(force);
                let r = size * (0.08 + (0.29 + 0.08 * power) * (1. - fade));
                let ground = cy + size * 0.095;
                fx.ring((cx, ground), r, r * 0.17, main, 0.3 * fade, 7.);
                fx.ring((cx, ground), r, r * 0.17, main, 1. - k, 2.8);
                fx.ring((cx, ground), r, r * 0.17, 0xffffff, 1. - k, 1.2);
                for dir in [-1., 1.] {
                    let lift = (30. + power * 36.) * (4. * k * (1. - k));
                    fx.charm(cx + dir * r, ground - lift, 7.5 - 3. * k, 1. - k);
                    fx.dot(
                        cx + dir * r * 0.7,
                        ground - lift * 0.62,
                        2.8,
                        accent,
                        1. - k,
                    );
                }
            }
            Mode::Welcome => {
                for i in 0..8 {
                    let phase = (k - i as f32 * 0.053) * 1.75;
                    if !(0.0..1.).contains(&phase) {
                        continue;
                    }
                    let a = i as f32 * TAU / 8. + phase * 0.42;
                    let r = size * (0.32 + phase * 0.15);
                    fx.charm(
                        cx + r * a.cos(),
                        cy + r * a.sin(),
                        if i % 2 == 0 { 9. } else { 6. },
                        (phase * TAU * 0.5).sin(),
                    );
                }
            }
            _ => {}
        }
        Some((left, top, image))
    }
}

struct Brush<'a> {
    image: &'a mut Pixmap,
    scale: f32,
    cat: bool,
}
impl Brush<'_> {
    fn palette(&self) -> (u32, u32) {
        if self.cat {
            (0xf79a35, 0x16c8c2)
        } else {
            (0x8676f7, 0x4ee1fa)
        }
    }
    fn path(&mut self, path: Option<Path>, color: u32, alpha: f32, width: f32) {
        let Some(path) = path else { return };
        let mut paint = Paint::default();
        paint.set_color_rgba8(
            (color >> 16) as u8,
            (color >> 8) as u8,
            color as u8,
            (alpha * 255.) as u8,
        );
        let tr = Transform::from_scale(self.scale, self.scale);
        if width > 0. {
            self.image.stroke_path(
                &path,
                &paint,
                &Stroke {
                    width,
                    line_cap: tiny_skia::LineCap::Round,
                    ..Default::default()
                },
                tr,
                None,
            );
        } else {
            self.image
                .fill_path(&path, &paint, FillRule::Winding, tr, None);
        }
    }
    fn dot(&mut self, x: f32, y: f32, r: f32, color: u32, opacity: f32) {
        self.path(PathBuilder::from_circle(x, y, r), color, opacity, 0.)
    }
    fn line(&mut self, from: Pos, to: Pos, color: u32, opacity: f32, width: f32) {
        let mut b = PathBuilder::new();
        b.move_to(from.0, from.1);
        b.line_to(to.0, to.1);
        self.path(b.finish(), color, opacity, width);
    }
    fn ring(&mut self, (x, y): Pos, rx: f32, ry: f32, color: u32, opacity: f32, width: f32) {
        if let Some(rect) = Rect::from_xywh(x - rx, y - ry, 2. * rx, 2. * ry) {
            self.path(PathBuilder::from_oval(rect), color, opacity, width);
        }
    }
    fn charm(&mut self, x: f32, y: f32, r: f32, opacity: f32) {
        let (color, _) = self.palette();
        self.dot(x, y, r * 1.4, color, opacity * 0.17);
        if self.cat {
            for (u, v, sz) in [
                (0., 0.34, 0.57),
                (-0.69, -0.21, 0.23),
                (-0.26, -0.63, 0.26),
                (0.29, -0.63, 0.26),
                (0.7, -0.19, 0.22),
            ] {
                let (x, y) = (x + r * u, y + r * v);
                self.dot(x, y, r * sz + 0.9, 0xfffaf0, opacity);
                self.dot(x, y, r * sz, 0xf38334, opacity);
            }
        } else {
            for (r, color) in [(r * 1.24, 0xffffff), (r, 0xffc148)] {
                let mut b = PathBuilder::new();
                b.move_to(x, y - r);
                for (a, bx, c, d) in [
                    (0.18, -0.21, 0.85, 0.),
                    (0.18, 0.21, 0., 1.),
                    (-0.18, 0.21, -0.85, 0.),
                    (-0.18, -0.21, 0., -1.),
                ] {
                    b.quad_to(x + a * r, y + bx * r, x + c * r, y + d * r);
                }
                b.close();
                self.path(b.finish(), color, opacity, 0.);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ripples_use_physical_click_positions_and_quiet_cancels_them() {
        let mut effects = Effects::default();
        let mut settings = Settings::default();
        effects.press(0., (-341, 152));
        let (x, y, img) = effects
            .frame(0.1, (-700, 900), 354, 1.5, &settings, 0.)
            .unwrap();
        let mut count = 0;
        for (index, p) in img.pixels().iter().enumerate() {
            if p.alpha() > 0 {
                let dx = (index as i32 % img.width() as i32 + x + 341) as f32;
                let dy = (index as i32 / img.width() as i32 + y - 152) as f32;
                assert!(dx.hypot(dy) < 74.);
                count += 1;
            }
        }
        assert!(count > 400);
        assert!(
            effects
                .frame(0.5, (0, 0), 354, 1.5, &settings, 0.)
                .is_none()
        );
        effects.welcome(1.);
        assert!(
            effects
                .frame(1.2, (0, 0), 354, 1.5, &settings, 0.)
                .is_some()
        );
        settings.quiet = true;
        assert!(
            effects
                .frame(1.3, (0, 0), 354, 1.5, &settings, 0.)
                .is_none()
        );
        assert!(effects.layer.is_none() && effects.trail.is_empty());
    }
    #[test]
    fn moving_trails_are_bounded_and_resting_or_landing_clears_them() {
        let mut fx = Effects::default();
        let settings = Settings {
            who: Character::Juzi,
            ..Default::default()
        };
        fx.drag();
        for i in 0..100 {
            let frame = fx.frame(i as f32 * 0.016, (i * 20, 450), 236, 1., &settings, 0.8);
            if i > 0 {
                let image = frame.unwrap().2;
                assert!(image.width() <= 448 && image.height() <= 128);
            }
        }
        assert!(fx.trail.len() <= 28);
        assert!(
            fx.frame(1.62, (3300, 450), 236, 1., &settings, 0.8)
                .is_none()
        );
        assert!(fx.frame(2.1, (3300, 450), 236, 1., &settings, 0.).is_none());
        fx.land(2.12);
        assert!(
            fx.frame(2.2, (3300, 450), 236, 1., &settings, 0.6)
                .is_some()
        );
        assert!(fx.frame(2.7, (3300, 450), 236, 1., &settings, 0.).is_none());
    }
}

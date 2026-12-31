mod actions;
mod juzi;
mod sparkles;
use crate::{
    idle::Act,
    motion::{Pose, Rig},
};
use image::{RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use tiny_skia::Pixmap;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Character {
    #[default]
    Xingling,
    Juzi,
}
impl Character {
    pub fn other(self) -> Self {
        match self {
            Self::Xingling => Self::Juzi,
            Self::Juzi => Self::Xingling,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Xingling => "星铃",
            Self::Juzi => "小橘",
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Scene {
    #[default]
    Normal,
    Carried,
    Busy,
    Memory,
    Gaming,
    Idle(Act),
    Sweep,
    Happy,
}

fn texture(data: &[u8]) -> RgbaImage {
    let mut image = image::load_from_memory(data)
        .expect("built-in RGBA")
        .into_rgba8();
    for p in image.pixels_mut() {
        for k in 0..3 {
            p[k] = ((p[k] as u16 * p[3] as u16 + 127) / 255) as u8
        }
    }
    image
}

pub struct Portrait {
    atlas: RgbaImage,
    kitten: RgbaImage,
    actions: actions::Library,
    rig: Rig,
}
impl Portrait {
    pub fn load() -> Self {
        let raw = texture(include_bytes!("../assets/xingling-atlas.png"));
        assert_eq!(raw.dimensions(), (1254, 1254));
        let kitten = texture(include_bytes!("../assets/juzi-drag.png"));
        assert_eq!(kitten.dimensions(), (1536, 1024));
        Self {
            kitten,
            // Filter once in premultiplied space so fine lashes and loose strands
            // do not shimmer when projected down to desktop scale.
            atlas: imageops::resize(&raw, 627, 627, imageops::FilterType::Triangle),
            actions: actions::Library::load(),
            rig: Rig::load(),
        }
    }
    pub fn render(&mut self, who: Character, scene: Scene, side: u32, p: Pose) -> Pixmap {
        let mut img = match (who, scene) {
            (Character::Juzi, Scene::Carried) => juzi::render(&self.kitten, side, p),
            (
                Character::Xingling,
                Scene::Normal
                | Scene::Carried
                | Scene::Sweep
                | Scene::Happy
                | Scene::Idle(Act::Calm | Act::Look | Act::Wink | Act::Tilt),
            ) => self.girl(side, p),
            _ => self.actions.render(who, scene, side, p),
        };
        sparkles::draw(&mut img, who, p);
        img
    }
    fn girl(&mut self, size: u32, p: Pose) -> Pixmap {
        self.rig.update(&p);
        let rig = &self.rig;
        let mut frame = Frame::new(size, &self.atlas, 0.5);
        // The desk and elbows stay put. The shoulders take the load first,
        // then the neck and the two strands follow on different time scales.
        let d = p.drag;
        let lean = d.x * 43.;
        let drop = 35. * d.land + 17. * d.y + 17. * d.sleepy + 6. * d.held;
        let head_x = lean + d.x * 8.;
        let head_y = (drop + 8. * d.land).max(-5.);
        // Refit the original deformation fields to the new, longer silhouette.
        // Each tail starts underneath its ribbon and lags behind at the tip.
        for i in 0..2 {
            let rect = if i == 0 {
                [635., 2., 1252., 623.]
            } else {
                [629., 632., 1252., 1252.]
            };
            frame.grid(rect, 12, 16, |x, y, u, v| {
                let dir = if i == 0 { -1. } else { 1. };
                let sx = if i == 0 { 1220. - x } else { x - 657. };
                let sy = y - if i == 0 { 35. } else { 662. };
                let (dx, dy) = rig.hair(i, u, v);
                let b = (sy / 560.).clamp(0., 1.);
                let (anchor_x, anchor_y) = rig.face(0.5 + dir * 0.324, 0.225);
                let lag = b * b * (3. - 2. * b);
                // Bend the whole lock upward at the edge without pinching the
                // curl. Every strand at a given height keeps its original width.
                let swing = p.lag.0 * 102. + d.x * 32.;
                let outward = (dir * swing).max(0.);
                let tip = swing - dir * (outward - 42. * (outward / 42.).tanh());
                let drift = (head_x + 176. * p.tilt) * (1. - lag) + tip * lag;
                (
                    430. + drift
                        + dir * (104. + sx * 0.354 + sy * 0.093)
                        + anchor_x * 0.53
                        + (dx - anchor_x) * b * 0.67,
                    93. + dir * 104. * p.tilt
                        + head_y * (1. - lag)
                        + (p.lag.1 * 84. - d.force * 42. - 0.33 * outward) * lag
                        + sy * 0.99
                        + anchor_y * 0.52
                        + (dy - anchor_y) * b * 0.75,
                )
            });
        }
        // Underlap the cut edge of the neck with shaded skin, even when
        // looking up. Both ends follow their respective rig anchors.
        frame.grid([285., 704., 348., 715.], 5, 6, |_, _, u, v| {
            let (fx, fy) = rig.face(0.5, 0.74);
            let (tx, ty) = rig.body(0.5, 0.08);
            let bend = (1. - v) * fx * 0.45 + v * tx * 0.65;
            (
                430. + (u - 0.5) * 83. + bend + (1. - v) * head_x + v * lean,
                236. + v * 86. + (1. - v) * (fy * 0.47 + head_y) + v * (ty * 0.67 + drop),
            )
        });
        frame.grid([1., 665., 624., 1251.], 16, 18, |x, y, u, v| {
            let (dx, dy) = rig.body(u, v);
            let shoulder = ((1060. - y) / 285.).clamp(0., 1.);
            let weight = shoulder * shoulder * (3. - 2. * shoulder);
            (
                430. + (x - 320.) * 0.96 + dx * 0.65 + lean * weight,
                294. + (y - 682.) * 0.966 + dy * 0.67 + (drop + (x - 320.) * 0.079 * d.x) * weight,
            )
        });
        // Keep source eyelashes and iris detail. Rows concentrate on the
        // eyelid opening and close along an arc instead of squashing the face.
        frame.grid([20., 2., 612., 622.], 68, 84, |x, y, u, v| {
            let (dx, dy) = rig.face(u, v);
            let (_, center) = rig.face(0.5, v);
            let (gx, gy) = eye_deform(x, y, p);
            let y = y - chin_lift(x, y);
            (
                430. + head_x + (x - 319. + gx) * 0.544 + dx * 0.57 - (y - 475.) * 0.544 * p.tilt,
                14. + head_y
                    + (y + gy) * 0.544
                    + dy * 0.30
                    + center * 0.21
                    + (x - 319.) * 0.544 * p.tilt,
            )
        });
        frame.finish()
    }
}

// Round just the tip of the jaw in local coordinates, before head rotation.
// At the edge of the chin both the displacement and its slope reach zero.
fn chin_lift(x: f32, y: f32) -> f32 {
    let depth = ((y - 479.) / 62.).clamp(0., 1.);
    let tip = (1. - (x - 319.).abs() / 54.).max(0.);
    13. * tip * tip * depth * depth * (3. - 2. * depth)
}

fn eye_deform(x: f32, y: f32, p: Pose) -> (f32, f32) {
    let (cx, dir) = if x < 320. { (233., -1.) } else { (406., 1.) };
    let open = if x < 320. {
        p.open * (1. - p.wink)
    } else {
        p.open
    };
    let k = (x - cx) * dir / 58.;
    let fade = |n: f32| {
        let a = n.clamp(0., 1.);
        a * a * (3. - 2. * a)
    };
    let weight = fade((1.22 - k.abs()) / 0.45);
    let top = 330. + 14. * k * k - 6. * k;
    let bottom = 372. - 16. * k * k - 6. * k;
    let iris = fade((1. - k.abs()) * 1.7)
        * fade((y - top + 2.) / 14.)
        * fade((bottom + 2. - y) / 13.)
        * open;
    let shut = 365. - 12. * k * k - 6. * k;
    let lid = if y < top {
        (shut - top) * fade((y - 282.) / (top - 282.))
    } else if y > bottom {
        (shut - bottom) * fade((411. - y) / (411. - bottom))
    } else {
        shut - y
    };
    let d = p.drag;
    let alert = d.held * (1. - d.force) * (1. - d.sleepy);
    let brow = fade((32. - (y - 289.).abs()) / 23.) * fade((1.42 - k.abs()) / 0.5);
    let widen = (y - 353.) * 0.28 * fade((63. - (y - 353.).abs()) / 35.) * weight * alert * open;
    let brow_lift = brow * (-14. * alert - 18. * k * d.force);
    let lip = fade((28. - (y - 469.).abs()) / 20.) * fade((49. - (x - 320.).abs()) / 35.);
    (
        p.eye_x * 10.5 * iris,
        -p.eye_y * 5. * iris + lid * weight * (1. - open) + widen + brow_lift
            - 6. * lip * (alert + d.force),
    )
}

#[derive(Copy, Clone, Default)]
struct Vertex {
    x: f32,
    y: f32,
    u: f32,
    v: f32,
}
struct Frame<'a> {
    tex: &'a RgbaImage,
    side: usize,
    supersample: bool,
    uv_scale: f32,
    pixels: Vec<u8>,
}
impl<'a> Frame<'a> {
    fn new(n: u32, tex: &'a RgbaImage, uv_scale: f32) -> Self {
        let supersample = n < 308;
        let side = n as usize * if supersample { 2 } else { 1 };
        Self {
            tex,
            side,
            supersample,
            uv_scale,
            pixels: vec![0; side * side * 4],
        }
    }
    fn grid(
        &mut self,
        rect: [f32; 4],
        nx: usize,
        ny: usize,
        point: impl Fn(f32, f32, f32, f32) -> (f32, f32),
    ) {
        let scale = self.side as f32 / 860.;
        let mut row = vec![Vertex::default(); nx + 1];
        for j in 0..=ny {
            let mut prev = Vertex::default();
            for i in 0..=nx {
                let (a, b) = (i as f32 / nx as f32, j as f32 / ny as f32);
                let (u, v) = (
                    rect[0] + (rect[2] - rect[0]) * a,
                    rect[1] + (rect[3] - rect[1]) * b,
                );
                let (x, y) = point(u, v, a, b);
                let vert = Vertex {
                    x: x * scale - 0.5,
                    y: y * scale - 0.5,
                    u: (u + 0.5) * self.uv_scale - 0.5,
                    v: (v + 0.5) * self.uv_scale - 0.5,
                };
                if i > 0 && j > 0 {
                    self.triangle(prev, row[i], row[i - 1]);
                    self.triangle(row[i], vert, row[i - 1]);
                }
                prev = row[i];
                row[i] = vert;
            }
        }
    }
    fn triangle(&mut self, a: Vertex, b: Vertex, c: Vertex) {
        let (bx, by, cx, cy) = (b.x - a.x, b.y - a.y, c.x - a.x, c.y - a.y);
        let det = bx * cy - cx * by;
        if det < 1e-6 {
            return;
        }
        let x0 = a.x.min(b.x).min(c.x).ceil().max(0.) as usize;
        let y0 = a.y.min(b.y).min(c.y).ceil().max(0.) as usize;
        let x1 = (a.x.max(b.x).max(c.x).floor() as i32 + 1).clamp(0, self.side as i32) as usize;
        let y1 = (a.y.max(b.y).max(c.y).floor() as i32 + 1).clamp(0, self.side as i32) as usize;
        let inv = 1. / det;
        let width = self.tex.width() as usize * 4;
        let img = self.tex.as_raw();
        for y in y0..y1 {
            let dy = y as f32 - a.y;
            for x in x0..x1 {
                let dx = x as f32 - a.x;
                let l = (dx * cy - dy * cx) * inv;
                let m = (dy * bx - dx * by) * inv;
                if l < 0. || m < 0. || l + m > 1. {
                    continue;
                }
                let u = a.u + (b.u - a.u) * l + (c.u - a.u) * m;
                let v = a.v + (b.v - a.v) * l + (c.v - a.v) * m;
                let offset = (u as usize) * 4 + (v as usize) * width;
                let sample = &img[offset..offset + width + 8];
                let fx = u.fract();
                let fy = v.fract();
                let channel = |k: usize| {
                    let top = (1. - fx) * sample[k] as f32 + fx * sample[k + 4] as f32;
                    let bot =
                        (1. - fx) * sample[k + width] as f32 + fx * sample[k + width + 4] as f32;
                    (top + (bot - top) * fy + 0.5) as u8
                };
                let alpha = channel(3);
                if alpha == 0 {
                    continue;
                }
                let start = 4 * (x + y * self.side);
                let out = &mut self.pixels[start..start + 4];
                for (k, val) in out.iter_mut().enumerate() {
                    let src = if k == 3 { alpha } else { channel(k) };
                    *val = src
                        .saturating_add(((*val as u16 * (255 - alpha) as u16 + 127) / 255) as u8);
                }
            }
        }
    }
    fn finish(self) -> Pixmap {
        if !self.supersample {
            let side = self.side as u32;
            return Pixmap::from_vec(
                self.pixels,
                tiny_skia::IntSize::from_wh(side, side).unwrap(),
            )
            .unwrap();
        }
        let n = self.side / 2;
        let mut out = Pixmap::new(n as u32, n as u32).unwrap();
        for (i, pixel) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let offset = (i / n * self.side + i % n) * 8;
            let s = &self.pixels[offset..];
            let row = self.side * 4;
            for k in 0..4 {
                pixel[k] = ((s[k] as u16
                    + s[k + 4] as u16
                    + s[row + k] as u16
                    + s[row + k + 4] as u16
                    + 2)
                    / 4) as u8;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn carried_poses_have_clear_margins_and_a_stationary_desk() {
        use crate::{drag::Response, motion::Motion};
        let mut art = Portrait::load();
        let mut board = Pixmap::new(4 * 288, 4 * 288).unwrap();
        let mut desk = None;
        board.fill(tiny_skia::Color::from_rgba8(41, 54, 95, 255));
        for (i, (x, y, force, dizzy, sleepy, land)) in [
            (0., 0., 0., 0., 0., 0.),
            (-0.4, 0., 0.35, 0., 0., 0.),
            (-0.9, 0., 0.92, 0., 0., 0.),
            (0.9, 0., 0.9, 1., 0., 0.),
            (0., 0., 0., 0., 1., 0.),
            (0., -0.9, 0.9, 0., 0., 0.),
            (0., 0.9, 0.9, 0., 0., 0.),
            (0., 0., 0., 0., 0., 0.89),
        ]
        .into_iter()
        .enumerate()
        {
            let mut m = Motion::default();
            let mut p = Pose::default();
            for k in 0..20 {
                p = m.tick(
                    k as f32 / 60.,
                    (0., 0.),
                    Response {
                        held: if land == 0. { 1. } else { 0. },
                        x,
                        y,
                        force,
                        dizzy,
                        sleepy,
                        land,
                    },
                );
            }
            for (row, who) in [Character::Xingling, Character::Juzi]
                .into_iter()
                .enumerate()
            {
                let frame = art.render(who, Scene::Carried, 288, p);
                board.draw_pixmap(
                    (i % 4) as i32 * 288,
                    ((i / 4) * 2 + row) as i32 * 288,
                    frame.as_ref(),
                    &Default::default(),
                    tiny_skia::Transform::identity(),
                    None,
                );
                if row == 0 {
                    let front_edge = &frame.data()[269 * 288 * 4..281 * 288 * 4];
                    assert!(frame.pixel(144, 275).unwrap().alpha() > 245);
                    assert!(desk.get_or_insert_with(|| front_edge.to_vec()) == front_edge);
                }
                for k in 0..288 {
                    for (x, y) in [(0, k), (287, k), (k, 0), (k, 287)] {
                        assert!(
                            frame.pixel(x, y).unwrap().alpha() < 64,
                            "pose {i} clips {who:?} at {x},{y}"
                        );
                    }
                }
                assert!(frame.pixels().iter().filter(|px| px.alpha() > 128).count() > 15000);
            }
        }
        crate::test_image(&board, "drag-poses");
    }
    #[test]
    fn action_frames_move_without_losing_the_transparent_margin() {
        let mut art = Portrait::load();
        for who in [Character::Xingling, Character::Juzi] {
            let mut grid = std::env::var_os("DESKLING_PREVIEW_DIR")
                .map(|_| Pixmap::new(4 * 144, who.moves().len() as u32 * 144).unwrap());
            for (row, &(scene, name)) in who.moves().iter().enumerate() {
                let mut previous = None;
                for i in 0..4 {
                    let time = 1. + 0.05 * i as f32;
                    let p = Pose {
                        time,
                        breath: (time * 1.6).sin(),
                        open: 1.,
                        ..Default::default()
                    };
                    let img = art.render(who, scene, 144, p);
                    assert_eq!(img.data()[3], 0, "{who:?} {name}");
                    assert!(
                        img.pixels().iter().filter(|p| p.alpha() > 128).count() > 1800,
                        "{who:?} {name}"
                    );
                    if let Some(prev) = previous {
                        assert!(img.data() != prev, "static {who:?} {name}");
                    }
                    if let Some(grid) = &mut grid {
                        grid.draw_pixmap(
                            i * 144,
                            row as i32 * 144,
                            img.as_ref(),
                            &Default::default(),
                            tiny_skia::Transform::identity(),
                            None,
                        );
                    }
                    previous = Some(img.data().to_owned());
                }
            }
            if let Some(grid) = grid {
                crate::test_image(
                    &grid,
                    if who == Character::Juzi {
                        "cat-frames"
                    } else {
                        "girl-frames"
                    },
                );
            }
        }
    }
    #[test]
    fn jaw_rounding_leaves_lips_and_cheeks_in_place() {
        assert_eq!(chin_lift(319., 478.), 0.);
        assert_eq!(chin_lift(258., 525.), 0.);
        assert_eq!(chin_lift(380., 525.), 0.);
        assert!(chin_lift(319., 545.) > chin_lift(331., 539.));
        for x in 0..54 {
            assert_eq!(
                chin_lift(319. - x as f32, 533.),
                chin_lift(319. + x as f32, 533.)
            );
        }
    }
    #[test]
    fn portraits_are_transparent_and_animated() {
        let mut art = Portrait::load();
        let mut prev = None;
        for (name, x, y, o) in [
            ("front", 0., 0., 1.),
            ("left", -1., -1., 1.),
            ("right", 1., 1., 1.),
            ("blink", 0., 0., 0.),
            ("half", 0., 0., 0.5),
        ] {
            let p = Pose {
                turn: x,
                nod: y,
                eye_x: x,
                eye_y: y,
                open: o,
                breath: y.max(0.),
                swing: x * 0.5,
                ..Default::default()
            };
            let img = art.render(Character::Xingling, Scene::Normal, 480, p);
            assert_eq!(img.data()[3], 0);
            assert!(img.pixels().iter().filter(|px| px.alpha() > 128).count() > 45000);
            // Under the chin the animated face and the collar must stay joined.
            for y in 145..198 {
                for x in 234..246 {
                    assert!(img.pixel(x, y).unwrap().alpha() > 245, "{name} ({x}, {y})");
                }
            }
            if let Some(prior) = prev {
                assert_ne!(img.data(), prior);
            }
            crate::test_image(&img, name);
            prev = Some(img.data().to_owned());
        }
        for s in [
            Scene::Normal,
            Scene::Busy,
            Scene::Memory,
            Scene::Idle(Act::Sleep),
            Scene::Sweep,
            Scene::Happy,
        ] {
            let img = art.render(Character::Juzi, s, 160, Pose::default());
            assert_eq!(img.data()[3], 0);
        }
    }
}

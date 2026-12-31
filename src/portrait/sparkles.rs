use super::{Character, Pose};
use std::f32::consts::TAU;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

pub(super) fn draw(img: &mut Pixmap, who: Character, p: Pose) {
    if p.tap > 0. && p.tap < 1. {
        hearts(img, p.tap);
    }
    let amount = p.drag.dizzy;
    if amount <= 0. {
        return;
    }
    let side = img.width() as f32;
    let (cx, cy, width) = match who {
        Character::Xingling => (0.50 + 0.05 * p.drag.x, 0.09, 0.27),
        Character::Juzi => (0.48, 0.12, 0.32),
    };
    let mut path = PathBuilder::new();
    path.move_to(0., -1.);
    for i in 1..10 {
        let (s, c) = (i as f32 * TAU / 10.).sin_cos();
        let r = if i % 2 == 0 { 1. } else { 0.55 };
        path.line_to(s * r, -c * r);
    }
    path.close();
    let star = path.finish().unwrap();
    let mut paint = Paint::default();

    // Draw the far side of the tilted orbit first. Keep its highest tip
    // inside the window even at the minimum 80 px desktop size.
    let spread = 0.65 + 0.35 * amount;
    let mut orbit = [0., 1., 2.].map(|i| (p.time * 4.4 + i * TAU / 3.).sin_cos());
    orbit.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    for (depth, horizontal) in orbit {
        let x = side * (cx + width * horizontal * spread);
        let y = side * (cy + 0.044 * depth * spread);
        let radius = (side * 0.044).max(4.2) * (0.82 + 0.18 * depth) * spread;
        let alpha = (255. * amount * (0.90 + 0.10 * depth)) as u8;
        let (s, c) = (horizontal * 0.43).sin_cos();
        for (scale, lift, [r, g, b]) in [
            (1., 0., [129, 68, 29]),
            (0.78, 0., [255, 185, 28]),
            (0.50, 0.10, [255, 247, 166]),
        ] {
            let (u, v) = (c * radius * scale, s * radius * scale);
            let tr = Transform::from_row(u, v, -v, u, x, y - lift * radius);
            paint.set_color_rgba8(r, g, b, alpha);
            img.fill_path(&star, &paint, FillRule::Winding, tr, None);
        }
    }
}

fn hearts(img: &mut Pixmap, t: f32) {
    let side = img.width() as f32;
    let mut path = PathBuilder::new();
    path.move_to(0., 1.);
    path.cubic_to(-1.88, -0.32, -0.72, -1.48, 0., -0.6);
    path.cubic_to(0.72, -1.48, 1.88, -0.32, 0., 1.);
    path.close();
    let heart = path.finish().unwrap();
    let mut paint = Paint::default();
    for (offset, x, r) in [(0., 0.80, 0.055), (0.18, 0.9, 0.034)] {
        let k = ((t - offset) / (1. - offset)).clamp(0., 1.);
        if k <= 0. {
            continue;
        }
        let f = (k * std::f32::consts::PI).sin().max(0.);
        let size = side * r * f.sqrt();
        let (s, c) = (0.23 * (k * 5.).sin()).sin_cos();
        let px = side * (x + 0.028 * (k * 6.).sin());
        let py = side * (0.27 - 0.215 * k);
        for (scale, [red, g, b]) in [(1.1, [255, 255, 255]), (0.9, [250, 91, 141])] {
            let (a, bx) = (size * scale * c, size * scale * s);
            paint.set_color_rgba8(red, g, b, (f * 510.).min(255.) as u8);
            img.fill_path(
                &heart,
                &paint,
                FillRule::Winding,
                Transform::from_row(a, bx, -bx, a, px, py),
                None,
            );
        }
    }
}

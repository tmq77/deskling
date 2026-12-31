//! Celestial crest, wing tips and a hanging crystal. Keep the corners
//! transparent and the centre quiet enough for live graphs and small text.
use crate::paint::{Canvas, Ink, WHITE};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Point, SpreadMode,
    Stroke, Transform,
};

const BLUE: Ink = 0x4357a0;
const DEEP: Ink = 0x263c80;
const GOLD: Ink = 0xf4be5c;

fn rgb(c: Ink, a: u8) -> Color {
    Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, a)
}

fn shape(c: &mut Canvas, tr: Transform, p: &Path, stops: &[(f32, Ink)], border: Ink, width: f32) {
    let fill = Paint {
        shader: LinearGradient::new(
            Point::from_xy(0., p.bounds().top()),
            Point::from_xy(0., p.bounds().bottom()),
            stops
                .iter()
                .map(|&(at, color)| GradientStop::new(at, rgb(color, 255)))
                .collect(),
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap(),
        ..Default::default()
    };
    c.img.fill_path(p, &fill, FillRule::Winding, tr, None);
    let mut line = Paint::default();
    line.set_color(rgb(border, 255));
    c.img.stroke_path(
        p,
        &line,
        &Stroke {
            width,
            ..Default::default()
        },
        tr,
        None,
    );
}

fn edge(h: f32) -> Path {
    let mut p = PathBuilder::new();
    let mid = h * 0.5;
    p.move_to(233., 24.);
    p.cubic_to(303., 24., 324., 57., 375., 43.);
    p.cubic_to(424., 28., 446., 67., 433., 121.);
    p.cubic_to(418., 174., 462., mid - 47., 441., mid + 7.);
    p.cubic_to(418., mid + 62., 460., h - 141., 434., h - 84.);
    p.cubic_to(418., h - 45., 399., h - 37., 344., h - 37.);
    p.cubic_to(263., h - 37., 266., h - 15., 233., h - 15.);
    p.cubic_to(200., h - 15., 203., h - 37., 122., h - 37.);
    p.cubic_to(67., h - 37., 48., h - 45., 32., h - 84.);
    p.cubic_to(6., h - 141., 48., mid + 62., 25., mid + 7.);
    p.cubic_to(4., mid - 47., 48., 174., 33., 121.);
    p.cubic_to(20., 67., 42., 28., 91., 43.);
    p.cubic_to(142., 57., 163., 24., 233., 24.);
    p.close();
    p.finish().unwrap()
}

fn facet(c: &mut Canvas, tr: Transform, pts: &[(f32, f32)], color: Ink) {
    let mut p = PathBuilder::new();
    p.move_to(pts[0].0, pts[0].1);
    for &(x, y) in &pts[1..] {
        p.line_to(x, y);
    }
    p.close();
    let mut ink = Paint::default();
    ink.set_color(rgb(color, 255));
    c.img
        .fill_path(&p.finish().unwrap(), &ink, FillRule::Winding, tr, None);
}

pub(super) fn draw(c: &mut Canvas, scale: f32, h: f32) {
    let tr = Transform::from_scale(scale, scale);
    let mid = h * 0.5;
    let outline = edge(h);
    let mut glow = Paint::default();
    for width in [24., 18., 12., 7.] {
        glow.set_color(rgb(0x202e60, 14));
        c.img.stroke_path(
            &outline,
            &glow,
            &Stroke {
                width,
                ..Default::default()
            },
            tr.post_translate(0., 3. * scale),
            None,
        );
    }
    c.img
        .fill_path(&outline, &glow, FillRule::Winding, tr, None);
    let pearl = [
        (0., 0xb9d4ff),
        (0.11, 0xf4f5ff),
        (0.38, 0xfafcff),
        (0.85, 0xf6f8ff),
        (1., 0xd5d9ff),
    ];
    for (width, color) in [(9., DEEP), (6.8, GOLD), (5., BLUE), (2., 0xc0dfff)] {
        shape(c, tr, &outline, &pearl, color, width);
    }
    for side in [-1., 1.] {
        let sx = |x: f32| 233. + x * side;
        let mirror = Transform::from_row(scale * side, 0., 0., scale, 233. * scale, 0.);
        // Three overlapping, tapered feathers at the crown.
        for i in 0..3 {
            let d = i as f32;
            let tip = 108. - d * 21.;
            let y = 12. + d * 14.;
            let mut wing = PathBuilder::new();
            wing.move_to(5., 31. + d * 5.);
            wing.cubic_to(35., 24. + d * 7., tip - 30., y + 15., tip, y);
            wing.quad_to(tip - 14., y + 32. - d * 6., 18., 55.);
            wing.line_to(5., 31. + d * 5.);
            wing.close();
            shape(
                c,
                mirror,
                &wing.finish().unwrap(),
                &[(0., WHITE), (0.5, 0xe6f6ff), (1., 0x88adef)],
                BLUE,
                1.2,
            );
        }
        // Narrow shoulders open out into winged points below the tabs.
        let mut fin = PathBuilder::new();
        fin.move_to(198., mid - 88.);
        fin.quad_to(216., mid - 92., 226., mid - 115.);
        fin.quad_to(228., mid - 72., 208., mid - 47.);
        fin.quad_to(215., mid - 48., 221., mid - 53.);
        fin.quad_to(220., mid - 29., 208., mid - 14.);
        fin.quad_to(215., mid - 19., 222., mid - 20.);
        fin.quad_to(218., mid + 4., 207., mid + 9.);
        fin.cubic_to(211., mid - 23., 201., mid - 61., 198., mid - 88.);
        fin.close();
        shape(
            c,
            mirror,
            &fin.finish().unwrap(),
            &[(0., WHITE), (0.44, 0xc8e1ff), (1., 0x838cdd)],
            BLUE,
            1.5,
        );
        // Long, slim decorations leave the interaction area undisturbed.
        c.stroke(
            &[
                (sx(197.), 128.),
                (sx(203.), mid - 48.),
                (sx(202.), mid + 4.),
                (sx(195.), mid + 60.),
            ],
            1.6,
            0xa8b9eb,
        );
        c.star(sx(199.), mid - 32., 8., GOLD);
        c.dot(sx(199.), mid - 32., 2., WHITE);
        c.dot(sx(197.), mid + 23., 2.2, 0x8d9edf);
        c.dot(sx(195.), mid + 38., 1.6, 0x8196da);
        for (x, y, r) in [
            (116., 32., 4.),
            (130., 38., 2.),
            (149., 31., 6.),
            (179., h - 54., 3.),
        ] {
            c.star(sx(x), y, r + 1., BLUE);
            c.star(sx(x), y, r, GOLD);
        }
        let mut base = PathBuilder::new();
        base.move_to(0., h - 35.);
        base.cubic_to(32., h - 19., 72., h - 46., 134., h - 41.);
        base.cubic_to(55., h - 40., 53., h - 6., 0., h - 22.);
        base.close();
        shape(
            c,
            mirror,
            &base.finish().unwrap(),
            &[(0., 0x758de0), (1., DEEP)],
            GOLD,
            1.2,
        );
        facet(
            c,
            mirror,
            &[(0., h - 39.), (11., h - 25.), (0., h - 5.)],
            DEEP,
        );
        facet(
            c,
            mirror,
            &[(0., h - 36.), (9., h - 25.), (0., h - 9.)],
            GOLD,
        );
        facet(
            c,
            mirror,
            &[(0., h - 33.), (6., h - 25.), (0., h - 12.)],
            if side > 0. { 0x47bbdb } else { 0xe1fbff },
        );
    }
    // The gold star mirrors the two star clasps on Xingling's hair.
    for (r, color) in [
        (27., DEEP),
        (25.4, GOLD),
        (23.4, 0xfff1cb),
        (22., DEEP),
        (19., BLUE),
    ] {
        c.dot(233., 34., r, color);
    }
    c.star(233., 34., 24., 0xa36322);
    c.star(233., 33., 22.5, 0xffd054);
    let point = |i: f32| {
        let a = i * std::f32::consts::PI / 5.;
        let r = if i as i32 % 2 == 0 { 22. } else { 10.8 };
        (233. + a.sin() * r, 33. - a.cos() * r)
    };
    for i in 0..10 {
        facet(
            c,
            tr,
            &[(233., 33.), point(i as f32), point(i as f32 + 1.)],
            [
                0xffec98, 0xfffae4, 0xffcc49, 0xffef9b, 0xe88627, 0xffc24a, 0xffda65, 0xfffbcb,
                0xffc04d, 0xffd459,
            ][i],
        );
    }
    c.dot(233., 33., 2.6, WHITE);
}

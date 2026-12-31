//! The desktop strip uses the same sample as the panel. Keep its pixels
//! separate from the character so transitions never blend two readings.
use crate::{
    paint::{Canvas, Fonts, Ink},
    portrait::Character,
    state::Monitor,
};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, SpreadMode,
    Transform,
};

pub const HEIGHT: f32 = 32.;

/// A raised gold rim, enamel inset and the companion's own insignia.
pub(crate) fn emblem(c: &mut Canvas, who: Character, x: f32, y: f32, radius: f32) {
    let (rim, enamel, shine) = match who {
        Character::Xingling => (0x344577, 0x263263, 0x485fb8),
        Character::Juzi => (0x874319, 0x074f56, 0x0a8180),
    };
    let mut dot = |dx: f32, dy: f32, r: f32, color| {
        c.dot(x + radius * dx, y + radius * dy, radius * r, color);
    };
    dot(0., 0., 1., rim);
    dot(0., 0., 0.94, 0xe5a544);
    dot(0., -0.055, 0.89, 0xffefbe);
    dot(0., 0., 0.81, enamel);
    dot(0., -0.065, 0.73, shine);
    match who {
        Character::Xingling => {
            c.star(x, y + radius * 0.075, radius * 0.72, 0xbd721c);
            c.star(x, y + radius * 0.015, radius * 0.70, 0xffd36b);
            c.star(x, y - radius * 0.04, radius * 0.47, 0xfff8d1);
        }
        Character::Juzi => {
            for side in [-1., 1.] {
                dot(side * 0.44, -0.1, 0.13, 0xffd380);
                dot(side * 0.17, -0.36, 0.145, 0xffedb7);
                dot(side * 0.18, 0.29, 0.185, 0xffc66b);
            }
            dot(0., 0.19, 0.247, 0xffc66b);
            dot(-0.045, 0.09, 0.09, 0xffedb7);
        }
    }
}

// Draw both halves from a shared centre. The ribbon folds back on itself
// at the ends, leaving a swallowtail visible behind the light front face.
fn ribbon(c: &mut Canvas, who: Character, scale: f32, half: f32, fold: f32) {
    let (edge, silk, reverse) = match who {
        Character::Xingling => (0x6075a6, 0xd8e9ff, 0x88bddd),
        Character::Juzi => (0xb06b36, 0xffe2af, 0xffb353),
    };
    let tint = |n: Ink| Color::from_rgba8((n >> 16) as u8, (n >> 8) as u8, n as u8, 255);
    let mut fill = |path: PathBuilder, top, middle, bottom| {
        let path = path.finish().unwrap();
        let paint = Paint {
            shader: LinearGradient::new(
                Point::from_xy(0., 3.),
                Point::from_xy(0., 29.),
                vec![
                    GradientStop::new(0., tint(top)),
                    GradientStop::new(0.44, tint(middle)),
                    GradientStop::new(1., tint(bottom)),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap(),
            ..Default::default()
        };
        for dir in [-1., 1.] {
            let tr = Transform::from_row(dir * scale, 0., 0., scale, half * scale, 0.);
            c.img.fill_path(&path, &paint, FillRule::Winding, tr, None);
        }
    };
    let end = half - fold;
    let mut tail = PathBuilder::new();
    tail.move_to(end - 8., 7.);
    tail.line_to(half - 1., 5.);
    tail.line_to(half - 0.59 * fold, 17.);
    tail.line_to(half - 1., 30.);
    tail.line_to(end - 9., 28.);
    tail.close();
    fill(tail, reverse, edge, reverse);
    let face = |inset: f32| {
        let mut p = PathBuilder::new();
        p.move_to(0., 3. + inset);
        p.quad_to(end * 0.5, 5. + inset, end - 2., 2. + inset);
        p.quad_to(end + 1. - inset, 2. + inset, end + 1. - inset, 5.);
        p.line_to(end - 1. - inset, 25.);
        p.quad_to(end - 1. - inset, 28. - inset, end - 4., 28. - inset);
        p.quad_to(end * 0.45, 30. - inset, 0., 28. - inset);
        p.close();
        p
    };
    fill(face(0.), edge, edge, edge);
    fill(face(1.), 0xffffff, 0xffffff, silk);
}

fn readings(m: &Monitor) -> [Option<u8>; 2] {
    let Some(s) = m.data.back().filter(|_| !m.discontinued) else {
        return [None; 2];
    };
    let percent = |n: f32| n.is_finite().then(|| n.round().clamp(0., 100.) as u8);
    [
        percent(s.cpu),
        s.available().and_then(|_| percent(s.memory)),
    ]
}

#[derive(Default)]
pub struct StatusBar {
    values: [Option<u8>; 2],
    who: Character,
    image: Option<Pixmap>,
}

impl StatusBar {
    pub fn render(
        &mut self,
        fonts: &Fonts,
        m: &Monitor,
        width: u32,
        height: u32,
        who: Character,
    ) -> &Pixmap {
        let values = readings(m);
        if self.values != values
            || self.who != who
            || self
                .image
                .as_ref()
                .is_none_or(|p| p.width() != width || p.height() != height)
        {
            let scale = (height as f32 / HEIGHT).min(width as f32 / 168.);
            let span = (width as f32 / scale * 0.74 + 17.)
                .clamp(168., 208.)
                .round();
            let mut c = Canvas::new(fonts, scale, span, HEIGHT);
            let mid = span * 0.5;
            let compact = span < 185.;
            let (fold, radius, label_size, value_size) = if compact {
                (6., 13.5, 11., 11.8)
            } else {
                (10., 14.5, 12., 13.2)
            };
            let (ink, cpu) = match who {
                Character::Xingling => (0x293961, 0x4055ac),
                Character::Juzi => (0x633d2c, 0xaf541f),
            };
            ribbon(&mut c, who, scale, mid, fold);
            let start = fold + 5.;
            let space = mid - radius - 2. - start;
            for ((x, label, color), value) in
                [(start, "CPU", cpu), (mid + radius + 2., "内存", 0x086f72)]
                    .into_iter()
                    .zip(values)
            {
                // Reserve room for the widest sample so neither label jumps
                // when an integer percentage gains or loses a digit.
                let fit = ((space - 2.)
                    / (c.width(label, label_size, true) + c.width("100%", value_size, true)))
                .min(1.);
                let text = value.map_or_else(|| "—".into(), |v| format!("{v}%"));
                c.text(x, 13.5, label, label_size * fit, ink, true);
                c.right(x + space, 13.5, &text, value_size * fit, color, true);
                c.shade([x, 22., space, 2.], 1., color, 42);
                if let Some(n) = value {
                    c.rect([x, 22., space * n as f32 / 100., 2.], 1., color);
                }
            }
            emblem(&mut c, who, mid, radius + 0.5, radius);
            let mut image = Pixmap::new(width, height).unwrap();
            image.draw_pixmap(
                (width as i32 - c.img.width() as i32) / 2,
                0,
                c.img.as_ref(),
                &Default::default(),
                tiny_skia::Transform::identity(),
                None,
            );
            self.image = Some(image);
            self.values = values;
            self.who = who;
        }
        self.image.as_ref().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Sample;

    #[test]
    fn no_data_and_zero_are_distinct_and_stale_readings_disappear() {
        let mut m = Monitor::default();
        assert_eq!(readings(&m), [None; 2]);
        m.feed(Sample::default());
        assert_eq!(readings(&m), [Some(0), None]);
        m.feed(Sample {
            cpu: 98.7,
            memory: 45.3,
            used: 453,
            total: 1000,
            ..Default::default()
        });
        assert_eq!(readings(&m), [Some(99), Some(45)]);
        m.discontinued = true;
        assert_eq!(readings(&m), [None; 2]);
    }
}

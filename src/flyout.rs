//! Open from the corner nearest the pet. The same timeline runs backwards
//! on dismissal so a second click can reverse it without a position jump.
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

#[derive(Default)]
pub struct Flyout {
    start: f32,
    from: f32,
    zoom: f32,
}

impl Flyout {
    pub fn progress(&self, t: f32, open: bool, quiet: bool) -> f32 {
        if quiet {
            return if open { 1. } else { 0. };
        }
        let rate = if open { 1. / 0.235 } else { -1. / 0.175 };
        (self.from + rate * (t - self.start)).clamp(0., 1.)
    }

    pub fn reverse(&mut self, t: f32, was_open: bool, quiet: bool) {
        self.from = self.progress(t, was_open, quiet);
        self.start = t;
    }

    pub fn input(&self, x: i32, y: i32) -> (i32, i32) {
        let scale = if self.zoom > 0. { self.zoom } else { 1. };
        (
            (x as f32 / scale).floor() as i32,
            (y as f32 / scale).floor() as i32,
        )
    }

    pub fn frame(&mut self, img: &Pixmap, k: f32, left: bool) -> Option<(i32, i32, Pixmap, u8)> {
        if k >= 1. {
            self.zoom = 1.;
            return None;
        }
        let z = 1. - 0.32 * (1. - k).powi(3) + 0.038 * (std::f32::consts::PI * k).sin().powi(2);
        self.zoom = z;
        let w = (img.width() as f32 * z).round() as u32;
        let h = (img.height() as f32 * z).round() as u32;
        let mut frame = Pixmap::new(w, h)?;
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        frame.draw_pixmap(
            0,
            0,
            img.as_ref(),
            &paint,
            Transform::from_scale(z, z),
            None,
        );
        let dx = if left {
            img.width() as i32 - w as i32
        } else {
            0
        };
        let dy = img.height() as i32 - h as i32;
        Some((
            dx,
            dy,
            frame,
            (255. * (1. - (1. - k).powi(2))).round() as u8,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reversing_preserves_position_and_final_coordinates() {
        let mut f = Flyout::default();
        f.reverse(1., false, false);
        let k = f.progress(1.1, true, false);
        assert!(k > 0. && k < 1.);
        f.reverse(1.1, true, false);
        assert_eq!(f.progress(1.1, false, false), k);
        assert_eq!(f.progress(1.5, false, false), 0.);
        assert_eq!(f.progress(1.1, true, true), 1.);
        assert_eq!(f.progress(1.1, false, true), 0.);
        let img = Pixmap::new(406, 436).unwrap();
        let (dx, dy, frame, _) = f.frame(&img, 0.18, true).unwrap();
        assert_eq!(dx + frame.width() as i32, 406);
        assert_eq!(dy + frame.height() as i32, 436);
        assert!((f.input(frame.width() as i32 / 2, 0).0 - 203).abs() <= 1);
        assert!(f.frame(&img, 1., false).is_none());
        assert_eq!(f.input(111, 130), (111, 130));
    }
}

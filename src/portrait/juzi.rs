//! Coordinates are in the 860-unit portrait space. The collar is the root
//! joint. Legs hang from the hips, front paws from the shoulders, and the
//! tail bends progressively away from its fixed root behind the rump.
use super::{Frame, Pose};
use image::RgbaImage;
use tiny_skia::Pixmap;

struct Joint {
    x: f32,
    y: f32,
    angle: f32,
}
impl Joint {
    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let (s, c) = self.angle.sin_cos();
        (self.x + x * c - y * s, self.y + x * s + y * c)
    }
    fn child(&self, x: f32, y: f32, angle: f32) -> Self {
        let (x, y) = self.point(x, y);
        Self {
            x,
            y,
            angle: self.angle + angle,
        }
    }
}

pub(super) fn render(sheet: &RgbaImage, side: u32, p: Pose) -> Pixmap {
    let mut frame = Frame::new(side, sheet, 1.);
    let d = p.drag;
    let (lag_x, lag_y) = p.lag;
    let t = p.time;
    let collar = Joint {
        x: 408. + 15. * d.x,
        y: 431. + 15. * d.y + 61. * d.land - d.held * 8. - 6. * p.breath,
        angle: -0.15 * d.x - 0.075 * lag_x,
    };
    let bend = 1. - 0.17 * d.land;
    let tail = collar.child(
        91.,
        211. * bend,
        0.36 * lag_x + 0.21 * (t * 3.7).sin() + 0.24 * lag_y,
    );
    frame.grid([1124., 40., 1494., 496.], 10, 14, |_, _, u, v| {
        let tip = (1. - v).powi(2);
        tail.point(
            (u - 0.20) * 219. + (24. * lag_x + 32. * (t * 5.4 - v * 3.).sin()) * tip,
            (v - 0.825) * 265. + 44. * lag_y * tip,
        )
    });

    let flail = 0.05 + 0.25 * d.force;
    for dir in [-1., 1.] {
        let leg = collar.child(
            dir * 73.,
            211. * bend,
            -dir * (0.16 + 0.45 * d.land) - 0.55 * lag_x + flail * (7. * t).sin(),
        );
        let mut rect = [634., 548., 895., 999.];
        if dir < 0. {
            rect.swap(0, 2)
        }
        frame.grid(rect, 4, 7, |_, _, u, v| {
            leg.point(
                (u - 0.5) * 133.,
                (v - 0.17) * (213. + 15. * lag_y - 21. * d.land),
            )
        });
    }

    frame.grid([537., 62., 1000., 495.], 10, 12, |x, y, _, _| {
        let scarf = ((700. - x) / 125.).clamp(0., 1.);
        collar.point(
            (x - 785.) * 0.736 + scarf * lag_x * 39.,
            (y - 83.) * 0.74 * bend + scarf * lag_y * 32.,
        )
    });
    for dir in [-1., 1.] {
        let paw = collar.child(
            109. * dir,
            103. * bend,
            -dir * (0.26 + 0.54 * d.force) - lag_x * 0.55 + flail * (t * 9.).cos(),
        );
        let mut rect = [154., 568., 375., 976.];
        if dir < 0. {
            rect.swap(0, 2)
        }
        frame.grid(rect, 5, 8, |_, _, u, v| {
            paw.point((u - 0.5) * 116., (v - 0.21) * 208. + v * v * lag_y * 24.)
        })
    }

    let head = Joint {
        angle: 0.76 * p.tilt + 0.05 * d.sleepy,
        ..collar
    };
    let squeezed = d.force > 0.59 || d.dizzy > 0.25;
    let rect = if squeezed {
        [1026., 552., 1533., 999.]
    } else {
        [16., 43., 508., 489.]
    };
    frame.grid(rect, 56, 74, |tx, ty, u, v| {
        let x = (u - 0.5) * 530.;
        let mut y = (v - 0.865) * 449.;
        if !squeezed {
            // Draw the sleepy lid along an arc. The iris disappears first,
            // while the thick ink above it remains as a closed lash.
            let cx = if tx < 270. { 174. } else { 367. };
            let k = (tx - cx) / 67.;
            let fade = ((1.29 - k.abs()) / 0.34).clamp(0., 1.);
            let top = 246. + 34. * k * k;
            let lower = 354. - 30. * k * k;
            let shut = 315. - 19. * k * k;
            let offset = if ty < top {
                (shut - top) * ((ty - 178.) / (top - 178.).max(1.)).clamp(0., 1.)
            } else if ty > lower {
                (shut - lower) * ((394. - ty) / (394. - lower).max(1.)).clamp(0., 1.)
            } else {
                shut - ty
            };
            y += offset * fade * (1. - p.open);
        }
        head.point(x, y + d.sleepy * 18.)
    });
    frame.finish()
}

//! Only the transparent frame changes with the companion. Controls share
//! one content coordinate system and the artwork has no click actions.
mod juzi;
mod xingling;

use super::*;
const INSET: (f32, f32) = (30., 50.);

pub fn content_point((x, y): (i32, i32), scale: f32) -> (i32, i32) {
    (
        x - (INSET.0 * scale).round() as i32,
        y - (INSET.1 * scale).round() as i32,
    )
}

#[derive(Default)]
pub(super) struct Shell {
    key: Option<(Character, f32, f32)>,
    background: Option<Pixmap>,
}

impl Shell {
    pub(super) fn compose(
        &mut self,
        fonts: &Fonts,
        scale: f32,
        h: f32,
        who: Character,
        content: &Pixmap,
    ) -> Pixmap {
        let key = (who, scale, h);
        if self.key != Some(key) {
            let mut c = Canvas::new(fonts, scale, W, h);
            match who {
                Character::Xingling => xingling::draw(&mut c, scale, h),
                Character::Juzi => juzi::draw(&mut c, scale, h),
            }
            self.background = Some(c.img);
            self.key = Some(key);
        }
        let mut img = self.background.as_ref().unwrap().clone();
        let (x, y) = content_point((0, 0), scale);
        img.draw_pixmap(
            -x,
            -y,
            content.as_ref(),
            &Default::default(),
            tiny_skia::Transform::identity(),
            None,
        );
        img
    }
}

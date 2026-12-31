//! Logical-pixel drawing primitives shared by the native tool panel and portraits.
use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

pub type Ink = u32;
pub const FG: Ink = 0x20304b;
pub const MUTED: Ink = 0x60718a;
pub const PALE: Ink = 0xf0f4fc;
pub const WHITE: Ink = 0xffffff;
pub const ACCENT: Ink = 0x4f59c8;
pub const TEAL: Ink = 0x118375;
pub const LILAC: Ink = 0xe8eaff;
pub const LINE: Ink = 0xe1e7f1;

pub struct Fonts {
    regular: FontVec,
    bold: FontVec,
}

impl Fonts {
    pub fn load() -> Result<Self, String> {
        let dir = std::path::PathBuf::from(
            std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()),
        )
        .join("Fonts");
        let find = |names: &[&str]| {
            names
                .iter()
                .find_map(|s| FontVec::try_from_vec(std::fs::read(dir.join(s)).ok()?).ok())
                .ok_or_else(|| "无法加载系统字体，请安装简体中文字体。".to_owned())
        };
        Ok(Self {
            regular: find(&["msyh.ttc", "msyh.ttf", "simhei.ttf", "simsun.ttc"])?,
            bold: find(&[
                "msyhbd.ttc",
                "msyhbd.ttf",
                "msyh.ttc",
                "simhei.ttf",
                "simsun.ttc",
            ])?,
        })
    }
}
pub struct Canvas<'a> {
    pub img: Pixmap,
    fonts: &'a Fonts,
    scale: f32,
}

fn tint(rgb: Ink, a: u8) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, a)
}

impl<'a> Canvas<'a> {
    pub fn new(fonts: &'a Fonts, scale: f32, w: f32, h: f32) -> Self {
        Self {
            img: Pixmap::new((w * scale).ceil() as u32, (h * scale).ceil() as u32).unwrap(),
            fonts,
            scale,
        }
    }
    fn transform(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale)
    }
    fn fill(&mut self, p: Path, c: Ink, a: u8) {
        let mut ink = Paint::default();
        ink.set_color(tint(c, a));
        let tr = self.transform();
        self.img.fill_path(&p, &ink, FillRule::Winding, tr, None)
    }
    pub fn rect(&mut self, r: [f32; 4], radius: f32, c: Ink) {
        self.shade(r, radius, c, 255)
    }
    pub fn shade(&mut self, [x, y, w, h]: [f32; 4], r: f32, c: Ink, a: u8) {
        if w <= 0. || h <= 0. {
            return;
        }
        let r = r.min(w * 0.5).min(h * 0.5);
        let (x2, y2) = (x + w, y + h);
        let mut p = PathBuilder::new();
        p.move_to(x + r, y);
        p.line_to(x2 - r, y);
        p.quad_to(x2, y, x2, y + r);
        p.line_to(x2, y2 - r);
        p.quad_to(x2, y2, x2 - r, y2);
        p.line_to(x + r, y2);
        p.quad_to(x, y2, x, y2 - r);
        p.line_to(x, y + r);
        p.quad_to(x, y, x + r, y);
        p.close();
        if let Some(path) = p.finish() {
            self.fill(path, c, a)
        }
    }
    pub fn dot(&mut self, x: f32, y: f32, r: f32, c: Ink) {
        if let Some(p) = PathBuilder::from_circle(x, y, r) {
            self.fill(p, c, 255)
        }
    }
    pub fn stroke(&mut self, points: &[(f32, f32)], width: f32, c: Ink) {
        if points.len() < 2 {
            return;
        }
        let mut path = PathBuilder::new();
        path.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            path.line_to(x, y)
        }
        let mut paint = Paint::default();
        paint.set_color(tint(c, 255));
        let pen = Stroke {
            width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        let tr = self.transform();
        if let Some(path) = path.finish() {
            self.img.stroke_path(&path, &paint, &pen, tr, None)
        }
    }
    pub fn star(&mut self, x: f32, y: f32, r: f32, c: Ink) {
        let mut pb = PathBuilder::new();
        pb.move_to(x, y - r);
        for i in 1..10 {
            let a = i as f32 * std::f32::consts::PI / 5.;
            let r = if i % 2 == 0 { r } else { r * 0.53 };
            pb.line_to(x + a.sin() * r, y - a.cos() * r);
        }
        pb.close();
        self.fill(pb.finish().unwrap(), c, 255);
    }
    pub fn image(&mut self, x: f32, y: f32, img: &Pixmap) {
        self.img.draw_pixmap(
            (x * self.scale).round() as i32,
            (y * self.scale).round() as i32,
            img.as_ref(),
            &Default::default(),
            Transform::identity(),
            None,
        )
    }
    fn font(&self, size: f32, bold: bool) -> ab_glyph::PxScaleFont<&FontVec> {
        let f = if bold {
            &self.fonts.bold
        } else {
            &self.fonts.regular
        };
        let px = size * self.scale * f.height_unscaled() / f.units_per_em().unwrap_or(2048.);
        f.as_scaled(PxScale::from(px))
    }
    pub fn width(&self, s: &str, size: f32, bold: bool) -> f32 {
        let font = self.font(size, bold);
        s.chars()
            .map(|c| font.h_advance(font.glyph_id(c)))
            .sum::<f32>()
            / self.scale
    }
    pub fn elide(&self, s: &str, width: f32, size: f32) -> String {
        if self.width(s, size, false) <= width {
            return s.into();
        }
        let mut available = width - self.width("…", size, false);
        let mut t = String::new();
        for c in s.chars() {
            available -= self.width(&c.to_string(), size, false);
            if available < 0. {
                break;
            }
            t.push(c)
        }
        t.push('…');
        t
    }
    pub fn right(&mut self, x: f32, y: f32, text: &str, size: f32, c: Ink, bold: bool) {
        self.text(x - self.width(text, size, bold), y, text, size, c, bold);
    }
    pub fn center(&mut self, x: f32, y: f32, text: &str, size: f32, c: Ink, bold: bool) {
        self.text(
            x - self.width(text, size, bold) * 0.5,
            y,
            text,
            size,
            c,
            bold,
        );
    }
    pub fn text(&mut self, x: f32, y: f32, text: &str, size: f32, c: Ink, bold: bool) {
        let mut pos = x * self.scale;
        let font = self.font(size, bold);
        let baseline = (y * self.scale + (font.ascent() + font.descent()) * 0.5).round();
        let glyphs: Vec<_> = text
            .chars()
            .map(|ch| {
                let id = font.glyph_id(ch);
                let g = id.with_scale_and_position(font.scale(), point(pos, baseline));
                pos += font.h_advance(id);
                g
            })
            .collect();
        let f = if bold {
            &self.fonts.bold
        } else {
            &self.fonts.regular
        };
        let (w, h) = (self.img.width() as i32, self.img.height() as i32);
        let buf = self.img.data_mut();
        let rgb = [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255];
        for glyph in glyphs {
            let Some(outline) = f.outline_glyph(glyph) else {
                continue;
            };
            let min = outline.px_bounds().min;
            outline.draw(|x, y, a| {
                let x = x as i32 + min.x as i32;
                let y = y as i32 + min.y as i32;
                if x < 0 || y < 0 || x >= w || y >= h {
                    return;
                }
                let off = ((x + y * w) * 4) as usize;
                for k in 0..4 {
                    let value = buf[off + k] as f32;
                    buf[off + k] = (value + a * (rgb[k] as f32 - value) + 0.5) as u8;
                }
            })
        }
    }
}

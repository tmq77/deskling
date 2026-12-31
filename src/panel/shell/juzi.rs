//! Juzi's tabby markings and scarf frame the panel. Only the sides stretch
//! with the sensor list, keeping the ears and feet at their natural size.
use crate::paint::{Canvas, Ink};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, Point, Rect, SpreadMode, Stroke, Transform,
};

const BROWN: Ink = 0x803e24;
const CREAM: Ink = 0xfffaef;
const JADE: Ink = 0x066168;

fn curve(x: f32, y: f32, draw: impl FnOnce(&mut PathBuilder)) -> Path {
    let mut p = PathBuilder::new();
    p.move_to(x, y);
    draw(&mut p);
    p.finish().unwrap()
}

fn oval(x: f32, y: f32, rx: f32, ry: f32) -> Path {
    PathBuilder::from_oval(Rect::from_xywh(x - rx, y - ry, rx * 2., ry * 2.).unwrap()).unwrap()
}

fn color(n: Ink, a: u8) -> Color {
    Color::from_rgba8((n >> 16) as u8, (n >> 8) as u8, n as u8, a)
}

struct Brush<'a> {
    img: &'a mut Pixmap,
    tr: Transform,
}

impl Brush<'_> {
    fn line(&mut self, path: &Path, width: f32, ink: Ink, alpha: u8) {
        let mut paint = Paint::default();
        paint.set_color(color(ink, alpha));
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        self.img.stroke_path(path, &paint, &stroke, self.tr, None);
    }

    fn fill(&mut self, path: &Path, top: Ink, bottom: Ink) {
        let mut paint = Paint::default();
        if top == bottom {
            paint.set_color(color(top, 255));
        } else {
            let b = path.bounds();
            paint.shader = LinearGradient::new(
                Point::from_xy(0., b.top()),
                Point::from_xy(0., b.bottom()),
                vec![
                    GradientStop::new(0., color(top, 255)),
                    GradientStop::new(1., color(bottom, 255)),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap();
        }
        self.img
            .fill_path(path, &paint, FillRule::Winding, self.tr, None);
    }

    fn shadow(&mut self, path: &Path) {
        let original = self.tr;
        self.tr = original.pre_translate(0., 2.);
        self.line(path, 10., 0x391920, 15);
        self.line(path, 6., 0x391920, 30);
        self.tr = original;
    }
}

pub(super) fn draw(c: &mut Canvas, scale: f32, h: f32) {
    let mut b = Brush {
        img: &mut c.img,
        tr: Transform::from_scale(scale, scale),
    };
    let cheek = 0.55 * h;
    let head = curve(132., 39., |p| {
        p.cubic_to(102., 20., 65., 7., 44., 7.);
        p.cubic_to(22., 7., 15., 78., 34., 129.);
        p.cubic_to(21., 162., 31., cheek - 48., 13., cheek - 28.);
        p.quad_to(10., cheek - 24., 22., cheek - 21.);
        p.quad_to(21., cheek - 13., 10., cheek - 6.);
        p.quad_to(14., cheek + 4., 27., cheek + 8.);
        p.cubic_to(9., cheek + 66., 14., h - 91., 38., h - 56.);
        p.cubic_to(71., h - 11., 395., h - 11., 428., h - 56.);
        p.cubic_to(452., h - 91., 457., cheek + 66., 439., cheek + 8.);
        p.quad_to(452., cheek + 4., 456., cheek - 6.);
        p.quad_to(445., cheek - 13., 444., cheek - 21.);
        p.quad_to(456., cheek - 24., 453., cheek - 28.);
        p.cubic_to(435., cheek - 48., 445., 162., 432., 129.);
        p.cubic_to(451., 78., 444., 7., 422., 7.);
        p.cubic_to(401., 7., 364., 20., 334., 39.);
        p.cubic_to(276., 16., 190., 16., 132., 39.);
        p.close();
    });
    b.shadow(&head);
    b.fill(&head, 0xffb440, 0xffdb91);

    // Reflect only the paired details. The large filled contours are joined
    // paths so the centre has no transparent seam on fractional DPI scales.
    let pair = [
        b.tr,
        Transform::from_row(-scale, 0., 0., scale, 466. * scale, 0.),
    ];
    for tr in pair {
        b.tr = tr;
        ear(&mut b);
        markings(&mut b, cheek);
    }
    b.tr = pair[0];
    b.line(&head, 3., BROWN, 255);
    let fur = curve(39., 87., |p| {
        p.cubic_to(39., 31., 130., 77., 203., 55.);
        p.cubic_to(217., 51., 221., 42., 233., 42.);
        p.cubic_to(245., 42., 249., 51., 263., 55.);
        p.cubic_to(336., 77., 427., 31., 427., 87.);
        p.cubic_to(421., 140., 419., cheek - 66., 436., cheek - 14.);
        p.cubic_to(423., cheek + 37., 466., h - 104., 419., h - 50.);
        p.cubic_to(394., h - 21., 72., h - 21., 47., h - 50.);
        p.cubic_to(0., h - 104., 43., cheek + 37., 30., cheek - 14.);
        p.cubic_to(47., cheek - 66., 45., 140., 39., 87.);
        p.close();
    });
    b.fill(&fur, 0xfff8e8, 0xfffcf6);
    b.line(&fur, 2., 0xffffff, 168);
    face(&mut b);
    scarf(&mut b, h);
    for tr in pair {
        b.tr = tr;
        whiskers(&mut b, cheek);
        paw(&mut b, h);
    }
}

fn ear(b: &mut Brush) {
    let pink = curve(36., 108., |p| {
        p.cubic_to(26., 75., 31., 23., 44., 17.);
        p.cubic_to(56., 13., 91., 36., 104., 51.);
        p.quad_to(55., 58., 36., 108.);
        p.close();
    });
    b.fill(&pink, 0xe56757, 0xffceac);
    b.line(&pink, 1.7, 0xad552e, 255);
    let tufts = curve(42., 85., |p| {
        p.quad_to(35., 68., 49., 69.);
        p.quad_to(34., 48., 55., 54.);
        p.quad_to(49., 35., 75., 56.);
        p.quad_to(67., 67., 42., 85.);
        p.close();
    });
    b.fill(&tufts, 0xfff6dd, 0xffce92);
    b.line(&tufts, 1.4, 0xc6663e, 220);
    let light = curve(50., 11., |p| p.quad_to(78., 16., 107., 31.));
    b.line(&light, 2.5, 0xffefb2, 222);
}

fn markings(b: &mut Brush, cheek: f32) {
    let stripe = curve(189., 26., |p| {
        p.quad_to(194., 44., 204., 42.);
        p.quad_to(209., 41., 204., 24.);
        p.close();
    });
    b.fill(&stripe, 0xcf5d23, 0xec8634);
    for (x, y, width) in [(31., 148., 14.), (28., 185., 16.), (24., cheek - 60., 19.)] {
        let band = curve(x, y, |p| {
            p.quad_to(x + width, y + 3., x + width, y + 19.);
            p.quad_to(x + 7., y + 11., x - 1., y + 12.);
            p.close();
        });
        b.fill(&band, 0xe47a29, 0xf29a43);
    }
    let eye = curve(174., 52., |p| p.quad_to(184., 40., 195., 52.));
    b.line(&eye, 3.5, 0x65331e, 255);
    b.fill(&oval(163., 54., 10., 4.), 0xff8765, 0xffac74);
    for x in [160., 165.] {
        b.line(
            &curve(x, 52., |p| p.line_to(x - 1.5, 55.)),
            1.5,
            0xffdfaf,
            255,
        );
    }
}

fn face(b: &mut Brush) {
    let stripe = curve(224., 24., |p| {
        p.cubic_to(227., 45., 239., 45., 242., 24.);
        p.close();
    });
    b.fill(&stripe, 0xcb5820, 0xec8634);
    let smile = curve(221., 55., |p| {
        p.quad_to(226., 62., 233., 54.);
        p.quad_to(240., 62., 245., 55.);
    });
    b.line(&smile, 2.2, 0x683621, 255);
    let nose = curve(228., 49., |p| {
        p.quad_to(233., 47., 238., 49.);
        p.quad_to(233., 58., 228., 49.);
    });
    b.fill(&nose, 0xff9378, 0xd66958);
}

fn whiskers(b: &mut Brush, y: f32) {
    for (i, slope) in [(-7., -11.), (0., -1.), (7., 11.)] {
        let w = curve(43., y + i, |p| {
            p.quad_to(23., y + i + slope, 4., y + i + slope)
        });
        b.line(&w, 4.2, 0xffecbf, 210);
        b.line(&w, 2., BROWN, 245);
    }
}

fn scarf(b: &mut Brush, h: f32) {
    let band = curve(68., h - 49., |p| {
        p.cubic_to(161., h - 39., 305., h - 39., 398., h - 49.);
        p.line_to(379., h - 22.);
        p.cubic_to(306., h - 8., 160., h - 8., 87., h - 22.);
        p.close();
    });
    b.shadow(&band);
    b.fill(&band, 0x59e8d5, 0x049096);
    b.line(&band, 2.2, JADE, 255);
    let fold = curve(95., h - 32., |p| {
        p.quad_to(140., h - 22., 215., h - 26.);
        p.move_to(251., h - 26.);
        p.quad_to(318., h - 22., 371., h - 32.);
    });
    b.line(&fold, 2., JADE, 115);

    let y = h - 27.;
    let bell = oval(233., y, 18., 18.);
    b.shadow(&bell);
    b.fill(&bell, 0xfff99a, 0xff9813);
    b.line(&bell, 2.2, BROWN, 255);
    let flare = curve(233., y - 17., |p| {
        p.quad_to(235., y - 2., 250., y);
        p.quad_to(235., y + 2., 233., y + 17.);
        p.quad_to(231., y + 2., 216., y);
        p.quad_to(231., y - 2., 233., y - 17.);
    });
    b.fill(&flare, 0xfffbd2, 0xffef83);
    b.line(&flare, 1.3, 0xd0760f, 225);
    b.fill(&oval(225., y - 8., 2.8, 2.6), 0xffffff, 0xfffacc);
}

fn paw(b: &mut Brush, h: f32) {
    let pad = curve(42., h - 30., |p| {
        p.cubic_to(47., h - 61., 105., h - 60., 111., h - 29.);
        p.cubic_to(116., h - 11., 99., h - 6., 89., h - 10.);
        p.quad_to(77., h - 4., 64., h - 10.);
        p.cubic_to(49., h - 7., 39., h - 15., 42., h - 30.);
        p.close();
    });
    b.shadow(&pad);
    b.fill(&pad, 0xffbc5b, 0xffe1a9);
    let toes = curve(44., h - 23., |p| {
        p.cubic_to(47., h - 41., 61., h - 41., 67., h - 39.);
        p.quad_to(75., h - 48., 91., h - 40.);
        p.quad_to(108., h - 41., 110., h - 23.);
        p.quad_to(111., h - 6., 89., h - 10.);
        p.quad_to(77., h - 4., 64., h - 10.);
        p.quad_to(44., h - 7., 44., h - 23.);
        p.close();
    });
    b.fill(&toes, CREAM, 0xffe7ce);
    b.line(&pad, 2.3, BROWN, 255);
    for (x, offset) in [(64., -3.), (89., 3.)] {
        let split = curve(x, h - 10., |p| {
            p.quad_to(x + offset, h - 15., x + offset, h - 23.)
        });
        b.line(&split, 1.9, 0xaf673d, 255);
    }
}

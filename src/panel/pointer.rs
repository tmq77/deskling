use super::{Action, Panel, Tab};
use crate::paint::{ACCENT, Canvas, WHITE};
use tiny_skia::{
    Color, FillRule, GradientStop, Paint, PathBuilder, Point, RadialGradient, SpreadMode, Transform,
};

pub(super) const TABS: [(Tab, &str, f32, f32); 3] = [
    (Tab::Monitor, "系统监控", 24., 105.),
    (Tab::Clean, "开发清理", 131., 108.),
    (Tab::Looks, "形象", 241., 94.),
];
type Hit = ([f32; 4], Action);
const RIPPLE_SECONDS: f32 = 0.38;

struct Ripple {
    origin: (f32, f32),
    start: f32,
}

#[derive(Default)]
pub(super) struct Pointer {
    pub(super) pos: Option<(f32, f32)>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    ripple: Option<Ripple>,
    quiet: bool,
    since: f32,
    time: f32,
    from: Option<(Tab, f32)>,
    pub(super) inspectable: Vec<[f32; 4]>,
    pending: bool,
    painted: f32,
}

fn smooth(x: f32) -> f32 {
    let k = x.clamp(0., 1.);
    k * k * (3. - 2. * k)
}

pub(super) fn corner(action: Action) -> f32 {
    match action {
        Action::Character(_) => 86.,
        Action::Play(_) => 43.,
        Action::Close => 21.,
        Action::Tab(_) | Action::Size(_) => 16.5,
        Action::Metric(1 | 5) => 13.,
        _ => 10.,
    }
}

impl Pointer {
    pub(super) fn prepare(&mut self, quiet: bool) {
        self.quiet = quiet;
        if quiet {
            self.from = None;
            self.ripple = None;
        } else if self
            .ripple
            .as_ref()
            .is_some_and(|r| self.time >= r.start + RIPPLE_SECONDS)
        {
            self.ripple = None;
        }
    }
    fn lit(&self) -> bool {
        !self.quiet
            && self.hover.is_some_and(|(_, action)| match action {
                Action::Metric(i) => matches!(i, 1 | 5),
                Action::Quiet | Action::Detail(Some(_)) | Action::Check(_) => false,
                _ => true,
            })
    }
    pub(super) fn hot(&self, action: Action) -> bool {
        self.hover.is_some_and(|(_, a)| a == action)
    }
    pub(super) fn lift(&self, a: Action) -> f32 {
        if !self.hot(a) || self.quiet {
            return 0.;
        }
        if self.pressed.is_some() {
            return -0.45;
        }
        smooth((self.time - self.since) / 0.145)
    }
    pub(super) fn phase(&self) -> f32 {
        ((self.time - self.since) / 0.66).clamp(0., 1.)
    }
    pub(super) fn draw_tabs(&self, c: &mut Canvas, tab: Tab, rail: u32) {
        c.rect([21., 19., 317., 39.], 19.5, rail);
        let bounds = |tab| {
            let &(_, _, x, w) = TABS.iter().find(|row| row.0 == tab).unwrap();
            (x, w)
        };
        let (mut x, mut w) = bounds(tab);
        if let Some((from, t)) = self.from {
            let k = 1. - smooth((self.time - t) / 0.18);
            let (a, b) = bounds(from);
            x += (a - x) * k;
            w += (b - w) * k;
        }
        c.shade([x, 23., w, 33.], 16.5, 0x284560, 25);
        c.rect([x, 22., w, 33.], 16.5, WHITE);
    }
    // Fill just the hovered rounded rectangle before its label is drawn. Both
    // gradients live in logical pixels and need no full-panel clipping mask.
    pub(super) fn light(&self, c: &mut Canvas, area: [f32; 4], action: Action, scale: f32) {
        if self.hover != Some((area, action)) || !self.lit() {
            return;
        }
        let Some(pos) = self.pos else { return };
        let [x, y, w, h] = area;
        let radius = corner(action);
        let (right, bottom) = (x + w, y + h);
        let mut path = PathBuilder::new();
        path.move_to(x + radius, y);
        path.line_to(right - radius, y);
        path.quad_to(right, y, right, y + radius);
        path.line_to(right, bottom - radius);
        path.quad_to(right, bottom, right - radius, bottom);
        path.line_to(x + radius, bottom);
        path.quad_to(x, bottom, x, bottom - radius);
        path.line_to(x, y + radius);
        path.quad_to(x, y, x + radius, y);
        path.close();
        let Some(path) = path.finish() else { return };
        let mut glow = |(cx, cy), r, stops| {
            let center = Point::from_xy(cx, cy);
            if let Some(shader) = RadialGradient::new(
                center,
                center,
                r,
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                let paint = Paint {
                    shader,
                    ..Default::default()
                };
                c.img.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::from_scale(scale, scale),
                    None,
                );
            }
        };
        let stop = |at, r, g, b, a| GradientStop::new(at, Color::from_rgba8(r, g, b, a));
        glow(
            pos,
            28. + 0.42 * w.min(h),
            vec![
                stop(0., 255, 255, 255, 78),
                stop(0.45, 104, 209, 255, 45),
                stop(1., 126, 136, 255, 0),
            ],
        );
        if let Some(ripple) = &self.ripple {
            let (px, py) = ripple.origin;
            let extent = (px - x).max(right - px).hypot((py - y).max(bottom - py));
            let t = ((self.time - ripple.start) / RIPPLE_SECONDS).clamp(0., 1.);
            let fade = |a: f32| (a * (1. - smooth(t))) as u8;
            let reach = 6. + extent * (1. - (1. - t).powi(2));
            glow(
                ripple.origin,
                reach,
                vec![
                    stop(0., 172, 155, 255, fade(48.)),
                    stop(0.68, 117, 132, 250, fade(29.)),
                    stop(0.86, 110, 116, 255, fade(92.)),
                    stop(0.92, 86, 226, 247, fade(106.)),
                    stop(1., 147, 224, 255, 0),
                ],
            );
        }
    }
    pub(super) fn highlight(&mut self, c: &mut Canvas, hits: &[Hit]) {
        self.painted = self.time;
        self.pending = false;
        if let Some((area, a)) = self.hover {
            if !hits.contains(&(area, a)) {
                self.hover = None;
                self.pressed = None;
                self.ripple = None;
                return;
            }
            let opacity = if self.pressed == self.hover {
                52
            } else {
                (9. + 14. * self.lift(a).max(0.)) as u8
            };
            c.shade(area, corner(a), ACCENT, opacity);
        }
    }
}

impl Panel {
    pub fn reset(&mut self) {
        self.pointer = Pointer::default();
        self.preview_remaining = 0.;
        self.hits.clear();
        self.thumbnails.clear();
    }
    pub fn slide(&mut self, old: Tab, t: f32) {
        self.pointer.ripple = None;
        self.pointer.from = (!self.pointer.quiet).then_some((old, t));
    }
    pub fn pointed(&self) -> bool {
        self.pointer.hover.is_some()
    }
    // Request frames only during a short response, or while inspecting a
    // chart or sensor. A stationary pointer must never keep the panel repainting.
    pub fn tick(&mut self, t: f32, preview_remaining: f32) -> bool {
        let p = &mut self.pointer;
        self.preview_remaining = preview_remaining.clamp(0., super::PREVIEW_SECONDS);
        p.time = t;
        let duration = match p.hover {
            Some((_, Action::Character(_) | Action::Play(_))) => 0.66,
            Some(_) => 0.145,
            None => 0.,
        };
        let animate = !p.quiet
            && (p.hover.is_some() && p.painted < p.since + duration
                || p.from.is_some_and(|(_, start)| p.painted < start + 0.18)
                || p.ripple.is_some());
        if p.from.is_some_and(|(_, start)| t >= start + 0.18) {
            p.from = None
        }
        (animate || p.pending) && t - p.painted >= 0.023
            || self.preview_remaining > 0. && t - p.painted >= 0.08
    }
    pub fn point(&mut self, x: i32, y: i32, t: f32) -> bool {
        if self.scale <= 0. {
            return false;
        }
        let hit = self.target(x, y);
        let p = &mut self.pointer;
        let pos = (x as f32 / self.scale, y as f32 / self.scale);
        if p.pos != Some(pos) {
            let inside = |(x, y): (f32, f32)| {
                p.inspectable
                    .iter()
                    .any(|&[a, b, w, h]| x >= a && x <= a + w && y >= b && y <= b + h)
            };
            p.pending |= inside(pos) || p.pos.is_some_and(inside) || p.lit();
            p.pos = Some(pos);
        }
        if p.hover == hit {
            return false;
        }
        p.ripple = None;
        p.hover = hit;
        p.since = t;
        true
    }
    pub fn down(&mut self, x: i32, y: i32, t: f32) {
        self.point(x, y, t);
        let p = &mut self.pointer;
        p.pressed = p.hover;
        if p.lit() {
            p.ripple = p.pos.map(|origin| Ripple { origin, start: t });
        }
    }
    pub fn up(&mut self, x: i32, y: i32, t: f32) -> Option<Action> {
        self.point(x, y, t);
        // Require the same control AND rectangle. A menu switch or a reflow
        // between press and release must not activate a newly exposed button.
        let down = self.pointer.pressed.take()?;
        if matches!(
            down.1,
            Action::Page(_) | Action::ShowMoves(_) | Action::Detail(_)
        ) {
            self.pointer.ripple = None;
        }
        (self.pointer.hover == Some(down)).then_some(down.1)
    }
    pub fn leave(&mut self, cancel: bool) {
        self.pointer.pos = None;
        self.pointer.hover = None;
        self.pointer.ripple = None;
        self.pointer.pending = false;
        if cancel {
            self.pointer.pressed = None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::Fonts;

    const BUTTON: Hit = ([20., 20., 100., 40.], Action::Size(1));

    #[test]
    fn reflection_tracks_pointer_but_ripple_keeps_press_origin_at_scaled_dpi() {
        let fonts = Fonts::load().unwrap();
        let mut panel = Panel {
            scale: 1.5,
            hits: vec![BUTTON],
            ..Default::default()
        };
        let render = |p: &mut Panel| {
            p.pointer.prepare(false);
            let mut c = Canvas::new(&fonts, p.scale, 140., 80.);
            p.pointer.light(&mut c, BUTTON.0, BUTTON.1, p.scale);
            p.pointer.highlight(&mut c, &p.hits);
            c.img
        };
        panel.point(150, 60, 0.);
        assert!(panel.tick(0.2, 0.));
        let hover = render(&mut panel);
        assert!(!panel.tick(0.3, 0.));
        panel.down(48, 60, 0.31);
        assert_eq!(panel.up(150, 60, 0.31), Some(BUTTON.1));
        assert!(panel.tick(0.31, 0.));
        let start = render(&mut panel);
        assert_ne!(start.pixel(48, 60), hover.pixel(48, 60));
        assert_eq!(start.pixel(115, 60), hover.pixel(115, 60));
        assert!(panel.tick(0.43, 0.));
        let spread = render(&mut panel);
        assert_ne!(spread.pixel(115, 60), hover.pixel(115, 60));
        for (x, y) in [(29, 60), (30, 30), (180, 60), (100, 90)] {
            assert_eq!(spread.pixel(x, y).unwrap().alpha(), 0);
        }
        assert!(panel.tick(0.72, 0.));
        assert_eq!(render(&mut panel).data(), hover.data());
        assert!(!panel.point(150, 60, 0.8));
        assert!(!panel.tick(0.8, 0.));
        assert!(!panel.point(48, 60, 0.9));
        assert!(panel.tick(0.9, 0.));
        assert_ne!(render(&mut panel).pixel(48, 60), hover.pixel(48, 60));
        assert!(!panel.tick(1., 0.));
    }

    #[test]
    fn ripple_cancels_across_controls_and_pages_and_quiet_mode_keeps_clicks() {
        let mut panel = Panel {
            scale: 1.,
            hits: vec![BUTTON, ([130., 20., 100., 40.], Action::Metric(0))],
            ..Default::default()
        };
        panel.down(40, 40, 0.);
        assert!(panel.pointer.ripple.is_some());
        panel.point(140, 40, 0.01);
        assert!(panel.pointer.ripple.is_none());
        assert_eq!(panel.up(140, 40, 0.02), None);
        panel.down(140, 40, 0.03);
        assert!(panel.pointer.ripple.is_none());
        panel.down(40, 40, 0.04);
        panel.slide(Tab::Clean, 0.05);
        assert!(panel.pointer.ripple.is_none());
        panel.down(40, 40, 0.06);
        panel.leave(true);
        assert!(panel.pointer.ripple.is_none());
        panel.pointer.prepare(true);
        panel.down(40, 40, 0.07);
        panel.point(60, 40, 0.08);
        assert_eq!(panel.up(60, 40, 0.09), Some(BUTTON.1));
        assert!(panel.pointer.ripple.is_none());
        assert!(!panel.tick(0.1, 0.));
    }
}

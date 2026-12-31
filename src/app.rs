use crate::{
    drag::{Reaction, Response},
    host::{self, Event, Host},
    idle::{Act, Idle},
    metrics,
    motion::{Motion, Pose},
    paint::{ACCENT, Canvas, Fonts, WHITE},
    panel::{self, Action, Panel},
    portrait::{Character, Portrait, Scene},
    sensors,
    state::{Load, Model, SIZES, Settings, Tab},
};
use std::{
    sync::mpsc::{Receiver, TryRecvError},
    time::Instant,
};
use tiny_skia::Pixmap;
use windows_sys::{
    Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    core::w,
};

pub fn run() -> Result<(), String> {
    let mut app = App::new()?;
    host::run(move |host, events| app.tick(host, events))
}

type Point = (i32, i32);

fn activity(load: Load, act: Act, seconds: f32) -> Scene {
    if act != Act::Calm
        && (!matches!(act, Act::Look | Act::Tilt | Act::Wink)
            || seconds >= 30.
            || matches!(load, Load::Normal | Load::Low))
    {
        return Scene::Idle(act);
    }
    if seconds >= 30. {
        return Scene::Normal;
    }
    match load {
        Load::Cpu => Scene::Busy,
        Load::Memory => Scene::Memory,
        Load::Gpu => Scene::Gaming,
        Load::Low | Load::Normal => Scene::Normal,
    }
}

// Interpolate premultiplied pixels, including alpha. Retain an extra frame
// only during the short transition between two different illustrations.
#[derive(Default)]
struct Transition {
    last: Option<Pixmap>,
    from: Option<Pixmap>,
    start: f32,
}
impl Transition {
    fn active(&self, t: f32) -> bool {
        self.from.is_some() && t - self.start < 0.18
    }
    fn frame(&mut self, mut next: Pixmap, t: f32, changed: bool) -> &Pixmap {
        if changed {
            self.from = self.last.take();
            self.start = t;
        }
        if self.active(t)
            && let Some(src) = &self.from
            && src.width() == next.width()
        {
            let k = ((t - self.start) / 0.18).clamp(0., 1.);
            let f = (k * k * (3. - 2. * k) * 255.) as u16;
            for (a, &b) in next.data_mut().iter_mut().zip(src.data()) {
                *a = ((*a as u16 * f + b as u16 * (255 - f) + 127) / 255) as u8;
            }
        } else {
            self.from = None
        }
        self.last.insert(next)
    }
}

struct Drag {
    start: Point,
    origin: Point,
    moved: bool,
}

// Keep the desktop anchor literal. All lag and rebound happen inside the
// character, so dropping one always saves the point chosen by the user.
#[derive(Default)]
struct Pickup {
    pointer: Option<Drag>,
    reaction: Reaction,
    tidy_until: f32,
}
impl Pickup {
    fn start(&mut self, t: f32, start: Point, origin: Point, scene: Scene) {
        // Moving the mouse to reach a sleeping pet may already have woken it.
        let sleepy = matches!(scene, Scene::Idle(Act::Sleep | Act::Wake));
        self.reaction.press(t, start, sleepy);
        self.pointer = Some(Drag {
            start,
            origin,
            moved: false,
        });
        self.tidy_until = 0.;
    }
    fn track(&mut self, t: f32, xy: Point, scale: f32) -> Option<Point> {
        let p = self.pointer.as_mut()?.update(xy, scale)?;
        self.reaction.sample(t, xy, scale);
        Some(p)
    }
    fn finish(&mut self, t: f32) -> Option<bool> {
        let moved = self.pointer.take()?.moved;
        self.reaction.release(t, moved);
        if moved {
            self.tidy_until = t + 2.3;
        }
        Some(moved)
    }
    fn scene(&mut self, t: f32, normal: Scene, model: &Model) -> (Scene, Response) {
        let response = self.reaction.update(t);
        // A very short tap must not flash the hanging cat before a panel click.
        let tap = self.pointer.as_ref().is_some_and(|d| !d.moved) && response.held < 0.55;
        if response.active() && !tap {
            (Scene::Carried, response)
        } else if t < self.tidy_until
            && model.settings.who == Character::Xingling
            && !model.settings.quiet
            && model.playing.is_none()
            && !model.clean.busy()
        {
            (Scene::Idle(Act::Hair), Response::default())
        } else {
            (normal, Response::default())
        }
    }
}
impl Drag {
    fn update(&mut self, screen: Point, scale: f32) -> Option<Point> {
        let dx = screen.0 - self.start.0;
        let dy = screen.1 - self.start.1;
        self.moved |= dx.abs().max(dy.abs()) >= (4. * scale) as i32;
        self.moved
            .then_some((self.origin.0 + dx, self.origin.1 + dy))
    }
}

struct App {
    fonts: Fonts,
    portrait: Portrait,
    motion: Motion,
    model: Model,
    panel: Panel,
    feed: Receiver<metrics::Sample>,
    sensors: Receiver<Vec<sensors::Temperature>>,
    sensor_time: f32,
    idle: Idle,
    preview_until: f32,
    transition: Transition,
    start: Instant,
    last_frame: f32,
    last_move: f32,
    success_until: f32,
    cursor: Point,
    pickup: Pickup,
    visible: bool,
    dirty: bool,
    move_panel: bool,
    refresh_pet: bool,
    panel_img: Option<Pixmap>,
    dpi: f32,
    last_scene: Scene,
}

fn home([_, _, r, b]: [i32; 4], size: i32) -> Point {
    (r - size / 2 - 22, b - 4)
}
fn fit((x, y): Point, [l, t, r, b]: [i32; 4], size: i32) -> Point {
    (
        x.clamp(l + size / 2, (r - size + size / 2).max(l + size / 2)),
        y.clamp(t + size, b.max(t + size)),
    )
}

fn panel_pos((x, y): Point, area: [i32; 4], side: i32, w: i32, h: i32) -> Point {
    let [l, t, r, b] = area;
    let left = x - side / 2 - w;
    let right = x + side / 2;
    let px = if left >= l && (right + w > r || x > l + (r - l) / 2) {
        left
    } else {
        right
    };
    (
        px.clamp(l, (r - w).max(l)),
        (y - h + 4).clamp(t, (b - h).max(t)),
    )
}

impl App {
    fn new() -> Result<Self, String> {
        let model = Model {
            settings: Settings::load(),
            ..Default::default()
        };
        let fonts = Fonts::load()?;
        let portrait = Portrait::load();
        Ok(Self {
            fonts,
            portrait,
            model,
            motion: Motion::default(),
            panel: Panel::default(),
            feed: metrics::start(),
            sensors: sensors::start(),
            sensor_time: 0.,
            idle: Idle::default(),
            preview_until: 0.,
            transition: Transition::default(),
            start: Instant::now(),
            last_frame: -1.,
            last_move: 0.,
            success_until: 0.,
            cursor: (0, 0),
            pickup: Pickup::default(),
            visible: false,
            dirty: true,
            move_panel: true,
            refresh_pet: true,
            panel_img: None,
            dpi: 0.,
            last_scene: Scene::Normal,
        })
    }
    fn save(&mut self) {
        self.model.save_failed = self.model.settings.save().is_err()
    }
    fn toggle(&mut self, host: &mut Host) {
        self.visible = !self.visible;
        if self.visible {
            self.dirty = true
        } else {
            host.hide_panel();
            self.model.moves = false;
            self.model.playing = None;
            self.panel_img = None
        }
    }
    fn act(&mut self, host: &mut Host, action: Action, t: f32) {
        self.dirty = true;
        let s = &mut self.model.settings;
        let clean = &mut self.model.clean;
        match action {
            Action::Tab(tab) => {
                self.model.tab = tab;
                self.model.moves = false;
                self.model.playing = None;
            }
            Action::Close => self.toggle(host),
            Action::Metric(i) => {
                self.model.monitor.temperature_page = None;
                self.model.monitor.metric = i;
            }
            Action::Temperatures(page) => self.model.monitor.temperature_page = page,
            Action::NextGpu => self.model.monitor.next_adapter(),
            Action::ShowMoves(show) => {
                self.model.moves = show;
                self.model.playing = None;
            }
            Action::Play(scene) => {
                self.pickup.tidy_until = 0.;
                self.model.playing = Some(scene);
                self.preview_until = t + 5.;
            }
            Action::Character(who) => {
                self.model.playing = None;
                self.pickup = Pickup::default();
                self.transition = Transition::default();
                s.who = who;
                self.refresh_pet = true;
                self.save();
                self.success_until = t + 1.4;
            }
            Action::Size(i) => {
                s.size = i;
                self.refresh_pet = true;
                self.save();
            }
            Action::Quiet => {
                s.quiet = !s.quiet;
                self.refresh_pet = true;
                self.save();
            }
            Action::Pick => {
                if let Some(dir) = host.folder() {
                    clean.scan(dir)
                }
            }
            Action::Rescan => {
                if let Some(dir) = clean.root.clone() {
                    clean.scan(dir)
                }
            }
            Action::Check(i) => {
                if let Some(on) = clean.checked.get_mut(i) {
                    *on = !*on;
                }
                clean.detail = None;
            }
            Action::Detail(i) => clean.detail = i,
            Action::Page(d) => clean.page(d),
            Action::Cancel => clean.cancel(),
            Action::Bin => unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    w!("open"),
                    w!("shell:RecycleBinFolder"),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                );
            },
            Action::Review => {
                let total = clean.selected().count();
                if total == 0 {
                    return;
                }
                let bytes = panel::bytes(clean.selected().map(|c| c.bytes).sum());
                let mut msg =
                    format!("将选中的 {total} 个缓存文件（{bytes}）移入 Windows 回收站？\n");
                for item in clean.selected().take(5) {
                    msg.push_str(&format!("\n{}", item.path.display()))
                }
                if total > 5 {
                    msg.push_str(&format!("\n另有 {} 项，请返回列表核对。", total - 5));
                }
                msg.push_str(
                    "\n\n会跳过被占用、已变更或不可回收的文件。\n移入回收站不会立即释放磁盘空间。",
                );
                if host.confirm(&msg) {
                    clean.confirmed()
                }
            }
        }
    }

    fn respond(&mut self, host: &mut Host, events: Vec<Event>, t: f32, scale: f32) {
        for event in events {
            match event {
                Event::Down(x, y) => {
                    self.pickup.start(
                        t,
                        (x, y),
                        self.model.settings.anchor.unwrap(),
                        self.last_scene,
                    );
                }
                Event::Drag(x, y) => {
                    if let Some(p) = self.pickup.track(t, (x, y), scale) {
                        self.model.settings.anchor = Some(p);
                    }
                }
                Event::Up(..) | Event::LostCapture => {
                    if let Event::Up(x, y) = event
                        && let Some(p) = self.pickup.track(t, (x, y), scale)
                    {
                        self.model.settings.anchor = Some(p);
                    }
                    match self.pickup.finish(t) {
                        Some(true) => {
                            self.dirty |= self.model.playing.take().is_some();
                            self.refresh_pet = true;
                            self.move_panel = true;
                        }
                        Some(false) if matches!(event, Event::Up(..)) => {
                            self.toggle(host);
                            self.motion.blink(t);
                        }
                        _ => {}
                    }
                }
                Event::Panel(x, y) => {
                    if self.visible
                        && let Some(act) = self.panel.click(x, y)
                    {
                        self.act(host, act, t)
                    }
                }
                Event::Wheel(d) => {
                    if self.visible
                        && self.model.tab == Tab::Clean
                        && self.model.clean.detail.is_none()
                    {
                        self.act(host, Action::Page(-d), t)
                    }
                }
                Event::Toggle => self.toggle(host),
                Event::Home => {
                    let size = (SIZES[self.model.settings.size] as f32 * scale) as i32;
                    self.model.settings.anchor = Some(home(host.work_area(0, 0), size));
                    self.refresh_pet = true;
                    self.move_panel = true;
                    self.save();
                }
                Event::Switch => {
                    self.act(host, Action::Character(self.model.settings.who.other()), t)
                }
                Event::Quit => {
                    self.model.clean.cancel();
                    host.quit();
                }
            }
        }
    }

    fn poll(&mut self, t: f32) {
        if let Ok(temps) = self.sensors.try_recv() {
            self.sensor_time = t;
            self.model.monitor.set_temperatures(temps);
            self.dirty |= self.model.tab == Tab::Monitor;
        } else if t - self.sensor_time > 18. && !self.model.monitor.temperatures.is_empty() {
            self.model.monitor.set_temperatures(Vec::new());
            self.dirty |= self.model.tab == Tab::Monitor;
        }
        if t >= self.preview_until && self.model.playing.take().is_some() {
            self.dirty = true;
        }
        if !self.model.monitor.discontinued {
            match self.feed.try_recv() {
                Ok(s) => {
                    self.model.monitor.feed(s);
                    self.dirty |= self.model.tab == Tab::Monitor
                }
                Err(TryRecvError::Disconnected) => {
                    self.model.monitor.discontinued = true;
                    self.dirty = true
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.model.clean.poll() {
            if self
                .model
                .clean
                .summary
                .as_ref()
                .is_some_and(|r| r.moved > 0)
            {
                self.success_until = t + 3.
            }
            self.dirty = true;
        }
    }

    fn scene(&mut self, t: f32) -> Scene {
        let act = self.idle.update(t);
        if let Some(scene) = self.model.playing {
            scene
        } else if self.model.clean.busy() {
            Scene::Sweep
        } else if t < self.success_until {
            Scene::Happy
        } else if self.model.settings.quiet {
            Scene::Normal
        } else {
            activity(self.model.monitor.state, act, self.idle.seconds())
        }
    }

    fn tick(&mut self, host: &mut Host, events: Vec<Event>) {
        let t = self.start.elapsed().as_secs_f32();
        let scale = host.scale();
        if self.dpi == 0. {
            let mut tray = Canvas::new(&self.fonts, 1., 32., 32.);
            tray.rect([1., 1., 30., 30.], 10., ACCENT);
            tray.star(16., 16., 12., 0xffd073);
            tray.dot(23., 7., 2.2, WHITE);
            host.set_icon(32, tray.img.data());
            self.model.settings.anchor.get_or_insert_with(|| {
                home(
                    host.work_area(0, 0),
                    (SIZES[self.model.settings.size] as f32 * scale) as i32,
                )
            });
        }
        if self.dpi != scale {
            self.dpi = scale;
            self.dirty = true;
            self.refresh_pet = true
        }
        self.poll(t);
        let released = events
            .iter()
            .any(|e| matches!(e, Event::Up(..) | Event::LostCapture));
        let before = self.model.settings.anchor;
        self.respond(host, events, t, scale);
        let cursor = host.cursor();
        if cursor != self.cursor {
            self.cursor = cursor;
            self.last_move = t
        }
        let anchor = self.model.settings.anchor.unwrap();
        let area = host.work_area(anchor.0, anchor.1.saturating_sub(1));
        let side = ((SIZES[self.model.settings.size] as f32 * scale).round() as i32)
            .min(area[2] - area[0])
            .min(area[3] - area[1])
            .clamp(80, 860);
        let (x, y) = fit(anchor, area, side);
        self.model.settings.anchor = Some((x, y));
        if before != Some((x, y)) || anchor != (x, y) {
            self.refresh_pet = true;
            self.move_panel = true;
        }
        if released && self.refresh_pet {
            self.save()
        }
        let normal = self.scene(t);
        let (scene, response) = self.pickup.scene(t, normal, &self.model);
        let who = self.model.settings.who;
        let tracking = !self.model.settings.quiet && t - self.last_move < 0.75;
        let pose = self.pose((x, y), t, side, scene, response);
        let interval = if response.active()
            || self.transition.active(t)
            || tracking
            || (pose.open > 0. && pose.open < 1.)
        {
            0.025
        } else if scene == Scene::Idle(Act::Sleep) {
            0.12
        } else if matches!(scene, Scene::Normal | Scene::Idle(Act::Chin)) {
            0.081
        } else {
            0.045
        };
        if self.refresh_pet || self.last_scene != scene || t - self.last_frame >= interval {
            let mut image = self.portrait.render(who, scene, side as u32, pose);
            if scene == Scene::Idle(Act::Sleep) {
                self.sleeping(&mut image, t, who);
            } else if self.model.playing.is_none() {
                self.badge(&mut image, scene, scale)
            }
            // Xingling keeps the same rig when picked up from her desk.
            let same_rig = who == Character::Xingling
                && matches!(
                    (self.last_scene, scene),
                    (Scene::Normal, Scene::Carried) | (Scene::Carried, Scene::Normal)
                );
            let changed = scene != self.last_scene && !same_rig;
            let frame = self.transition.frame(image, t, changed);
            host.pet(x - side / 2, y - side, frame);
            self.refresh_pet = false;
            self.last_frame = t;
            self.last_scene = scene;
        }
        if self.visible {
            let panel_scale = scale
                .min((area[2] - area[0]) as f32 / panel::W)
                .min((area[3] - area[1]) as f32 / panel::H)
                .max(0.5);
            if self.dirty {
                self.panel_img = Some(self.panel.paint(
                    &self.fonts,
                    &mut self.portrait,
                    &self.model,
                    panel_scale,
                ));
                self.dirty = false;
                self.move_panel = true;
            }
            if self.move_panel
                && let Some(img) = &self.panel_img
            {
                let (px, py) =
                    panel_pos((x, y), area, side, img.width() as i32, img.height() as i32);
                host.panel(px, py, img);
                self.move_panel = false;
            }
        }
    }

    fn pose(&mut self, (x, y): Point, t: f32, size: i32, scene: Scene, drag: Response) -> Pose {
        let target = if self.model.settings.quiet {
            (0., 0.)
        } else {
            let dx = (self.cursor.0 - x) as f32 / (size as f32 * 1.52);
            let dy = (y - self.cursor.1) as f32 / (size as f32) - 0.24;
            let weight = (1. - (t - self.last_move - 4.) * 0.34).clamp(0., 1.);
            (
                dx.tanh() * weight * 0.94 + (t * 0.59).sin() * 0.044,
                (dy * 0.72).tanh() * weight * 0.89 + (t * 0.73).cos() * 0.023,
            )
        };
        let mut p = self.motion.tick(t, target, drag);
        if let Scene::Idle(act) = scene {
            let phase = self.idle.phase();
            let pulse = (std::f32::consts::PI * phase).sin().powi(2);
            match act {
                Act::Look => {
                    let yaw = (std::f32::consts::TAU * phase).sin();
                    p.turn += yaw * 0.54;
                    p.eye_x += yaw * 0.87;
                    p.nod += pulse * 0.18;
                }
                Act::Tilt => {
                    p.tilt = pulse * 0.124;
                    p.eye_y += pulse * 0.3;
                }
                Act::Wink => {
                    p.wink = (pulse * 1.7).min(1.);
                    p.open = 1.;
                    p.tilt = -0.062 * pulse;
                }
                _ => {}
            }
        }
        if scene == Scene::Happy {
            p.nod += (12. * t).sin() * 0.19;
        }
        p
    }
    fn sleeping(&self, pet: &mut Pixmap, t: f32, who: Character) {
        let size = pet.width() as f32;
        for n in 0..3 {
            let phase = (t * 0.36 + n as f32 / 3.).fract();
            let k = (std::f32::consts::PI * phase).sin();
            let px = (size * (0.06 + 0.045 * phase)).round().max(10.);
            let mut z = Canvas::new(&self.fonts, 1., px, px);
            z.center(px * 0.5, px * 0.52, "Z", px * 0.78, 0x344176, true);
            z.center(px * 0.46, px * 0.46, "Z", px * 0.78, 0xf0f6ff, true);
            let x = size * (0.63 + 0.16 * phase + 0.024 * (t * 2. + phase * 5.).sin());
            let y = size
                * ((if who == Character::Xingling {
                    0.37
                } else {
                    0.24
                }) - 0.225 * phase);
            let paint = tiny_skia::PixmapPaint {
                opacity: k,
                ..Default::default()
            };
            pet.draw_pixmap(
                x as i32,
                y as i32,
                z.img.as_ref(),
                &paint,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }
    fn badge(&self, pet: &mut Pixmap, scene: Scene, scale: f32) {
        let text = match scene {
            Scene::Gaming => "GPU 繁忙",
            Scene::Busy => "CPU 繁忙",
            Scene::Memory => "内存偏高",
            Scene::Sweep => "整理中",
            _ => return,
        };
        let scale = scale.min(pet.width() as f32 / 230.);
        let mut bubble = Canvas::new(&self.fonts, scale, 84., 28.);
        bubble.rect(
            [0., 0., 84., 28.],
            14.,
            if scene == Scene::Sweep {
                ACCENT
            } else {
                0xab5626
            },
        );
        bubble.center(42., 14., text, 13., WHITE, true);
        pet.draw_pixmap(
            1,
            2,
            bubble.img.as_ref(),
            &Default::default(),
            tiny_skia::Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tap_drag_capture_loss_and_landing_preserve_the_drop_point() {
        let mut pickup = Pickup::default();
        let mut model = Model::default();
        let normal = Scene::Busy;
        pickup.start(0., (150, 150), (430, 490), normal);
        assert_eq!(pickup.track(0.025, (155, 151), 1.5), None);
        assert_eq!(pickup.scene(0.03, normal, &model).0, normal);
        assert_eq!(pickup.finish(0.04), Some(false));
        assert_eq!(pickup.scene(0.06, normal, &model).0, normal);
        pickup.start(1., (150, 150), (430, 490), Scene::Idle(Act::Wake));
        let (s, p) = pickup.scene(1.14, normal, &model);
        assert_eq!(s, Scene::Carried);
        assert!(p.sleepy > 0.8);
        assert_eq!(pickup.track(1.16, (45, 200), 1.5), Some((325, 540)));
        assert_eq!(pickup.finish(1.17), Some(true));
        // An extra mouse-up after capture was stolen cannot toggle the panel.
        assert_eq!(pickup.finish(1.18), None);
        assert_eq!(pickup.track(1.19, (0, 0), 1.5), None);
        assert!(pickup.scene(1.23, normal, &model).1.land > 0.);
        assert_eq!(pickup.scene(2., normal, &model).0, Scene::Idle(Act::Hair));
        model.settings.quiet = true;
        assert_eq!(pickup.scene(2.1, normal, &model).0, normal);
        model.settings.quiet = false;
        model.settings.who = Character::Juzi;
        assert_eq!(pickup.scene(2.2, normal, &model).0, normal);
        model.settings.who = Character::Xingling;
        assert_eq!(pickup.scene(3.5, normal, &model).0, normal);
    }
    #[test]
    fn system_load_and_session_idle_are_independent() {
        assert_eq!(activity(Load::Low, Act::Calm, 0.), Scene::Normal);
        assert_eq!(activity(Load::Gpu, Act::Calm, 0.), Scene::Gaming);
        assert_eq!(activity(Load::Cpu, Act::Look, 8.), Scene::Busy);
        assert_eq!(activity(Load::Memory, Act::Calm, 1.), Scene::Memory);
        assert_eq!(activity(Load::Gpu, Act::Calm, 30.), Scene::Normal);
        for load in [Load::Low, Load::Cpu, Load::Gpu, Load::Memory] {
            for (seconds, act) in [(132., Act::Drink), (601., Act::Sleep), (0., Act::Wake)] {
                assert_eq!(activity(load, act, seconds), Scene::Idle(act));
            }
        }
    }
    #[test]
    fn animated_transition_preserves_alpha_and_finishes_on_target() {
        let mut transition = Transition::default();
        let mut opaque = Pixmap::new(1, 1).unwrap();
        opaque.fill(tiny_skia::Color::WHITE);
        let blank = Pixmap::new(1, 1).unwrap();
        transition.frame(opaque, 0., false);
        assert_eq!(transition.frame(blank.clone(), 1., true).data(), &[255; 4]);
        let half = transition.frame(blank.clone(), 1.09, false).data();
        assert!((127..=128).contains(&half[3]));
        assert_eq!(half, &[half[3]; 4]);
        assert_eq!(transition.frame(blank, 1.19, false).data(), &[0; 4]);
        assert!(!transition.active(1.2));
    }
    #[test]
    fn drag_and_display_bounds() {
        let mut d = Drag {
            start: (100, 200),
            origin: (600, 700),
            moved: false,
        };
        assert_eq!(d.update((102, 201), 1.), None);
        assert_eq!(d.update((-200, 203), 1.), Some((300, 703)));
        assert_eq!(fit((-50, 100), [-1920, 0, 0, 1080], 236), (-118, 236));
        assert_eq!(fit((i32::MIN, i32::MAX), [0, 0, 800, 600], 200), (100, 600));
        assert_eq!(
            panel_pos((700, 600), [0, 0, 800, 600], 200, 406, 436),
            (194, 164)
        );
        assert_eq!(
            panel_pos((100, 600), [0, 0, 800, 600], 200, 406, 436),
            (200, 164)
        );
    }
}

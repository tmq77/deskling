use crate::{
    host::{self, Event, Host},
    metrics,
    motion::{Motion, Pose},
    paint::{ACCENT, Canvas, Fonts, WHITE},
    panel::{self, Action, Panel},
    portrait::{Character, Portrait, Scene},
    state::{Model, SIZES, Settings, Tab},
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
struct Drag {
    start: Point,
    origin: Point,
    moved: bool,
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
    start: Instant,
    last_frame: f32,
    last_move: f32,
    success_until: f32,
    cursor: Point,
    drag: Option<Drag>,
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
            start: Instant::now(),
            last_frame: -1.,
            last_move: 0.,
            success_until: 0.,
            cursor: (0, 0),
            drag: None,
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
            self.panel_img = None
        }
    }
    fn act(&mut self, host: &mut Host, action: Action, t: f32) {
        self.dirty = true;
        let s = &mut self.model.settings;
        let clean = &mut self.model.clean;
        match action {
            Action::Tab(tab) => self.model.tab = tab,
            Action::Close => self.toggle(host),
            Action::Metric(i) => self.model.monitor.metric = i,
            Action::Character(who) => {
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
                    self.drag = Some(Drag {
                        start: (x, y),
                        origin: self.model.settings.anchor.unwrap(),
                        moved: false,
                    })
                }
                Event::Drag(x, y) => {
                    if let Some(drag) = &mut self.drag
                        && let Some(p) = drag.update((x, y), scale)
                    {
                        self.model.settings.anchor = Some(p);
                    }
                }
                Event::Up(x, y) => {
                    if let Some(mut drag) = self.drag.take() {
                        if let Some(p) = drag.update((x, y), scale) {
                            self.model.settings.anchor = Some(p);
                            self.refresh_pet = true;
                            self.move_panel = true;
                        } else {
                            self.toggle(host);
                            self.motion.blink(t);
                        }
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

    fn scene(&self, t: f32) -> Scene {
        if self.model.clean.busy() {
            Scene::Sweep
        } else if t < self.success_until {
            Scene::Happy
        } else if self.model.settings.quiet {
            Scene::Normal
        } else {
            self.model.monitor.state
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
        let released = events.iter().any(|e| matches!(e, Event::Up(..)));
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
        let scene = self.scene(t);
        let who = self.model.settings.who;
        let tracking = !self.model.settings.quiet && t - self.last_move < 0.75;
        let pose = self.pose((x, y), t, side, scene);
        let interval = if tracking || (pose.open > 0. && pose.open < 1.) {
            0.025
        } else if scene == Scene::Rest {
            0.15
        } else {
            0.081
        };
        if self.refresh_pet
            || self.last_scene != scene
            || (who == Character::Xingling && t - self.last_frame >= interval)
        {
            let mut image = self.portrait.render(who, scene, side as u32, pose);
            if who == Character::Xingling {
                self.badge(&mut image, scene, scale)
            }
            host.pet(x - side / 2, y - side, &image);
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

    fn pose(&mut self, (x, y): Point, t: f32, size: i32, scene: Scene) -> Pose {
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
        let mut p = self.motion.tick(t, target);
        if scene == Scene::Rest && t - self.last_move > 8. {
            p.open = 0.;
            p.nod = -0.56
        }
        if scene == Scene::Happy {
            p.nod += (12. * t).sin() * 0.19;
        }
        p
    }
    fn badge(&self, pet: &mut Pixmap, scene: Scene, scale: f32) {
        let text = match scene {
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

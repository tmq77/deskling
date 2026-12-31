mod monitor;
mod pointer;
mod shell;
use crate::{
    metrics::Sample,
    motion::Pose,
    paint::*,
    portrait::{Character, Portrait, Scene},
    sensors::Kind,
    state::{Cleanup, Load, Model, Monitor, PAGE, Tab},
};
use tiny_skia::Pixmap;

pub const W: f32 = 466.;
const H: f32 = 514.;

pub fn height(m: &Model) -> f32 {
    if m.tab == Tab::Monitor {
        H + monitor::extra_height(m.monitor.temperatures.len())
    } else {
        H
    }
}
pub const PREVIEW_SECONDS: f32 = 5.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Tab(Tab),
    Close,
    Metric(usize),
    NextGpu,
    ShowMoves(bool),
    Play(Scene),
    Character(Character),
    Size(usize),
    Quiet,
    Pick,
    Rescan,
    Cancel,
    Check(usize),
    Detail(Option<usize>),
    Page(i32),
    Review,
    Bin,
}

#[derive(Default)]
pub struct Panel {
    who: Character,
    shell: shell::Shell,
    hits: Vec<([f32; 4], Action)>,
    scale: f32,
    pointer: pointer::Pointer,
    tooltip: Option<(f32, f32, String, Ink)>,
    thumbnails: Vec<(Character, Pixmap)>,
    preview_remaining: f32,
}
impl Panel {
    fn accent(&self) -> Ink {
        match self.who {
            Character::Xingling => 0x4356aa,
            Character::Juzi => 0x087477,
        }
    }
    fn soft(&self) -> Ink {
        match self.who {
            Character::Xingling => LILAC,
            Character::Juzi => 0xdaf4ef,
        }
    }
    pub fn content_point(&self, point: (i32, i32)) -> (i32, i32) {
        shell::content_point(point, self.scale)
    }
    #[cfg(test)]
    pub fn click(&self, x: i32, y: i32) -> Option<Action> {
        self.target(x, y).map(|(_, a)| a)
    }
    fn target(&self, x: i32, y: i32) -> Option<([f32; 4], Action)> {
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        self.hits.iter().rev().find_map(|&([l, t, w, h], a)| {
            if x < l || x >= l + w || y < t || y >= t + h {
                return None;
            }
            if matches!(a, Action::Character(_) | Action::Play(_) | Action::Close) {
                // The light and highlight paths use quadratic corners, whose
                // points measured from the corner are (r*u², r*(1-u)²).
                let dx = (x - l).min(l + w - x);
                let dy = (y - t).min(t + h - y);
                if dx.sqrt() + dy.sqrt() < pointer::corner(a).sqrt() {
                    return None;
                }
            }
            Some(([l, t, w, h], a))
        })
    }
    fn hit(&mut self, r: [f32; 4], a: Action) {
        self.hits.push((r, a))
    }
    pub fn paint(&mut self, fonts: &Fonts, art: &mut Portrait, m: &Model, scale: f32) -> Pixmap {
        if self.scale != scale || m.tab != Tab::Looks || !m.moves {
            self.thumbnails.clear();
        }
        if self.scale != scale {
            self.leave(true);
        }
        self.scale = scale;
        self.who = m.settings.who;
        self.pointer.prepare(m.settings.quiet);
        self.pointer.inspectable.clear();
        self.hits.clear();
        let h = height(m);
        let mut c = Canvas::new(fonts, scale, 406., h - 78.);
        let rail = if self.who == Character::Juzi {
            0xffe8c3
        } else {
            0xdce5fb
        };
        self.pointer.draw_tabs(&mut c, m.tab, rail);
        for (i, (tab, label, left, width)) in pointer::TABS.into_iter().enumerate() {
            let active = m.tab == tab;
            let area = [left, 22., width, 33.];
            self.pointer.light(&mut c, area, Action::Tab(tab), scale);
            let ink = if active || self.pointer.hot(Action::Tab(tab)) {
                self.accent()
            } else {
                MUTED
            };
            let x = left + if i == 2 { 20. } else { 13. };
            match i {
                0 => c.stroke(
                    &[
                        (x, 39.),
                        (x + 4., 39.),
                        (x + 7., 32.),
                        (x + 11., 45.),
                        (x + 14., 39.),
                        (x + 17., 39.),
                    ],
                    1.8,
                    ink,
                ),
                1 => {
                    c.stroke(
                        &[
                            (x, 43.),
                            (x + 6., 36.),
                            (x + 12., 41.),
                            (x + 9., 46.),
                            (x, 43.),
                        ],
                        1.5,
                        ink,
                    );
                    c.stroke(&[(x + 9., 38.), (x + 15., 31.)], 2., ink)
                }
                _ => crate::status::emblem(&mut c, self.who, x + 7., 38., 9.),
            }
            c.text(x + 23., 38., label, 14., ink, active);
            self.hit(area, Action::Tab(tab))
        }
        self.fold_button(&mut c);
        match m.tab {
            Tab::Monitor => self.monitor(&mut c, &m.monitor, m.settings.who),
            Tab::Looks => self.looks(&mut c, art, m),
            Tab::Clean => self.cleanup(&mut c, &m.clean),
        }
        self.pointer.highlight(&mut c, &self.hits);
        self.inspect(&mut c);
        if self.pointer.hot(Action::Close) {
            c.shade([308., 61., 75., 24.], 12., 0x1f3151, 243);
            c.center(345.5, 73., "收起面板", 12., WHITE, true);
        }
        self.shell.compose(fonts, scale, h, self.who, &c.img)
    }
    fn fold_button(&mut self, c: &mut Canvas) {
        let area = [342., 17., 42., 42.];
        let x = 363.;
        let lift = self.pointer.lift(Action::Close);
        let y = 38. - lift * 1.25;
        let ink = self.accent();
        if self.who == Character::Juzi {
            for dir in [-1., 1.] {
                let ear = x + dir * 12.;
                c.stroke(
                    &[
                        (ear - dir * 4., y - 9.),
                        (ear + dir * 1.5, y - 16.),
                        (ear + dir * 3., y - 6.),
                    ],
                    4.,
                    ink,
                );
                c.dot(ear, y - 11., 2.8, 0xffb37c);
            }
        }
        c.dot(x, y + 1.4, 17.6, 0x7385a5);
        c.dot(x, y, 17.5, 0xe7a950);
        c.dot(x, y, 16.4, 0xffefc2);
        c.dot(x, y, 15., ink);
        self.pointer.light(c, area, Action::Close, self.scale);
        let a = y + 2. - lift * 2.3;
        c.stroke(
            &[(x - 6., a - 3.), (x, a + 2.5), (x + 6., a - 3.)],
            2.5,
            WHITE,
        );
        c.stroke(&[(x - 4., a - 7.), (x + 4., a - 7.)], 1.5, 0xffdf94);
        self.hit(area, Action::Close);
    }
    fn looks(&mut self, c: &mut Canvas, art: &mut Portrait, m: &Model) {
        use crate::status::emblem;
        let (accent, soft) = (self.accent(), self.soft());
        if m.moves {
            let who = m.settings.who;
            emblem(c, who, 38., 85., 11.5);
            c.text(57., 85., &format!("{}的动作", who.name()), 15., FG, true);
            self.button(
                c,
                [282., 69., 99., 31.],
                "返回形象",
                Action::ShowMoves(false),
                false,
            );
            if self.thumbnails.first().is_some_and(|entry| entry.0 != who) {
                self.thumbnails.clear()
            }
            for (i, &(scene, label)) in who.moves().iter().enumerate() {
                let (x, y) = (23. + (i % 4) as f32 * 91., 107. + (i / 4) as f32 * 101.);
                let area = [x, y, 86., 96.];
                let active = m.playing == Some(scene);
                let lift = self.pointer.lift(Action::Play(scene));
                let (cx, cy) = (x + 43., y + 36.);
                if active {
                    c.dot(cx, cy, 35., soft);
                    c.dot(cx, cy, 32., WHITE);
                    if self.preview_remaining > 0. {
                        // The ring empties over the duration of a preview.
                        let sweep =
                            std::f32::consts::TAU * self.preview_remaining / PREVIEW_SECONDS;
                        let ring: [_; 49] = std::array::from_fn(|i| {
                            let a = sweep * i as f32 / 48.;
                            (cx + 33.5 * a.sin(), cy - 33.5 * a.cos())
                        });
                        c.stroke(&ring, 2.5, accent);
                    }
                }
                c.dot(cx, cy, 28. + 3. * lift, soft);
                let size = (69. * self.scale).round() as u32;
                let pose = Pose {
                    open: 1.,
                    ..Default::default()
                };
                // Only the hovered tile animates. Reuse the other eleven
                // thumbnails until the page, DPI or character changes.
                if self.thumbnails.len() <= i {
                    self.thumbnails
                        .push((who, art.render(who, scene, size, pose)));
                }
                let moving;
                let pic = if lift > 0. || active {
                    let elapsed = if active {
                        PREVIEW_SECONDS - self.preview_remaining
                    } else {
                        self.pointer.phase() * 0.66
                    };
                    moving = art.render(
                        who,
                        scene,
                        size,
                        Pose {
                            time: elapsed,
                            breath: (elapsed * 1.64).sin() * 0.5 + 0.5,
                            ..pose
                        },
                    );
                    &moving
                } else {
                    &self.thumbnails[i].1
                };
                c.image(x + 8.5, y + 3. - lift * 3., pic);
                self.pointer.light(c, area, Action::Play(scene), self.scale);
                if active {
                    c.rect([cx - 31., y + 71., 62., 20.], 10., accent);
                }
                c.center(
                    cx,
                    y + 81.,
                    label,
                    12.,
                    if active { WHITE } else { FG },
                    active,
                );
                self.hit(area, Action::Play(scene));
            }
            return;
        }
        self.button(
            c,
            [282., 69., 99., 31.],
            "动作预览",
            Action::ShowMoves(true),
            false,
        );
        c.text(26., 85., "桌面伙伴", 15., FG, true);
        for (i, who) in [Character::Xingling, Character::Juzi]
            .into_iter()
            .enumerate()
        {
            let x = 23. + i as f32 * 185.;
            let cx = x + 87.5;
            let active = who == m.settings.who;
            let lift = self.pointer.lift(Action::Character(who));
            let wave = if lift > 0. {
                (std::f32::consts::PI * self.pointer.phase()).sin().powi(2)
            } else {
                0.
            };
            let area = [x, 104., 175., 172.];
            let (rim, sky, halo) = match who {
                Character::Xingling => (0xa6b6ed, 0xeef0ff, 0xd0ddff),
                Character::Juzi => (0xe5b370, 0xfff5dc, 0xffe4af),
            };
            let edge = if active { accent } else { rim };
            c.dot(cx, 182., 75., edge);
            c.dot(cx, 182., if active { 72. } else { 73.5 }, WHITE);
            c.dot(cx, 182., 69.5, sky);
            c.dot(cx, 188., 58., halo);
            match who {
                Character::Xingling => {
                    c.stroke(
                        &[(cx - 64., 183.), (cx - 56., 154.), (cx - 35., 131.)],
                        1.,
                        rim,
                    );
                    c.dot(cx - 64., 183., 2.5, WHITE);
                    c.star(cx - 56., 154., 6., 0xf4b143);
                    c.dot(cx - 35., 131., 3., WHITE);
                    c.star(cx + 52., 146., 4., WHITE);
                }
                Character::Juzi => {
                    // A small paw print in the warm space beside the ears.
                    for (dx, dy, r) in [
                        (-6., 0., 2.),
                        (-2., -4., 2.3),
                        (3., -4., 2.3),
                        (7., 0., 2.),
                        (-2., 5., 3.),
                        (2., 5., 3.),
                        (0., 3., 3.),
                    ] {
                        c.dot(cx + 54. + dx, 154. + dy, r, 0xf5b264);
                    }
                    c.dot(cx - 55., 150., 4., WHITE);
                    c.dot(cx - 48., 141., 2., WHITE);
                }
            }
            let pic = art.render(
                who,
                Scene::Normal,
                (132. * self.scale).round() as u32,
                Pose {
                    tilt: wave * 0.09,
                    wink: wave,
                    nod: wave * 0.25,
                    time: wave * 0.21,
                    breath: wave,
                    open: 1.,
                    ..Default::default()
                },
            );
            c.image(cx - 66., 111. - lift * 3. - wave * 2., &pic);
            self.pointer
                .light(c, area, Action::Character(who), self.scale);
            // The enamel nameplate overlaps the bottom of the portrait.
            c.rect([cx - 46., 241., 92., 30.], 15., edge);
            c.rect(
                [cx - 44.5, 242.5, 89., 27.],
                13.5,
                if active { accent } else { WHITE },
            );
            emblem(c, who, cx - 32., 256., 15.);
            c.center(
                cx + if active { 2. } else { 10. },
                256.,
                who.name(),
                15.,
                if active { WHITE } else { FG },
                true,
            );
            if active {
                c.stroke(
                    &[(cx + 23., 256.), (cx + 27., 260.), (cx + 35., 251.)],
                    2.5,
                    0xffe6a1,
                );
            }
            self.hit(area, Action::Character(who));
        }
        c.text(26., 303., "显示大小", 14., FG, true);
        for (i, name) in ["小", "中", "大", "特大"].into_iter().enumerate() {
            let x = 23. + i as f32 * 92.;
            self.button(
                c,
                [x, 322., 85., 34.],
                name,
                Action::Size(i),
                m.settings.size == i,
            )
        }
        c.text(
            26.,
            387.,
            if m.save_failed {
                "保存设置失败"
            } else {
                "安静模式"
            },
            14.,
            FG,
            true,
        );
        c.text(
            125.,
            387.,
            "暂停跟随、闲时动作和负载提醒",
            12.,
            MUTED,
            false,
        );
        let on = m.settings.quiet;
        c.rect(
            [334., 375., 45., 24.],
            12.,
            if on { accent } else { 0xcbd4e3 },
        );
        c.dot(if on { 367. } else { 346. }, 387., 9., WHITE);
        self.hit([23., 365., 360., 42.], Action::Quiet);
    }

    fn button(&mut self, c: &mut Canvas, r: [f32; 4], s: &str, a: Action, filled: bool) {
        let lift = self.pointer.lift(a);
        let y = r[1] - lift * 1.6;
        c.rect(
            [r[0], y, r[2], r[3]],
            r[3] / 2.,
            if filled { self.accent() } else { self.soft() },
        );
        self.pointer.light(c, r, a, self.scale);
        c.center(
            r[0] + r[2] * 0.5,
            y + r[3] * 0.5,
            s,
            13.5,
            if filled { WHITE } else { self.accent() },
            true,
        );
        self.hit(r, a)
    }

    fn cleanup(&mut self, c: &mut Canvas, state: &Cleanup) {
        if let Some(i) = state.detail
            && let Some(it) = state.list.get(i)
        {
            c.text(26., 86., "文件完整路径", 15., FG, true);
            c.right(379., 86., &bytes(it.bytes), 13., MUTED, true);
            c.rect([22., 106., 362., 231.], 12., PALE);
            let path = it.path.to_string_lossy();
            let mut line = String::new();
            let mut y = 128.;
            for ch in path.chars() {
                let mut next = line.clone();
                next.push(ch);
                if c.width(&next, 12., false) > 332. {
                    c.text(36., y, &line, 12., FG, false);
                    line.clear();
                    y += 19.;
                }
                line.push(ch)
            }
            c.text(36., y, &line, 12., FG, false);
            self.button(
                c,
                [24., 365., 156., 38.],
                "返回列表",
                Action::Detail(None),
                false,
            );
            self.button(
                c,
                [192., 365., 190., 38.],
                if state.checked[i] {
                    "取消选择"
                } else {
                    "选择此项"
                },
                Action::Check(i),
                true,
            );
            return;
        }
        if state.busy() {
            c.dot(203., 178., 37., self.soft());
            crate::status::emblem(c, self.who, 203., 178., 22.);
            c.center(203., 251., &state.note, 14., FG, true);
            self.button(c, [108., 345., 190., 40.], "取消", Action::Cancel, false);
            return;
        }
        let Some(root) = &state.root else {
            c.dot(203., 129., 42., self.soft());
            c.shade([179., 113., 22., 17.], 5., self.accent(), 145);
            c.rect([179., 119., 49., 29.], 5., self.accent());
            crate::status::emblem(c, self.who, 204., 133., 10.);
            c.center(203., 200., "检查开发缓存", 19., FG, true);
            c.center(
                203.,
                230.,
                "只读扫描所选项目中的 Python 字节码",
                13.5,
                MUTED,
                false,
            );
            c.center(203., 252., "与 TypeScript 增量缓存", 13.5, MUTED, false);
            self.button(
                c,
                [82., 291., 242., 43.],
                "选择项目并扫描",
                Action::Pick,
                true,
            );
            c.center(
                203.,
                363.,
                "逐项勾选，确认后才移入回收站",
                12.5,
                MUTED,
                false,
            );
            self.button(c, [127., 377., 152., 30.], "打开回收站", Action::Bin, false);
            return;
        };
        let p = c.elide(&root.to_string_lossy(), 237., 12.);
        c.text(27., 86., &p, 12., MUTED, false);
        self.button(c, [283., 70., 98., 31.], "切换目录", Action::Pick, false);
        if state.list.is_empty() {
            c.dot(203., 168., 34., self.soft());
            crate::status::emblem(c, self.who, 203., 167., 19.);
            let tip = if state.summary.is_some() {
                "可从 Windows 回收站还原，空间尚未释放"
            } else {
                "只检查能识别的可重建缓存"
            };
            let mut y = 233.;
            let mut line = String::new();
            for ch in state.note.chars() {
                line.push(ch);
                if line.chars().count() == 22 {
                    c.center(203., y, &line, 14., FG, true);
                    line.clear();
                    y += 22.;
                }
            }
            c.center(203., y, &line, 14., FG, true);
            c.center(203., y + 32., tip, 12.5, MUTED, false);
            self.button(c, [23., 362., 174., 41.], "重新扫描", Action::Rescan, true);
            self.button(c, [208., 362., 174., 41.], "打开回收站", Action::Bin, false);
            return;
        }
        c.text(27., 120., &state.note, 12., FG, true);
        c.right(379., 120., "点文件查看路径", 12., MUTED, false);
        for (i, it) in state.list.iter().enumerate().skip(state.offset).take(PAGE) {
            let y = 138. + (i - state.offset) as f32 * 46.;
            let on = state.checked[i];
            c.rect([23., y, 359., 43.], 8., if on { self.soft() } else { PALE });
            mark(c, 44., y + 21., on, self.accent());
            let name = c.elide(
                &it.path.file_name().unwrap_or_default().to_string_lossy(),
                208.,
                13.,
            );
            c.text(66., y + 13., &name, 13., FG, false);
            c.text(66., y + 31., it.kind, 11., MUTED, false);
            c.right(351., y + 21., &bytes(it.bytes), 12., MUTED, false);
            c.stroke(
                &[(363., y + 17.), (367., y + 21.), (363., y + 25.)],
                1.5,
                MUTED,
            );
            self.hit([23., y, 40., 43.], Action::Check(i));
            self.hit([63., y, 319., 43.], Action::Detail(Some(i)));
        }
        let (page, total) = (state.offset / PAGE + 1, state.list.len().div_ceil(PAGE));
        if page > 1 {
            self.button(c, [23., 325., 73., 29.], "上一页", Action::Page(-1), false)
        }
        c.center(202., 339., &format!("{page} / {total}"), 12., MUTED, false);
        if page < total {
            self.button(c, [309., 325., 73., 29.], "下一页", Action::Page(1), false)
        }
        let n = state.selected().count();
        c.text(
            26.,
            385.,
            &format!(
                "已选 {n} 项 · {}",
                bytes(state.selected().map(|f| f.bytes).sum())
            ),
            13.,
            FG,
            true,
        );
        if n > 0 {
            self.button(
                c,
                [225., 366., 157., 39.],
                "移入回收站",
                Action::Review,
                true,
            )
        } else {
            c.rect([225., 366., 157., 39.], 10., LINE);
            c.center(303., 385., "移入回收站", 13., MUTED, true);
        }
    }
}
fn mark(c: &mut Canvas, x: f32, y: f32, on: bool, accent: Ink) {
    c.rect(
        [x - 9., y - 9., 18., 18.],
        6.,
        if on { accent } else { 0xbdc7db },
    );
    if on {
        c.stroke(
            &[(x - 4., y), (x - 1., y + 3.), (x + 5., y - 4.)],
            2.,
            WHITE,
        )
    } else {
        c.rect([x - 7.5, y - 7.5, 15., 15.], 4., WHITE)
    }
}
fn speed(x: f64) -> String {
    format!("{}/s", bytes(x.max(0.) as u64))
}
pub fn bytes(b: u64) -> String {
    let mut n = b as f64;
    for suffix in ["B", "KB", "MB", "GB", "TB"] {
        if n < 1024. || suffix == "TB" {
            return if n >= 100. || suffix == "B" {
                format!("{n:.0} {suffix}")
            } else {
                format!("{n:.1} {suffix}")
            };
        }
        n /= 1024.;
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gpu::Gpu, idle::Act, sensors::Temperature};

    #[test]
    fn pointer_feedback_is_transient_and_only_matching_releases_activate() {
        let fonts = Fonts::load().unwrap();
        let mut art = Portrait::load();
        let mut m = Model::default();
        let mut p = Panel::default();
        for n in 0..60 {
            m.monitor.feed(Sample {
                total: 16 << 30,
                used: 6 << 30,
                cpu: n as f32,
                ..Default::default()
            });
        }
        let normal = p.paint(&fonts, &mut art, &m, 1.);
        assert_eq!(p.click(315, 132), Some(Action::Metric(1))); // No GPU, full-width RAM.
        assert!(p.point(230, 228, 0.1));
        assert!(p.tick(0.18, 0.));
        let hover = p.paint(&fonts, &mut art, &m, 1.);
        crate::test_image(&hover, "inspect");
        assert!(normal.data() != hover.data());
        assert!(!p.point(255, 228, 0.2));
        assert!(p.tick(0.29, 0.));
        let another = p.paint(&fonts, &mut art, &m, 1.);
        assert!(another.data() != hover.data());
        assert!(!p.tick(0.5, 0.));
        p.down(255, 228, 0.51);
        let pressed = p.paint(&fonts, &mut art, &m, 1.);
        assert!(pressed.data() != another.data());
        assert_eq!(p.up(55, 150, 0.6), None);
        p.down(55, 150, 0.7);
        p.leave(true);
        assert_eq!(p.up(55, 150, 0.8), None);
        p.down(44, 155, 0.9);
        assert_eq!(p.up(55, 150, 1.), Some(Action::Metric(1)));
        p.leave(false);
        assert!(p.paint(&fonts, &mut art, &m, 1.).data() == normal.data());
        m.tab = Tab::Looks;
        m.moves = true;
        p.paint(&fonts, &mut art, &m, 1.5);
        assert_eq!(p.thumbnails.len(), 12);
        p.reset();
        assert!(!p.pointed() && p.thumbnails.is_empty());
        assert!(p.click(50, 150).is_none());
    }

    #[test]
    fn all_temperatures_coexist_with_metric_details_and_disappear_when_missing() {
        let fonts = Fonts::load().unwrap();
        let mut art = Portrait::load();
        let mut model = Model::default();
        let mut panel = Panel::default();
        panel.paint(&fonts, &mut art, &model, 1.);
        assert_eq!(panel.click(210, 81), None);
        model.monitor.feed(Sample {
            gpus: vec![
                Gpu {
                    id: 1,
                    name: "A".into(),
                    capacity: Some(1 << 30),
                    ..Default::default()
                },
                Gpu {
                    id: 2,
                    name: "B".into(),
                    capacity: Some(2 << 30),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        model.monitor.set_temperatures(
            (0..5)
                .map(|i| Temperature {
                    kind: Kind::Disk,
                    name: format!("磁盘 {i}"),
                    gpu_id: None,
                    celsius: 41. + i as f32,
                })
                .collect(),
        );
        model.monitor.metric = 4;
        let list = panel.paint(&fonts, &mut art, &model, 1.);
        crate::test_image(&list, "temps");
        assert_eq!(list.height(), H as u32);
        assert_eq!(panel.click(210, 81), None);
        assert_eq!(panel.click(188, 221), Some(Action::Metric(4)));
        assert_eq!(panel.click(285, 139), Some(Action::Metric(5)));
        assert_eq!(panel.click(95, 159), Some(Action::Metric(1)));
        assert_eq!(panel.click(310, 351), Some(Action::NextGpu));
        for n in [1, 2, 3, 4, 5, 6, 7, 10, 16] {
            model.monitor.set_temperatures(
                (0..n)
                    .map(|i| Temperature {
                        kind: Kind::Disk,
                        name: format!("磁盘 {i}"),
                        gpu_id: None,
                        celsius: 32. + i as f32,
                    })
                    .collect(),
            );
            let frame = panel.paint(&fonts, &mut art, &model, 1.5);
            let extra = (height(&model) - H) as i32;
            assert_eq!(frame.height(), (height(&model) * 1.5).ceil() as u32);
            let sensors = panel
                .pointer
                .inspectable
                .iter()
                .filter(|r| r[1] >= 294.)
                .collect::<Vec<_>>();
            assert_eq!(sensors.len(), n);
            for &&[x, y, w, h] in &sensors {
                assert!(x + w <= 384. && y + h <= 340. + extra as f32);
                assert_eq!(
                    panel.click(((x + 8.) * 1.5) as i32, ((y + 8.) * 1.5) as i32),
                    None
                );
            }
            assert_eq!(
                panel.click(465, (351 + extra) * 3 / 2),
                Some(Action::NextGpu)
            );
        }
        model.monitor.set_temperatures(Vec::new());
        panel.paint(&fonts, &mut art, &model, 1.);
        assert_eq!(height(&model), H);
        assert_eq!(panel.pointer.inspectable.len(), 4);
        assert_eq!(panel.click(188, 257), Some(Action::Metric(4)));
    }

    #[test]
    fn moves_page_can_play_each_pose() {
        let fonts = Fonts::load().unwrap();
        let mut art = Portrait::load();
        let mut model = Model::default();
        let mut panel = Panel::default();
        model.tab = Tab::Looks;
        model.moves = true;
        for who in [Character::Xingling, Character::Juzi] {
            model.settings.who = who;
            model.playing = Some(Scene::Idle(Act::Sleep));
            let moves = panel.paint(&fonts, &mut art, &model, 1.5);
            assert_eq!(panel.click(36, 162), None);
            crate::test_image(
                &moves,
                if who == Character::Juzi {
                    "cat-moves"
                } else {
                    "moves"
                },
            );
            for (i, &(scene, _)) in who.moves().iter().enumerate() {
                let (x, y) = (65 + i % 4 * 91, 152 + i / 4 * 101);
                assert_eq!(
                    panel.click(x as i32 * 3 / 2, y as i32 * 3 / 2),
                    Some(Action::Play(scene))
                );
            }
        }
    }
    #[test]
    fn render_tabs_and_dpi_hit_targets() {
        let fonts = Fonts::load().unwrap();
        let mut art = Portrait::load();
        let mut model = Model::default();
        let mut seed = 1912_u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            f64::from(seed) / u32::MAX as f64
        };
        for i in 0..60 {
            let peak = |c: f64, w: f64| (-((i as f64 - c) / w).powi(2)).exp();
            let used = ((58. + (i as f32 * 0.15).cos() * 3.8) * 0.01 * (32u64 << 30) as f32) as u64;
            model.monitor.feed(Sample {
                cpu: (10.
                    + noise() * 16.
                    + peak(18., 5.) * 49.
                    + peak(34., 3.) * 45.
                    + peak(51., 6.) * 24.) as f32,
                used,
                total: 32 << 30,
                memory: 100. * used as f32 / (32u64 << 30) as f32,
                top_memory: vec![
                    ("studio.exe".into(), 3 << 30),
                    ("editor.exe".into(), 580 << 20),
                ],
                disk_ok: true,
                network_ok: true,
                download: (noise() * 0.19 + peak(16., 9.) + peak(44., 5.) + peak(55., 6.) * 0.5)
                    * 8e6,
                read: (noise() * 0.24 + peak(13., 2.) + peak(17., 3.) + peak(40., 3.)) * 49e6,
                write: 1000000.,
                gpus: vec![
                    Gpu {
                        id: 7,
                        name: "集成显卡".into(),
                        usage: Some(5.),
                        used: Some(360 << 20),
                        capacity: Some(1 << 30),
                    },
                    Gpu {
                        id: 9,
                        name: "独立显卡".into(),
                        usage: Some(
                            (noise() * 13. + peak(14., 6.) * 49. + peak(44., 12.) * 65. + 14.)
                                as f32,
                        ),
                        used: Some(
                            ((3.5 + noise() * 0.28 + peak(41., 10.) * 1.8) * 1073741824.) as u64,
                        ),
                        capacity: Some(8 << 30),
                    },
                ],
                top_cpu: vec![("studio.exe".into(), 6.2), ("editor.exe".into(), 4.1)],
                ..Default::default()
            });
        }
        model.monitor.set_temperatures(vec![
            Temperature {
                kind: Kind::Cpu,
                name: "CPU 0 封装".into(),
                celsius: 51.,
                gpu_id: None,
            },
            Temperature {
                kind: Kind::Gpu,
                name: "集成显卡".into(),
                celsius: 39.,
                gpu_id: Some(7),
            },
            Temperature {
                kind: Kind::Gpu,
                name: "独立显卡".into(),
                celsius: 62.,
                gpu_id: Some(9),
            },
            Temperature {
                kind: Kind::Disk,
                name: "磁盘 0".into(),
                celsius: 43.,
                gpu_id: None,
            },
        ]);
        model.monitor.metric = 4;
        let mut panel = Panel::default();
        for scale in [1., 1.5] {
            for (tab, name, action, point) in [
                (Tab::Monitor, "monitor", Action::Metric(2), (200., 248.)),
                (
                    Tab::Looks,
                    "looks",
                    Action::Character(Character::Juzi),
                    (300., 170.),
                ),
                (Tab::Clean, "clean", Action::Pick, (200., 310.)),
            ] {
                model.tab = tab;
                let frame = panel.paint(&fonts, &mut art, &model, scale);
                assert_eq!(
                    panel.click((point.0 * scale) as i32, (point.1 * scale) as i32),
                    Some(action)
                );
                assert_eq!(
                    panel.click((362. * scale) as i32, (40. * scale) as i32),
                    Some(Action::Close)
                );
                crate::test_image(&frame, &format!("{name}{scale}"));
                let (local_x, local_y) =
                    panel.content_point(((393. * scale) as i32, (88. * scale) as i32));
                assert_eq!(panel.click(local_x, local_y), Some(Action::Close));
                assert_eq!(frame.pixel(1, 1).unwrap().alpha(), 0);
                if tab == Tab::Looks && scale == 1. {
                    assert_eq!(panel.click(24, 105), None);
                }
                model.settings.who = Character::Juzi;
                let cat = panel.paint(&fonts, &mut art, &model, scale);
                assert_eq!(cat.pixel(1, 1).unwrap().alpha(), 0);
                assert_eq!(cat.width(), frame.width());
                assert_eq!(cat.height(), frame.height());
                assert!(
                    frame
                        .pixels()
                        .iter()
                        .zip(cat.pixels())
                        .filter(|(a, b)| (a.alpha() > 128) != (b.alpha() > 128))
                        .count()
                        > 2000
                );
                crate::test_image(&cat, &format!("cat-{name}{scale}"));
                model.settings.who = Character::Xingling;
                if tab == Tab::Monitor
                    && scale == 1.5
                    && std::env::var_os("DESKLING_PREVIEW_DIR").is_some()
                {
                    let mut themes = Canvas::new(&fonts, scale, W * 2., H);
                    themes.image(0., 0., &frame);
                    themes.image(W, 0., &cat);
                    crate::test_image(&themes.img, "themes");
                    panel.point(545, 57, 0.5);
                    panel.tick(0.7, 0.);
                    crate::test_image(&panel.paint(&fonts, &mut art, &model, scale), "fold");
                    panel.point(319, 292, 1.);
                    panel.tick(1.2, 0.);
                    let hover = panel.paint(&fonts, &mut art, &model, scale);
                    crate::test_image(&hover, "history");
                    panel.leave(false);
                    model.monitor.metric = 1;
                    crate::test_image(&panel.paint(&fonts, &mut art, &model, scale), "ram");
                    model.monitor.metric = 4;
                    let mut demo = Canvas::new(&fonts, scale, 924., 566.);
                    for (i, p) in demo
                        .img
                        .data_mut()
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .enumerate()
                    {
                        let x = (i % 1386) as f32 / 1386.;
                        let y = (i / 1386) as f32 / 849.;
                        let light =
                            |a: f32, b: f32| (-((x - a).powi(2) + (y - b).powi(2)) * 6.).exp();
                        let blue = light(0.96, 0.88);
                        let violet = light(0.57, 0.28);
                        *p = [
                            (23. + 57. * violet + 12. * blue) as u8,
                            (32. + 47. * violet + 63. * blue) as u8,
                            (65. + 76. * violet + 68. * blue) as u8,
                            255,
                        ];
                    }
                    for _ in 0..150 {
                        let (x, y, r) =
                            (noise() as f32 * 924., noise() as f32 * 566., noise() as f32);
                        if r > 0.95 {
                            demo.star(x, y, 4., 0xffdf9b)
                        } else {
                            demo.dot(x, y, 0.35 + 0.87 * r, 0xa3bce4)
                        }
                    }
                    demo.image(28., 25., &frame);
                    let girl = art.render(
                        Character::Xingling,
                        Scene::Idle(Act::Drink),
                        606,
                        Pose {
                            turn: -0.39,
                            nod: 0.1,
                            eye_x: -0.4,
                            eye_y: 0.1,
                            open: 1.,
                            ..Default::default()
                        },
                    );
                    demo.image(492., 112., &girl);
                    crate::test_image(&demo.img, "deskling");
                }
            }
        }
    }
}

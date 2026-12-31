use crate::{
    metrics::Sample,
    motion::Pose,
    paint::*,
    portrait::{Character, Portrait, Scene},
    state::{Cleanup, Model, Monitor, PAGE, Tab},
};
use tiny_skia::Pixmap;

pub const W: f32 = 406.;
pub const H: f32 = 436.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Tab(Tab),
    Close,
    Metric(usize),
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
    hits: Vec<([f32; 4], Action)>,
    scale: f32,
}
impl Panel {
    pub fn click(&self, x: i32, y: i32) -> Option<Action> {
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        self.hits.iter().rev().find_map(|&([l, t, w, h], a)| {
            (x >= l && x < l + w && y >= t && y < t + h).then_some(a)
        })
    }
    fn hit(&mut self, r: [f32; 4], a: Action) {
        self.hits.push((r, a))
    }
    pub fn paint(&mut self, fonts: &Fonts, art: &mut Portrait, m: &Model, scale: f32) -> Pixmap {
        self.scale = scale;
        self.hits.clear();
        let mut c = Canvas::new(fonts, scale, W, H);
        for i in (1..=8).rev() {
            let n = i as f32;
            c.shade(
                [9. - n, 9. - n, W - 18. + 2. * n, H - 20. + 2. * n],
                20. + n,
                0x172545,
                4,
            );
        }
        c.rect([8., 6., 390., 416.], 20., 0xd0d8ee);
        c.rect([9., 7., 388., 414.], 19., 0xfafbff);
        c.rect([21., 19., 317., 39.], 13., 0xeff2f9);
        for (i, (tab, label, left, width)) in [
            (Tab::Monitor, "系统监控", 24., 105.),
            (Tab::Clean, "开发清理", 131., 108.),
            (Tab::Looks, "形象", 241., 94.),
        ]
        .into_iter()
        .enumerate()
        {
            let active = m.tab == tab;
            let area = [left, 22., width, 33.];
            if active {
                c.shade([left, 23., width, 33.], 10., 0x284560, 25);
                c.rect(area, 10., WHITE);
            }
            let ink = if active { ACCENT } else { MUTED };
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
                _ => c.star(x + 7., 38., 9., ink),
            }
            c.text(x + 23., 38., label, 14., ink, active);
            self.hit(area, Action::Tab(tab))
        }
        c.stroke(&[(356., 39.), (370., 39.)], 2., MUTED);
        self.hit([342., 16., 42., 42.], Action::Close);
        match m.tab {
            Tab::Monitor => self.monitor(&mut c, &m.monitor),
            Tab::Looks => self.looks(&mut c, art, m),
            Tab::Clean => self.cleanup(&mut c, &m.clean),
        }
        c.img
    }
    fn monitor(&mut self, c: &mut Canvas, mon: &Monitor) {
        let status = match mon.state {
            Scene::Memory | Scene::Busy => 0xd0852c,
            _ => TEAL,
        };
        c.dot(32., 82., 4., status);
        c.text(45., 82., mon.status(), 14., FG, true);
        c.right(377., 82., "最近 60 秒", 12., MUTED, false);
        let sample = mon.data.back();
        let labels = ["CPU", "内存", "磁盘读写", "网络下载"];
        for (i, color) in [0x605cda, 0x078882, 0xbd6a20, 0x347cc6]
            .into_iter()
            .enumerate()
        {
            let t = 101. + i as f32 * 54.;
            let active = i == mon.metric;
            let rect = [22., t, 362., 49.];
            c.rect(rect, 12., if active { 0xedeeff } else { WHITE });
            if active {
                c.rect([22., t + 14., 3., 21.], 1.5, color);
            }
            self.hit(rect, Action::Metric(i));
            c.text(36., t + 24., labels[i], 14., FG, true);
            let read = |s: &Sample| match i {
                0 => Some(s.cpu as f64),
                1 => Some(s.memory as f64),
                2 => s.disk_ok.then_some(s.read + s.write),
                _ => s.network_ok.then_some(s.download),
            };
            let max = if i < 2 {
                100.
            } else {
                mon.data.iter().filter_map(read).fold(1024., f64::max) * 1.12
            };
            let left = 106.;
            let end = 269.;
            c.stroke(&[(left, t + 38.), (end, t + 38.)], 0.9, LINE);
            let mut path = Vec::new();
            for (j, s) in mon.data.iter().enumerate() {
                if let Some(v) = read(s) {
                    let x = end - (mon.data.len() - j - 1) as f32 * (end - left) / 59.;
                    let y = t + 37. - (v / max).clamp(0., 1.) as f32 * 27.;
                    path.push((x, y));
                    c.shade([x - 1.4, y, 2.8, t + 38. - y], 0., color, 18);
                } else {
                    c.stroke(&path, 1.65, color);
                    path.clear()
                }
            }
            c.stroke(&path, 1.65, color);
            if let Some(&(x, y)) = path.last() {
                c.dot(x, y, 2.65, color)
            }
            let value = sample
                .and_then(read)
                .map(|v| if i < 2 { format!("{v:.0}%") } else { speed(v) })
                .unwrap_or_else(|| "—".into());
            c.right(
                372.,
                t + 24.,
                &value,
                if i < 2 { 17. } else { 13. },
                color,
                true,
            );
        }
        c.rect([22., 325., 362., 82.], 13., PALE);
        let Some(s) = sample else {
            c.center(203., 366., "等待首次采样…", 13., MUTED, false);
            return;
        };
        if mon.metric < 2 {
            let cpu = mon.metric == 0;
            let title = if cpu {
                "CPU 占用较高的进程".into()
            } else {
                format!("内存已用 {} / {}", bytes(s.used), bytes(s.total))
            };
            c.text(36., 343., &title, 12.5, MUTED, true);
            for n in 0..2 {
                let item = if cpu {
                    s.top_cpu.get(n).map(|(name, v)| (name, format!("{v:.1}%")))
                } else {
                    s.top_memory.get(n).map(|(name, v)| (name, bytes(*v)))
                };
                if let Some((name, value)) = item {
                    let y = 367. + n as f32 * 22.;
                    let text = c.elide(name, 233., 13.);
                    c.text(36., y, &text, 13., FG, false);
                    c.right(370., y, &value, 13., FG, true);
                }
            }
        } else {
            let (ok, rows) = if mon.metric == 2 {
                (s.disk_ok, [("读取", s.read), ("写入", s.write)])
            } else {
                (s.network_ok, [("下载", s.download), ("上传", s.upload)])
            };
            if !ok {
                c.center(203., 365., "当前计数器不可用", 14., MUTED, false);
                return;
            }
            for (i, (k, v)) in rows.into_iter().enumerate() {
                let x = 42. + i as f32 * 176.;
                c.text(x, 348., k, 13., MUTED, false);
                c.text(x, 379., &speed(v), 19., FG, true);
            }
            c.rect([202., 343., 1., 45.], 0., LINE);
        }
    }

    fn looks(&mut self, c: &mut Canvas, art: &mut Portrait, m: &Model) {
        c.text(26., 85., "桌面伙伴", 15., FG, true);
        for (i, who) in [Character::Xingling, Character::Juzi]
            .into_iter()
            .enumerate()
        {
            let x = 23. + i as f32 * 185.;
            let active = who == m.settings.who;
            let box_ = [x, 104., 175., 172.];
            c.rect(box_, 16., if active { ACCENT } else { LINE });
            c.rect(
                [x + 2., 106., 171., 168.],
                14.,
                if i == 0 { 0xebeefe } else { 0xfff3e2 },
            );
            c.dot(x + 87., 177., 60., if i == 0 { 0xd1dcfa } else { 0xffe6bd });
            let pic = art.render(
                who,
                Scene::Normal,
                (132. * self.scale).round() as u32,
                Pose {
                    open: 1.,
                    ..Default::default()
                },
            );
            c.image(x + 21.5, 110., &pic);
            c.center(
                x + 87.,
                257.,
                who.name(),
                15.,
                if active { ACCENT } else { FG },
                true,
            );
            if active {
                mark(c, x + 155., 124., true)
            }
            self.hit(box_, Action::Character(who));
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
        c.text(125., 387., "暂停跟随和负载提醒", 12., MUTED, false);
        let on = m.settings.quiet;
        c.rect(
            [334., 375., 45., 24.],
            12.,
            if on { ACCENT } else { 0xcbd4e3 },
        );
        c.dot(if on { 367. } else { 346. }, 387., 9., WHITE);
        self.hit([23., 365., 360., 42.], Action::Quiet);
    }

    fn button(&mut self, c: &mut Canvas, r: [f32; 4], s: &str, a: Action, filled: bool) {
        c.rect(r, 10., if filled { ACCENT } else { LILAC });
        c.center(
            r[0] + r[2] * 0.5,
            r[1] + r[3] * 0.5,
            s,
            13.5,
            if filled { WHITE } else { ACCENT },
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
            c.dot(203., 178., 37., LILAC);
            c.star(203., 178., 20., ACCENT);
            c.center(203., 251., &state.note, 14., FG, true);
            self.button(c, [108., 345., 190., 40.], "取消", Action::Cancel, false);
            return;
        }
        let Some(root) = &state.root else {
            c.dot(203., 129., 42., LILAC);
            c.rect([179., 113., 22., 17.], 5., 0x9b9fe9);
            c.rect([179., 119., 49., 29.], 5., ACCENT);
            c.star(205., 133., 9., 0xffdc86);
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
            c.dot(203., 168., 34., LILAC);
            c.star(203., 167., 17., ACCENT);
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
            c.rect([23., y, 359., 43.], 8., if on { LILAC } else { PALE });
            mark(c, 44., y + 21., on);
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
fn mark(c: &mut Canvas, x: f32, y: f32, on: bool) {
    c.rect(
        [x - 9., y - 9., 18., 18.],
        6.,
        if on { ACCENT } else { 0xbdc7db },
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
            model.monitor.feed(Sample {
                cpu: (10.
                    + noise() * 16.
                    + peak(18., 5.) * 49.
                    + peak(34., 3.) * 45.
                    + peak(51., 6.) * 24.) as f32,
                memory: 57. + (i as f32 * 0.15).cos() * 3.8 + noise() as f32 * 3.,
                disk_ok: true,
                network_ok: true,
                download: (noise() * 0.19 + peak(16., 9.) + peak(44., 5.) + peak(55., 6.) * 0.5)
                    * 8e6,
                read: (noise() * 0.24 + peak(13., 2.) + peak(17., 3.) + peak(40., 3.)) * 49e6,
                write: 1000000.,
                top_cpu: vec![("studio.exe".into(), 6.2), ("editor.exe".into(), 4.1)],
                ..Default::default()
            });
        }
        let mut panel = Panel::default();
        for scale in [1., 1.5] {
            for (tab, name, action, point) in [
                (Tab::Monitor, "monitor", Action::Metric(2), (200., 230.)),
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
                if tab == Tab::Monitor
                    && scale == 1.5
                    && std::env::var_os("DESKLING_PREVIEW_DIR").is_some()
                {
                    let mut demo = Canvas::new(&fonts, scale, 862., 496.);
                    for (i, p) in demo
                        .img
                        .data_mut()
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .enumerate()
                    {
                        let x = (i % 1293) as f32 / 1293.;
                        let y = (i / 1293) as f32 / 744.;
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
                            (noise() as f32 * 862., noise() as f32 * 496., noise() as f32);
                        if r > 0.95 {
                            demo.star(x, y, 4., 0xffdf9b)
                        } else {
                            demo.dot(x, y, 0.35 + 0.87 * r, 0xa3bce4)
                        }
                    }
                    demo.image(33., 33., &frame);
                    let girl = art.render(
                        Character::Xingling,
                        Scene::Normal,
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
                    demo.image(435., 61., &girl);
                    crate::test_image(&demo.img, "deskling");
                }
            }
        }
    }
}

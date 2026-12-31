use super::*;
use crate::gpu::Gpu;
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Point, SpreadMode, Transform,
};

const RAM: Ink = 0x087d72;
const VRAM: Ink = 0x6846c5;
const ROWS: [(usize, &str, Ink); 4] = [
    (0, "CPU", 0x535bcc),
    (4, "GPU", VRAM),
    (2, "磁盘读写", 0xb85c17),
    (3, "网络下载", 0x296ab8),
];

// Two rows fit inside the usual window. Larger workstations grow by a
// row at a time, with the same work-area scaling as the other tabs.
const TEMP_STEP: f32 = 21.;
pub(super) fn extra_height(count: usize) -> f32 {
    count.div_ceil(3).saturating_sub(2) as f32 * TEMP_STEP
}

fn gpu_label(name: &str) -> &str {
    let short = name
        .trim_end_matches(" Laptop GPU")
        .trim_end_matches(" Graphics");
    for prefix in [
        "NVIDIA GeForce ",
        "AMD Radeon(TM) ",
        "AMD Radeon ",
        "Intel(R) ",
    ] {
        if let Some(model) = short.strip_prefix(prefix) {
            return model;
        }
    }
    short
}

// Values are rendered in binary units, including cards whose used and total
// amounts straddle a unit boundary (e.g. 671 MiB / 7.7 GiB).
fn capacity(n: u64) -> String {
    let (size, unit) = if n >= 1 << 40 {
        (1u64 << 40, "TiB")
    } else if n >= 1 << 30 {
        (1 << 30, "GiB")
    } else {
        (1 << 20, "MiB")
    };
    let value = n as f64 / size as f64;
    if value >= 100. || value == 0. {
        format!("{value:.0} {unit}")
    } else if value < 0.05 {
        format!("<0.1 {unit}")
    } else {
        format!("{value:.1} {unit}")
    }
}

#[derive(Debug, PartialEq)]
struct Memory {
    used: Option<u64>,
    total: Option<u64>,
    available: Option<u64>,
}
impl Memory {
    fn system(s: Option<&Sample>) -> Self {
        let available = s.and_then(Sample::available);
        Self {
            used: s.filter(|_| available.is_some()).map(|s| s.used),
            total: s.map(|s| s.total).filter(|&n| n > 0),
            available,
        }
    }
    fn dedicated(g: &Gpu) -> Self {
        let total = g.capacity.filter(|&n| n > 0);
        Self {
            used: g.used,
            total,
            available: total.zip(g.used).and_then(|(n, u)| n.checked_sub(u)),
        }
    }
    fn percent(&self) -> Option<f32> {
        self.used
            .zip(self.total)
            .map(|(u, t)| 100. * u as f32 / t as f32)
    }
}

fn value(s: &Sample, mon: &Monitor, i: usize) -> Option<f64> {
    match i {
        0 => Some(s.cpu as f64),
        1 => s.available().map(|_| s.used as f64),
        2 => s.disk_ok.then_some(s.read + s.write),
        3 => s.network_ok.then_some(s.download),
        4 => mon.gpu(s)?.usage.map(f64::from),
        _ => mon.gpu(s)?.used.map(|b| b as f64),
    }
}

fn label(i: usize, v: f64) -> String {
    match i {
        1 | 5 => capacity(v as u64),
        2 | 3 => speed(v),
        _ => format!("{v:.1}%"),
    }
}

// Small line icons keep the labels identifiable without relying on color.
fn icon(c: &mut Canvas, x: f32, y: f32, i: usize, color: Ink) {
    let line = |c: &mut Canvas, pts: &[(f32, f32)]| {
        let pts: Vec<_> = pts.iter().map(|&(a, b)| (x + a, y + b)).collect();
        c.stroke(&pts, 1.45, color)
    };
    match i {
        1 | 5 => {
            c.rect([x - 8., y - 5.5, 16., 10.], 2., color);
            for a in [-5., 0., 5.] {
                c.rect([x + a - 1.4, y - 3., 2.8, 4.6], 0.6, WHITE);
            }
            for a in [-6., -3., 0., 3., 6.] {
                c.rect([x + a - 0.7, y + 3., 1.4, 3.], 0.5, color)
            }
        }
        0 => {
            c.rect([x - 5.5, y - 5.5, 11., 11.], 2., color);
            c.rect([x - 3., y - 3., 6., 6.], 1., WHITE);
            for side in [-1., 1.] {
                for d in [-3.5, 0., 3.5] {
                    line(c, &[(side * 5., d), (side * 7., d)]);
                    line(c, &[(d, side * 5.), (d, side * 7.)]);
                }
            }
        }
        4 => {
            c.rect([x - 8., y - 5.5, 16., 10.], 2.5, color);
            for d in [-3.5, 3.5] {
                c.dot(x + d, y - 0.5, 2.8, WHITE);
                c.dot(x + d, y - 0.5, 1.3, color)
            }
            line(c, &[(-5., 6.5), (2., 6.5)])
        }
        2 => {
            line(
                c,
                &[
                    (-7., 1.),
                    (-4.5, -5.),
                    (4.5, -5.),
                    (7., 1.),
                    (-7., 1.),
                    (-7., 5.),
                    (7., 5.),
                    (7., 1.),
                ],
            );
            c.dot(x + 4., y + 3., 0.9, color);
        }
        _ => {
            line(c, &[(0., -7.), (0., 2.)]);
            line(c, &[(-4., -1.), (0., 3.), (4., -1.)]);
            line(c, &[(-7., 3.), (-7., 6.), (7., 6.), (7., 3.)]);
        }
    }
}

// A raised tab holds the label. The lower edge curls up into the live graph.
fn plaque(c: &mut Canvas, scale: f32, [x, y, w, h]: [f32; 4], tint: Ink, edge: Ink, active: bool) {
    let mut p = PathBuilder::new();
    p.move_to(0., 22.);
    p.quad_to(0., 0., 22., 0.);
    p.line_to(80., 0.);
    p.cubic_to(99., 0., 96., 7., 111., 7.);
    p.line_to(w - 16., 7.);
    p.quad_to(w, 7., w, 23.);
    p.line_to(w, h - 22.);
    p.quad_to(w, h, w - 22., h);
    p.line_to(14., h);
    p.quad_to(0., h, 0., h - 14.);
    p.close();
    let path = p.finish().unwrap();
    let rgb = |v: Ink, a| Color::from_rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, a);
    let tr = Transform::from_row(scale, 0., 0., scale, x * scale, y * scale);
    let fill = Paint {
        shader: LinearGradient::new(
            Point::from_xy(0., 0.),
            Point::from_xy(w * 0.65, h),
            vec![
                GradientStop::new(0., rgb(tint, 255)),
                GradientStop::new(0.6, rgb(tint, 118)),
                GradientStop::new(1., rgb(WHITE, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap(),
        ..Default::default()
    };
    c.img.fill_path(&path, &fill, FillRule::Winding, tr, None);
    let mut line = Paint::default();
    line.set_color(rgb(edge, if active { 220 } else { 65 }));
    c.img.stroke_path(
        &path,
        &line,
        &tiny_skia::Stroke {
            width: if active { 1.5 } else { 0.9 },
            ..Default::default()
        },
        tr,
        None,
    );
    let mut wave = PathBuilder::new();
    wave.move_to(w - 111., h - 0.8);
    wave.cubic_to(w - 72., h - 0.8, w - 50., h - 30., w - 1., h - 24.);
    wave.quad_to(w - 1., h - 0.8, w - 22., h - 0.8);
    wave.close();
    line.set_color(rgb(tint, 110));
    c.img
        .fill_path(&wave.finish().unwrap(), &line, FillRule::Winding, tr, None);
}

impl Panel {
    fn metric_ink(&self, i: usize, default: Ink) -> Ink {
        match (self.who, i) {
            (Character::Juzi, 0) => 0xa6501b,
            (Character::Juzi, 4) => self.accent(),
            _ => default,
        }
    }

    pub(super) fn monitor(&mut self, c: &mut Canvas, mon: &Monitor, who: Character) {
        let status = match mon.state {
            Load::Memory | Load::Cpu | Load::Gpu => 0xd0852c,
            _ if mon.discontinued => MUTED,
            _ => TEAL,
        };
        let has_temps = !mon.temperatures.is_empty();
        let (card_y, card_h, rows_y, rows_h) = if has_temps {
            (93., 82., 181., 108.)
        } else {
            (101., 99., 207., 126.)
        };
        let status_y = (58. + card_y) * 0.5;
        crate::status::emblem(c, who, 35., status_y, 11.5);
        c.text(53., status_y, who.name(), 13., FG, true);
        c.dot(90., status_y, 2.4, status);
        c.text(100., status_y, mon.status(), 12.8, status, true);
        c.stroke(&[(194., status_y), (236., status_y)], 0.9, LINE);
        c.star(245., status_y, 5., 0xe7b461);
        c.stroke(&[(254., status_y), (298., status_y)], 0.9, LINE);
        c.right(380., status_y, "最近 60 秒", 11.8, MUTED, false);
        let sample = mon.data.back();
        let current = sample.and_then(|s| mon.gpu(s));
        let vram = current.filter(|g| g.used.is_some() || g.capacity.is_some());
        self.memory_card(
            c,
            mon,
            who,
            1,
            [
                22.,
                card_y,
                if vram.is_some() { 177. } else { 362. },
                card_h,
            ],
            Memory::system(sample),
        );
        if let Some(g) = vram {
            self.memory_card(
                c,
                mon,
                who,
                5,
                [207., card_y, 177., card_h],
                Memory::dedicated(g),
            );
        }

        let step = rows_h / if current.is_some() { 4. } else { 3. };
        c.rect([22., rows_y, 362., rows_h], 12., WHITE);
        for (j, (i, title, color)) in ROWS
            .into_iter()
            .filter(|r| r.0 != 4 || current.is_some())
            .enumerate()
        {
            let color = self.metric_ink(i, color);
            let top = rows_y + j as f32 * step;
            let y = top + step * 0.5;
            let r = [22., top, 362., step];
            if mon.metric == i {
                c.shade(r, 10., color, 22);
                c.rect([22., y - 8., 3., 16.], 1.5, color)
            }
            self.hit(r, Action::Metric(i));
            icon(c, 39., y, i, color);
            c.text(54., y, title, 12.8, FG, true);
            self.chart(c, mon, i, [119., y - 8., 156., 16.], color);
            let reading = sample
                .and_then(|s| value(s, mon, i))
                .map(|v| label(i, v))
                .unwrap_or_else(|| "—".into());
            c.right(
                372.,
                y,
                &reading,
                if i == 0 || i == 4 { 15. } else { 12.6 },
                color,
                true,
            );
        }
        if has_temps {
            self.temperatures(c, mon);
        }
        self.detail(c, mon, current, 340. + extra_height(mon.temperatures.len()));
    }

    fn memory_card(
        &mut self,
        c: &mut Canvas,
        mon: &Monitor,
        who: Character,
        i: usize,
        area: [f32; 4],
        m: Memory,
    ) {
        let [x, y, w, h] = area;
        let title = if i == 1 {
            "系统内存"
        } else {
            "专用显存"
        };
        let (color, bg) = match (who, i) {
            (Character::Xingling, 1) => (0x325eb2, 0xcce4ff),
            (Character::Xingling, _) => (VRAM, 0xe0d7ff),
            (Character::Juzi, 1) => (0xa6501b, 0xffdfab),
            (Character::Juzi, _) => (RAM, 0xbdefeb),
        };
        self.hit(area, Action::Metric(i));
        plaque(c, self.scale, area, bg, color, mon.metric == i);
        self.pointer.light(c, area, Action::Metric(i), self.scale);
        let title_y = y + h * 0.18;
        icon(c, x + 19., title_y, i, color);
        c.text(x + 33., title_y, title, 13., color, true);
        if let Some(v) = m.percent() {
            c.right(
                x + w - 12.,
                title_y + 2.,
                &format!("{v:.0}%"),
                13.,
                color,
                true,
            );
        }
        let text = match (m.used, m.total) {
            (Some(u), Some(t)) => format!("{} / {}", capacity(u), capacity(t)),
            (Some(u), None) => format!("已用 {}", capacity(u)),
            (None, Some(t)) => format!("总量 {}", capacity(t)),
            _ => "正在采集…".to_owned(),
        };
        let fs = (15.5 * ((w - 24.) / c.width(&text, 15.5, true)).min(1.)).max(11.);
        c.text(x + 12., y + h * 0.445, &text, fs, FG, true);
        if let Some(percent) = m.percent() {
            let bar_y = y + h * 0.605;
            c.shade([x + 12., bar_y, w - 24., 5.], 2.5, color, 31);
            let fill = (w - 24.) * (percent / 100.).clamp(0., 1.);
            if fill > 0. {
                c.rect([x + 12., bar_y, fill, 5.], 2.5, color);
                let tip = x + 12. + fill;
                c.dot(tip, bar_y + 2.5, 4.5, WHITE);
                c.dot(tip, bar_y + 2.5, 3.5, color);
                c.dot(tip, bar_y + 2.5, 1.8, 0xffdf8d);
            }
        }
        let hint = match m.available {
            Some(free) => format!(
                "{} {}",
                if i == 1 { "可用" } else { "剩余" },
                capacity(free)
            ),
            None if m.used.is_none() && m.total.is_some() => "暂无用量读数".into(),
            None if m.used.is_some() && m.total.is_none() => "暂无容量读数".into(),
            _ => String::new(),
        };
        let hint_y = y + h * 0.82;
        c.text(x + 12., hint_y, &hint, 11.6, MUTED, false);
        if m.used.is_some() {
            self.chart(c, mon, i, [x + 108., hint_y - 7., w - 120., 14.], color);
        }
    }
    fn chart(&mut self, c: &mut Canvas, mon: &Monitor, i: usize, rect: [f32; 4], color: Ink) {
        let [x, y, w, h] = rect;
        let base = y + h;
        let dx = w / 59.;
        let max = match i {
            0 | 4 => 100.,
            1 => mon.data.back().map_or(1., |s| s.total.max(1) as f64),
            5 => mon
                .data
                .back()
                .and_then(|s| mon.gpu(s)?.capacity)
                .map_or_else(|| peak(mon, i), |n| n.max(1) as f64),
            _ => peak(mon, i),
        };
        let mut points = Vec::with_capacity(60);
        c.stroke(&[(x, base), (x + w, base)], 0.8, LINE);
        let picked = self.pointer.pos.and_then(|(px, py)| {
            if px >= x - 2. && px <= x + w + 2. && py >= y - 4. && py <= base + 4. {
                Some((((x + w - px) / dx).round() as usize).min(mon.data.len().saturating_sub(1)))
            } else {
                None
            }
        });
        self.pointer
            .inspectable
            .push([x - 2., y - 4., w + 4., h + 8.]);
        for (j, s) in mon.data.iter().enumerate() {
            let age = mon.data.len() - 1 - j;
            let Some(v) = value(s, mon, i) else {
                c.stroke(&points, 1.55, color);
                points.clear();
                continue;
            };
            let px = x + w - age as f32 * dx;
            let dy = (v / max).clamp(0., 1.) as f32 * h;
            points.push((px, base - dy));
            c.shade([px - dx * 0.5, base - dy, dx + 0.08, dy], 0., color, 22);
            if Some(age) == picked {
                self.tooltip = Some((
                    px,
                    base - dy,
                    format!(
                        "{}   {}",
                        if age == 0 {
                            "现在".into()
                        } else {
                            format!("{age} 秒前")
                        },
                        label(i, v)
                    ),
                    color,
                ));
                c.stroke(&[(px, y - 2.), (px, base + 1.)], 1., MUTED);
            }
        }
        c.stroke(&points, 1.55, color);
        if let Some(&(px, py)) = points.last() {
            c.dot(px, py, 2.2, color);
        }
    }

    pub(super) fn inspect(&mut self, c: &mut Canvas) {
        if let Some((x, y, text, color)) = self.tooltip.take() {
            c.dot(x, y, 4., WHITE);
            c.dot(x, y, 2.8, color);
            let text = c.elide(&text, 345., 12.);
            let w = (c.width(&text, 12., true) + 20.).min(378.);
            let left = (x - w / 2.).clamp(14., 392. - w);
            c.shade([left, y - 35., w, 26.], 7., 0x122042, 245);
            c.center(left + w / 2., y - 22., &text, 12., WHITE, true);
        }
    }
    fn temperatures(&mut self, c: &mut Canvas, mon: &Monitor) {
        let readings = &mon.temperatures;
        let rows = readings.len().div_ceil(3);
        let columns = readings.len().div_ceil(rows);
        let h = if rows == 1 { 41. } else { TEMP_STEP };
        let mut gpu = 0;
        for (i, sensor) in readings.iter().enumerate() {
            let row = i / columns;
            let cols = columns.min(readings.len() - row * columns);
            let w = 366. / cols as f32;
            let x = 22. + (i % columns) as f32 * w;
            let y = 294. + row as f32 * h + h * 0.5;
            let color = match sensor.kind {
                Kind::Cpu => self.metric_ink(0, ROWS[0].2),
                Kind::Gpu => self.metric_ink(4, VRAM),
                Kind::Disk => ROWS[2].2,
            };
            let value = format!("{:.0}°C", sensor.celsius);
            let name_w = w - 29. - c.width(&value, 12.5, true);
            let name = if sensor.kind == Kind::Gpu {
                gpu += 1;
                let short = gpu_label(&sensor.name);
                if short.is_empty()
                    || c.width(short, 11.8, false) > name_w
                    || readings.iter().any(|s| {
                        s.kind == Kind::Gpu
                            && s.gpu_id != sensor.gpu_id
                            && gpu_label(&s.name) == short
                    })
                {
                    format!("GPU {gpu}")
                } else {
                    short.into()
                }
            } else {
                c.elide(&sensor.name, name_w, 11.8)
            };
            let area = [x, y - h * 0.5, w - 4., h - 1.];
            self.pointer.inspectable.push(area);
            let hovered = self.pointer.pos.is_some_and(|(px, py)| {
                px >= x && px < x + area[2] && py >= area[1] && py < area[1] + area[3]
            });
            c.shade(
                area,
                if rows == 1 { 11. } else { 6. },
                color,
                if hovered { 35 } else { 15 },
            );
            c.text(x + 9., y, &name, 11.8, FG, false);
            c.right(x + w - 13., y, &value, 12.5, color, true);
            if hovered {
                let text = format!("{}   {:.1}°C", sensor.name, sensor.celsius);
                self.tooltip = Some((x + area[2] / 2., area[1], text, color));
            }
        }
    }

    fn detail(&mut self, c: &mut Canvas, mon: &Monitor, current: Option<&Gpu>, top: f32) {
        let sample = mon.data.back();
        let bg = if self.who == Character::Juzi {
            0xe7f6f0
        } else {
            PALE
        };
        c.rect([22., top, 362., 68.], 20., bg);
        let Some(s) = sample else {
            c.center(203., top + 34., "等待首次采样…", 13., MUTED, false);
            return;
        };
        if mon.metric >= 4
            && let Some(g) = current
        {
            let many = s.gpus.len() > 1;
            let width = if many { 241. } else { 330. };
            let size = (12.95 * width / c.width(&g.name, 13., false).max(1.)).clamp(10.5, 13.);
            let name = c.elide(&g.name, width, size);
            c.text(35., top + 17., &name, size, FG, false);
            if many {
                let index = s.gpus.iter().position(|item| item.id == g.id).unwrap_or(0);
                self.button(
                    c,
                    [283., top + 4., 91., 26.],
                    &format!("显卡 {}/{} ›", index + 1, s.gpus.len()),
                    Action::NextGpu,
                    false,
                );
            }
            let (rate, vram) = (maximum(mon, 4), maximum(mon, 5));
            if rate.is_none() && vram.is_none() {
                c.text(
                    35.,
                    top + 49.,
                    "当前驱动未提供实时占用读数",
                    12.,
                    MUTED,
                    false,
                );
            }
            if let Some(v) = rate {
                c.text(
                    35.,
                    top + 49.,
                    &format!("GPU 峰值  {}", label(4, v)),
                    12.5,
                    self.metric_ink(4, VRAM),
                    true,
                );
            }
            if let Some(v) = vram {
                c.right(
                    370.,
                    top + 49.,
                    &format!("显存峰值  {}", label(5, v)),
                    12.5,
                    self.metric_ink(4, VRAM),
                    true,
                );
            }
            return;
        }
        if mon.metric < 2 {
            let cpu = mon.metric == 0;
            let title = if cpu {
                "CPU 占用较高的进程"
            } else {
                "内存占用较高的进程"
            };
            c.text(36., top + 12., title, 12.5, MUTED, true);
            if !cpu && let Some(peak) = maximum(mon, 1) {
                c.right(
                    370.,
                    top + 12.,
                    &format!("峰值 {}", label(1, peak)),
                    11.7,
                    RAM,
                    true,
                );
            }
            for n in 0..2 {
                let item = if cpu {
                    s.top_cpu.get(n).map(|(name, v)| (name, format!("{v:.1}%")))
                } else {
                    s.top_memory.get(n).map(|(name, v)| (name, capacity(*v)))
                };
                if let Some((name, value)) = item {
                    let y = top + 33. + n as f32 * 20.;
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
                c.center(203., top + 34., "当前计数器不可用", 14., MUTED, false);
                return;
            }
            for (i, (k, v)) in rows.into_iter().enumerate() {
                let x = 42. + i as f32 * 176.;
                c.text(x, top + 17., k, 13., MUTED, false);
                c.text(x, top + 47., &speed(v), 19., FG, true);
            }
            c.rect([202., top + 10., 1., 47.], 0., LINE);
        }
    }
}

fn peak(mon: &Monitor, i: usize) -> f64 {
    maximum(mon, i).unwrap_or(0.).max(1024.) * 1.12
}
fn maximum(mon: &Monitor, i: usize) -> Option<f64> {
    mon.data
        .iter()
        .filter_map(|s| value(s, mon, i))
        .reduce(f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_and_current_usage_are_independent() {
        let mut card = Gpu {
            capacity: Some(8 << 30),
            ..Default::default()
        };
        let capacity_only = Memory::dedicated(&card);
        assert_eq!(capacity_only.total, Some(8 << 30));
        assert_eq!(capacity_only.percent(), None);
        assert_eq!(capacity_only.available, None);
        card.used = Some(0);
        assert_eq!(Memory::dedicated(&card).percent(), Some(0.));
        card.used = Some(640 << 20);
        assert_eq!(
            Memory::dedicated(&card).available,
            Some((8 << 30) - (640 << 20))
        );
        card.capacity = None;
        let usage_only = Memory::dedicated(&card);
        assert!(usage_only.percent().is_none() && usage_only.available.is_none());
        assert_eq!(capacity(usage_only.used.unwrap()), "640 MiB");
        assert_eq!(capacity(16 << 30), "16.0 GiB");
        assert!(Memory::system(None).percent().is_none());
    }

    #[test]
    fn peaks_follow_selected_card_and_skip_gaps() {
        let mut m = Monitor::default();
        for usage in [Some(31.), Some(72.), None] {
            m.feed(Sample {
                gpus: vec![
                    Gpu {
                        id: 7,
                        usage: Some(9.),
                        capacity: Some(1 << 30),
                        ..Default::default()
                    },
                    Gpu {
                        id: 8,
                        usage,
                        used: Some(2 << 30),
                        capacity: Some(8 << 30),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            });
        }
        assert_eq!(maximum(&m, 4), Some(72.));
        assert_eq!(maximum(&m, 5), Some((2u64 << 30) as f64));
        assert_eq!(value(m.data.back().unwrap(), &m, 4), None);
        m.next_adapter();
        assert_eq!(maximum(&m, 4), Some(9.));
        assert_eq!(maximum(&m, 5), None);
    }
}

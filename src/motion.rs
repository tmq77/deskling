//! Deformation channels for the embedded Xingling rig. The byte ranges and
//! parameter axes belong to this specific model, not a general MOC3 importer.
use crate::drag::Response;
use serde::Deserialize;

const MOC: &[u8] = include_bytes!("../assets/xingling.moc3");
const INDEX: &str = include_str!("../assets/xingling.json");

#[derive(Deserialize)]
struct Index {
    layers: Vec<Binding>,
}

#[derive(Deserialize)]
struct Binding {
    id: String,
    axes: Vec<(usize, Vec<f32>)>,
    n: usize,
    ptr: usize,
}

struct Surface {
    axes: Vec<(usize, Vec<f32>)>,
    frames: Vec<Vec<f32>>,
    values: Vec<f32>,
    columns: usize,
}

impl Surface {
    fn new(layer: Binding, columns: usize) -> Self {
        let count: usize = layer.axes.iter().map(|(_, keys)| keys.len()).product();
        let stride = (layer.n * 4).next_multiple_of(64);
        let mut frames: Vec<Vec<f32>> = (0..count)
            .map(|i| {
                let offset = layer.ptr + i * stride;
                MOC[offset..offset + layer.n * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&f| f32::from_le_bytes(f) * 1024.)
                    .collect()
            })
            .collect();
        let mut neutral = 0;
        let mut stride = 1;
        for (p, keys) in &layer.axes {
            let value = if matches!(*p, 4 | 5) { 1. } else { 0. };
            neutral += stride * keys.iter().position(|k| *k == value).unwrap();
            stride *= keys.len();
        }
        let rest = frames[neutral].clone();
        for f in &mut frames {
            for (v, b) in f.iter_mut().zip(&rest) {
                *v -= b
            }
        }
        Self {
            axes: layer.axes,
            frames,
            values: vec![0.; layer.n],
            columns,
        }
    }

    fn animate(&mut self, params: &[f32; 8]) {
        let mut active = [(0, 1.); 32];
        let (mut len, mut stride) = (1, 1);
        for (param, keys) in &self.axes {
            let v = params[*param].clamp(keys[0], keys[keys.len() - 1]);
            let k = keys.partition_point(|x| *x < v).saturating_sub(1);
            let f = (v - keys[k]) / (keys[k + 1] - keys[k]);
            for i in 0..len {
                let (idx, weight) = active[i];
                active[i] = (idx + k * stride, weight * (1. - f));
                active[i + len] = (idx + (k + 1) * stride, weight * f);
            }
            len *= 2;
            stride *= keys.len();
        }
        self.values.fill(0.);
        for &(i, w) in &active[..len] {
            if w != 0. {
                for (v, d) in self.values.iter_mut().zip(&self.frames[i]) {
                    *v += d * w
                }
            }
        }
    }

    fn at(&self, u: f32, v: f32) -> (f32, f32) {
        let nx = self.columns - 1;
        let ny = self.values.len() / self.columns / 2 - 1;
        let x = u.clamp(0., 1.) * nx as f32;
        let y = v.clamp(0., 1.) * ny as f32;
        let i = (x as usize).min(nx - 1);
        let j = (y as usize).min(ny - 1);
        let (a, b) = (x - i as f32, y - j as f32);
        let lerp = |k| {
            let p = (j * self.columns + i) * 2 + k;
            let row = |offset: usize| self.values[offset] * (1. - a) + self.values[offset + 2] * a;
            row(p) * (1. - b) + row(p + 2 * self.columns) * b
        };
        (lerp(0), lerp(1))
    }
}

pub struct Rig {
    head: Surface,
    body: Surface,
    hair: [Surface; 2],
}
impl Rig {
    pub fn load() -> Self {
        assert_eq!(&MOC[..4], b"MOC3");
        let mut data: Index = serde_json::from_str(INDEX).unwrap();
        let mut take = |id: &str, n: usize| {
            let index = data.layers.iter().position(|l| l.id == id).unwrap();
            Surface::new(data.layers.swap_remove(index), n)
        };
        Self {
            head: take("HeadBangsAndBows", 24),
            body: take("DeskAndHoodie", 15),
            hair: [take("PonytailR", 10), take("PonytailL", 10)],
        }
    }
    pub fn update(&mut self, p: &Pose) {
        let params = [
            p.turn * 30.,
            p.nod * 30.,
            p.eye_x,
            p.eye_y,
            p.open,
            p.open,
            p.breath,
            p.swing,
        ];
        for s in [&mut self.head, &mut self.body]
            .into_iter()
            .chain(&mut self.hair)
        {
            s.animate(&params)
        }
    }
    pub fn face(&self, u: f32, v: f32) -> (f32, f32) {
        self.head.at(u, v)
    }
    pub fn body(&self, u: f32, v: f32) -> (f32, f32) {
        self.body.at(u, v)
    }
    pub fn hair(&self, index: usize, u: f32, v: f32) -> (f32, f32) {
        self.hair[index].at(u, v)
    }
}

#[derive(Default)]
struct Spring {
    pos: f32,
    velocity: f32,
}
impl Spring {
    fn step(&mut self, target: f32, dt: f32, k: f32, damping: f32) {
        self.velocity += ((target - self.pos) * k - damping * self.velocity) * dt;
        self.pos += self.velocity * dt;
    }
}

#[derive(Clone, Copy, Default)]
pub struct Pose {
    pub drag: Response,
    pub lag: (f32, f32),
    pub turn: f32,
    pub nod: f32,
    pub eye_x: f32,
    pub eye_y: f32,
    pub open: f32,
    pub breath: f32,
    pub swing: f32,
    pub tilt: f32,
    pub wink: f32,
    pub tap: f32,
    pub time: f32,
}
#[derive(Default)]
pub struct Motion {
    trailing_x: Spring,
    trailing_y: Spring,
    yaw: Spring,
    pitch: Spring,
    gaze_x: Spring,
    gaze_y: Spring,
    tails: Spring,
    last: f32,
    next_blink: f32,
    blink_start: Option<f32>,
}

impl Motion {
    pub fn blink(&mut self, t: f32) {
        self.next_blink = t;
    }
    pub fn tick(&mut self, t: f32, target: (f32, f32), drag: Response) -> Pose {
        if self.next_blink == 0. {
            self.next_blink = t + 1.9
        }
        if t >= self.next_blink {
            self.blink_start = Some(t);
            self.next_blink = t + 3.7 + (t * 1.161).sin() * 0.86;
        }
        let age = self.blink_start.map_or(10., |s| t - s);
        let smooth = |x: f32| x * x * (3. - 2. * x);
        let open = if age < 0.100 {
            1. - smooth(age / 0.1)
        } else if age < 0.145 {
            0.
        } else if age < 0.30 {
            smooth((age - 0.145) / 0.155)
        } else {
            1.
        };
        let dt = (t - self.last).clamp(0., 0.08);
        self.last = t;
        let steps = (dt * 180.).ceil() as usize;
        // The roots move with the body. Tips, paws and tail follow a softer
        // spring so they can continue travelling through a direction change.
        if !drag.active() {
            self.trailing_x = Spring::default();
            self.trailing_y = Spring::default();
        }
        for _ in 0..steps {
            let h = dt / steps as f32;
            if drag.active() {
                self.trailing_x.step(drag.x, h, 175., 17.);
                self.trailing_y
                    .step(drag.y + drag.land * 0.72, h, 210., 18.);
            }
            self.gaze_x.step(target.0, h, 1590., 73.);
            self.gaze_y.step(target.1, h, 1590., 73.);
            self.yaw.step(target.0, h, 109., 18.);
            self.pitch.step(target.1, h, 107., 18.);
            self.tails.step(
                -self.yaw.velocity * 0.15 - self.pitch.velocity * 0.035 + (1.92 * t).sin() * 0.09,
                h,
                82.,
                11.,
            );
        }
        let wince = smooth(((drag.force - 0.36) / 0.44).clamp(0., 1.));
        let wobble = drag.dizzy * (t * 9.).sin();
        let shut = wince.max(drag.dizzy).max(drag.sleepy * 0.94);
        Pose {
            drag,
            lag: (
                self.trailing_x.pos.clamp(-1., 1.),
                self.trailing_y.pos.clamp(-1., 1.),
            ),
            turn: (self.yaw.pos + 0.26 * drag.x).clamp(-1., 1.),
            nod: (self.pitch.pos - 0.28 * drag.land - 0.37 * drag.sleepy).clamp(-1., 1.),
            eye_x: self.gaze_x.pos - 0.28 * drag.x,
            eye_y: self.gaze_y.pos,
            tilt: 0.112 * drag.x + 0.065 * wobble + 0.055 * drag.sleepy
                - 0.046 * drag.held * (1. - drag.force),
            open: open * (1. - shut),
            breath: 0.5 - 0.5 * (1.64 * t + 0.4 * (0.67 * t).sin()).cos(),
            swing: self.tails.pos.clamp(-1., 1.),
            time: t,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_direction_change_reaches_the_head_before_the_tips() {
        let mut m = Motion::default();
        let sample = |x| Response {
            held: 1.,
            x,
            force: 0.95,
            ..Default::default()
        };
        for i in 1..=12 {
            m.tick(i as f32 / 60., (0., 0.), sample(0.76));
        }
        let turn = m.tick(13. / 60., (0., 0.), sample(-0.76));
        assert!(turn.tilt < 0. && turn.lag.0 > 0.);
        assert_eq!(turn.open, 0.);
        let rest = m.tick(1., (0., 0.), Response::default());
        assert_eq!(rest.lag, (0., 0.));
        assert_eq!(rest.open, 1.);
        assert_eq!(rest.tilt, 0.);
    }
    #[test]
    fn eyes_lead_and_blink() {
        let mut m = Motion::default();
        let p = m.tick(0.05, (1., 1.), Response::default());
        assert!(p.eye_x > p.turn && p.eye_y > p.nod);
        m.blink(0.1);
        m.tick(0.1, (1., 1.), Response::default());
        assert_eq!(m.tick(0.22, (1., 1.), Response::default()).open, 0.);
        assert_eq!(m.tick(0.41, (1., 1.), Response::default()).open, 1.);
    }
    #[test]
    fn animated_chest_stationary_desk() {
        let mut rig = Rig::load();
        rig.update(&Pose {
            turn: 1.,
            breath: 1.,
            ..Default::default()
        });
        assert!(rig.face(0.5, 0.6).0 > 30.);
        assert!(rig.body(0.5, 0.1).1 < -10.);
        assert_eq!(rig.body(0.25, 0.92), (0., 0.));
    }
}

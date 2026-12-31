//! Drag reactions are offsets within the pet, never changes to the saved anchor.
//! Use screen coordinates so a moving window does not feed its own motion back in.

#[derive(Clone, Copy, Debug, Default)]
pub struct Response {
    pub held: f32,
    // Inertial deflection, in screen directions. Rightward acceleration pulls left.
    pub x: f32,
    pub y: f32,
    pub force: f32,
    pub dizzy: f32,
    pub sleepy: f32,
    // Positive on compression, negative on rebound.
    pub land: f32,
}

impl Response {
    pub fn active(self) -> bool {
        self.held > 0. || self.land != 0. || self.sleepy > 0. || self.dizzy > 0.
    }
}

#[derive(Default)]
pub struct Reaction(Option<Gesture>);

#[derive(Default)]
struct Gesture {
    start: f32,
    sleepy: bool,
    release: Option<(f32, f32)>,
    point: (i32, i32),
    last: f32,
    sampled: f32,
    delta: [f32; 2],
    velocity: [f32; 2],
    acceleration: [f32; 2],
    lag: [f32; 2],
    force: f32,
    direction: [f32; 2],
    last_turn: f32,
    turns: u8,
    dizzy_start: f32,
    dizzy_until: f32,
}

fn ease(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

impl Reaction {
    pub fn press(&mut self, t: f32, xy: (i32, i32), sleepy: bool) {
        self.0 = Some(Gesture {
            start: t,
            last: t,
            sampled: t,
            point: xy,
            sleepy,
            ..Default::default()
        });
    }

    pub fn sample(&mut self, t: f32, xy: (i32, i32), scale: f32) {
        let Some(g) = &mut self.0 else { return };
        if g.release.is_some() {
            return;
        }
        // Coalesce all mouse messages with one frame timestamp. Normalize each
        // difference separately so crossing monitors never scales the origin.
        if t > g.sampled && g.sampled > g.last {
            g.step(g.sampled);
        }
        g.delta[0] += xy.0.saturating_sub(g.point.0) as f32 / scale.max(0.5);
        g.delta[1] += xy.1.saturating_sub(g.point.1) as f32 / scale.max(0.5);
        g.point = xy;
        g.sampled = t;
    }

    pub fn release(&mut self, t: f32, moved: bool) {
        if !moved {
            self.0 = None;
        } else if let Some(g) = &mut self.0 {
            g.step(t);
            g.release = Some((t, 0.45 + 0.55 * g.force));
        }
    }

    pub fn update(&mut self, t: f32) -> Response {
        let Some(g) = &mut self.0 else {
            return Response::default();
        };
        let elapsed = t - g.start;
        let mut held = 0.04 + 0.96 * ease(elapsed / 0.12);
        let sleepy = if g.sleepy {
            1. - ease(elapsed / 0.9)
        } else {
            0.
        };
        let mut land = 0.;
        if let Some((at, impact)) = g.release {
            let age = (t - at).max(0.);
            if age >= 0.55 && t >= g.dizzy_until && sleepy == 0. {
                self.0 = None;
                return Response::default();
            }
            held = (0.04 + 0.96 * ease((at - g.start) / 0.12)) * (1. - ease(age / 0.18));
            land =
                impact * 1.36 * (age * 26.).sin() * (-6.5 * age).exp() * ease((0.55 - age) / 0.14);
        }
        g.step(t);
        Response {
            held,
            x: g.lag[0],
            y: g.lag[1],
            force: g.force,
            land,
            dizzy: ease((t - g.dizzy_start) / 0.08) * ease((g.dizzy_until - t) / 0.55),
            sleepy,
        }
    }
}

impl Gesture {
    fn step(&mut self, t: f32) {
        // Accumulate sub-frame motion from high-polling-rate mice before
        // differentiating. Never average new motion over a long stationary hold.
        if t - self.last < 0.004 {
            return;
        }
        let dt = (t - self.last).min(0.08);
        self.last = t;
        let blend = |tau: f32| 1. - (-dt / tau).exp();
        for i in 0..2 {
            let speed = (self.delta[i] / dt).clamp(-4200., 4200.);
            self.delta[i] = 0.;
            let dv = (speed - self.velocity[i]) * blend(0.042);
            self.velocity[i] += dv;
            self.acceleration[i] += (dv / dt - self.acceleration[i]) * blend(0.035);
            // Velocity pulls steadily. Changes of velocity kick the extremities
            // back past neutral when the pointer brakes or turns.
            let target = -(self.velocity[i] / 1350. + self.acceleration[i] / 19000.).tanh();
            self.lag[i] += (target - self.lag[i]) * blend(0.04);
        }
        let [vx, vy] = self.velocity;
        let speed = vx.hypot(vy);
        let acceleration = self.acceleration[0].hypot(self.acceleration[1]);
        let force = (speed / 1800. + acceleration / 42000.).tanh();
        self.force += (force - self.force) * blend(if force > self.force { 0.025 } else { 0.09 });
        // Require committed reversals. A hard stop, small tremors or a single
        // correction while placing the pet should not produce stars.
        if speed > 480. && self.release.is_none() {
            let direction = [vx / speed, vy / speed];
            let dot = direction[0] * self.direction[0] + direction[1] * self.direction[1];
            if dot < -0.5 {
                self.turns = if t - self.last_turn < 0.55 {
                    self.turns.saturating_add(1)
                } else {
                    1
                };
                self.last_turn = t;
                if self.turns >= 3 {
                    if t >= self.dizzy_until {
                        self.dizzy_start = t;
                    }
                    self.dizzy_until = t + 1.45;
                }
            }
            self.direction = direction;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drag(step: i32, scale: i32, hz: i32) -> (Reaction, Response) {
        let mut r = Reaction::default();
        r.press(0., (0, 0), false);
        for i in 1..=hz / 2 {
            let time = i as f32 / hz as f32;
            let x = step * i * scale / hz;
            r.sample(time, (x, -x), scale as f32);
            r.update(time);
        }
        let result = r.update(0.5);
        (r, result)
    }

    #[test]
    fn motion_is_directional_speed_sensitive_and_dpi_independent() {
        let (_, slow) = drag(180, 1, 60);
        let (_, fast) = drag(1800, 1, 60);
        assert!(fast.x < slow.x && slow.x < 0. && fast.y > slow.y && slow.y > 0.);
        assert!(fast.force > 0.8 && slow.force < 0.25);
        for hz in [30, 60, 120, 1000] {
            let (_, other) = drag(1800, 2, hz);
            assert!((other.x - fast.x).abs() < 0.03 && (other.force - fast.force).abs() < 0.04);
        }
    }

    #[test]
    fn sudden_acceleration_tugs_harder_and_braking_overshoots_then_settles() {
        let (mut r, steady) = drag(600, 1, 60);
        for i in 1..=20 {
            r.update(0.5 + i as f32 * 0.033);
        }
        assert!(r.update(1.2).x.abs() < 0.01);
        r.sample(1.24, (324, -324), 1.);
        r.update(1.24);
        r.sample(1.28, (348, -348), 1.);
        let surge = r.update(1.28);
        assert!(surge.x < steady.x && surge.force > steady.force);
        let (mut r, _) = drag(1800, 1, 60);
        for i in 1..=4 {
            r.update(0.5 + i as f32 * 0.03);
        }
        let stop = r.update(0.63);
        assert!(stop.x > 0. && stop.y < 0.);
    }

    #[test]
    fn click_wakes_gently_and_only_a_drag_bounces() {
        let mut r = Reaction::default();
        r.press(0., (0, 0), true);
        let press = r.update(0.);
        assert!(press.active() && press.sleepy == 1.);
        assert!(r.update(0.12).held > press.held);
        assert!(r.update(0.5).sleepy < 0.5);
        r.release(0.55, false);
        assert!(!r.update(0.55).active());
        r.press(1., (0, 0), true);
        r.sample(1.06, (24, 10), 1.);
        r.release(1.08, true);
        assert!(r.update(1.66).sleepy > 0.);
        assert!(!r.update(1.91).active());
        let (mut r, _) = drag(1800, 1, 60);
        r.release(0.5, true);
        assert!(r.update(0.56).land > 0.);
        assert!(r.update(0.68).land < 0.);
        assert!(!r.update(1.06).active());
    }

    #[test]
    fn only_repeated_shakes_trigger_dizziness() {
        let mut r = Reaction::default();
        r.press(0., (0, 0), false);
        for i in 1..=20 {
            let t = i as f32 * 0.03;
            r.sample(t, (if i % 2 == 0 { 5 } else { -5 }, 0), 1.);
            assert_eq!(r.update(t).dizzy, 0.);
        }
        for i in 1..=5 {
            let t = 0.6 + i as f32 * 0.1;
            r.sample(t, (if i % 2 == 0 { -120 } else { 120 }, 0), 1.);
            let response = r.update(t);
            if i <= 4 {
                assert_eq!(response.dizzy, 0.);
            }
            if i == 4 {
                assert!((0.4..0.6).contains(&r.update(t + 0.04).dizzy));
            }
        }
        r.release(1.1, true);
        assert!(r.update(1.8).dizzy > 0.);
        assert!(!r.update(2.7).active());
    }

    #[test]
    fn one_timestamp_coalesces_points_and_extreme_coordinates_stay_finite() {
        let mut r = Reaction::default();
        r.press(0., (0, 0), false);
        for x in [i32::MAX, 0, i32::MIN, 0] {
            r.sample(0.02, (x, 0), 1.);
        }
        assert_eq!(r.update(0.02).force, 0.);
        r.sample(0.04, (i32::MAX, i32::MIN), 1.);
        let p = r.update(0.04);
        assert!(p.x < 0. && p.y > 0. && p.force <= 1.);
    }
}

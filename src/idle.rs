//! Animation timing follows input in the current Windows session. No key codes,
//! cursor coordinates or resource counters are needed here.
use windows_sys::Win32::{
    System::SystemInformation::GetTickCount,
    UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Calm,
    Look,
    Wink,
    Tilt,
    Chin,
    Read,
    Drink,
    Hair,
    Yawn,
    Rub,
    Stretch,
    Sleep,
    Wake,
}

fn input_ticks() -> Option<(u32, u32)> {
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: the initialized buffer remains valid during the call. Both
    // timestamps use the same 32-bit millisecond clock.
    unsafe { (GetLastInputInfo(&mut input) != 0).then(|| (GetTickCount(), input.dwTime)) }
}

#[derive(Default)]
struct InputClock {
    ticks: Option<(u32, u32)>,
    elapsed: u32,
}

impl InputClock {
    fn measure(&mut self, now: u32, event: u32) -> f32 {
        // The tick clock wraps every 49.7 days. A future event or a timestamp
        // supplied out of order by injected input must not send the pet to bed.
        let age = (now.wrapping_sub(event) as i32).max(0) as u32;
        self.elapsed = match self.ticks.replace((now, event)) {
            None => age,
            Some((prev, stamp)) if stamp != event => age.min(now.wrapping_sub(prev)),
            Some((prev, _)) => self.elapsed.saturating_add(now.wrapping_sub(prev)),
        };
        self.elapsed as f32 / 1000.
    }
}

pub struct Idle {
    clock: InputClock,
    seconds: f32,
    act: Act,
    previous: Act,
    start: f32,
    duration: f32,
    phase: f32,
    seed: u32,
}

impl Default for Idle {
    fn default() -> Self {
        Self {
            clock: InputClock::default(),
            seconds: 0.,
            act: Act::Calm,
            previous: Act::Calm,
            start: 0.,
            duration: 8.,
            phase: 0.,
            // SAFETY: no preconditions. Only used to vary animation timing.
            seed: unsafe { GetTickCount() },
        }
    }
}

impl Idle {
    pub fn update(&mut self, t: f32) -> Act {
        let age = input_ticks().map(|(now, event)| self.clock.measure(now, event));
        self.advance(t, age)
    }

    pub fn seconds(&self) -> f32 {
        self.seconds
    }

    /// Normalized progress. Sleep holds its last pose until the next input.
    pub fn phase(&self) -> f32 {
        self.phase
    }

    fn random(&mut self) -> f32 {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / 16_777_216.
    }

    fn begin(&mut self, t: f32, act: Act) {
        self.act = act;
        self.start = t;
        self.phase = 0.;
        self.duration = match act {
            Act::Calm => 9. + self.random() * 11.,
            Act::Look | Act::Tilt => 1.9 + self.random() * 1.1,
            Act::Wink => 0.85,
            Act::Sleep => 2.,
            Act::Wake => 3.,
            _ => 4. + self.random() * 5.,
        };
    }

    fn choose(&mut self) -> Act {
        let mut choices = if self.seconds < 30. {
            [Act::Look, Act::Wink, Act::Tilt]
        } else if self.seconds < 120. {
            [Act::Chin, Act::Look, Act::Tilt]
        } else if self.seconds < 300. {
            [Act::Read, Act::Drink, Act::Hair]
        } else {
            [Act::Yawn, Act::Rub, Act::Stretch]
        };
        let mut n = choices.len();
        if let Some(i) = choices.iter().position(|&act| act == self.previous) {
            n -= 1;
            choices.swap(i, n);
        }
        let act = choices[(self.random() * n as f32) as usize];
        self.previous = act;
        act
    }

    fn advance(&mut self, t: f32, age: Option<f32>) -> Act {
        self.seconds = age.unwrap_or(0.);
        let elapsed = t - self.start;
        self.phase = if self.act == Act::Calm {
            0.
        } else {
            (elapsed / self.duration).clamp(0., 1.)
        };
        if age.is_none() {
            // A failed sample is neither evidence of inactivity nor a wake event.
            if self.act != Act::Calm {
                self.begin(t, Act::Calm);
            }
        } else if self.seconds >= 600. {
            if self.act != Act::Sleep {
                self.begin(t, Act::Sleep);
            }
        } else if self.act == Act::Sleep {
            self.begin(t, Act::Wake);
        } else if self.act != Act::Calm {
            // A real input takes priority over a flourish, but should not keep
            // restarting or cutting short the greeting as the user types.
            if elapsed >= self.duration || (self.seconds < 6. && self.act != Act::Wake) {
                self.begin(t, Act::Calm);
            }
        } else if self.seconds >= 6. && elapsed >= self.duration {
            let next = self.choose();
            self.begin(t, next);
        }
        self.act
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_ticks_wrap_and_non_monotonic_events_do_not_fake_sleep() {
        let mut clock = InputClock::default();
        assert_eq!(clock.measure(500, u32::MAX - 499), 1.);
        assert_eq!(clock.measure(1000, u32::MAX - 499), 1.5);
        assert_eq!(clock.measure(1010, 1012), 0.);
        assert_eq!(clock.measure(1020, u32::MAX - 999_999), 0.01);
        assert_eq!(clock.measure(1040, u32::MAX - 999_999), 0.03);
        assert_eq!(clock.measure(1050, 1050), 0.);
    }

    #[test]
    fn current_session_activity_cancels_idle_and_wake_lasts_once() {
        let mut idle = Idle::default();
        assert_eq!(idle.advance(0., Some(0.)), Act::Calm);
        assert_eq!(idle.advance(12., Some(0.1)), Act::Calm);
        assert_ne!(idle.advance(35., Some(23.)), Act::Calm);
        assert_eq!(idle.advance(35.1, Some(0.)), Act::Calm);
        assert_ne!(idle.advance(635., Some(599.99)), Act::Sleep);
        assert_eq!(idle.advance(635.1, Some(600.)), Act::Sleep);
        assert_eq!(idle.advance(640., Some(604.9)), Act::Sleep);
        assert_eq!(idle.phase(), 1.);
        assert_eq!(idle.advance(641., Some(0.)), Act::Wake);
        assert_eq!(idle.advance(642.5, Some(0.)), Act::Wake);
        assert_eq!(idle.phase(), 0.5);
        assert_eq!(idle.advance(644., Some(0.)), Act::Calm);
    }

    #[test]
    fn missing_input_data_never_triggers_sleep_or_a_greeting() {
        let mut idle = Idle::default();
        assert_eq!(idle.advance(850., None), Act::Calm);
        assert_eq!(idle.advance(860., Some(860.)), Act::Sleep);
        assert_eq!(idle.advance(861., None), Act::Calm);
        assert_eq!(idle.seconds(), 0.);
    }

    #[test]
    fn activity_pools_follow_thresholds_without_repeating() {
        use Act::*;
        let mut idle = Idle {
            seed: 42,
            ..Default::default()
        };
        for (age, choices) in [
            (29.9, [Look, Wink, Tilt]),
            (30., [Chin, Look, Tilt]),
            (120., [Read, Drink, Hair]),
            (300., [Yawn, Rub, Stretch]),
        ] {
            idle.seconds = age;
            let mut seen = Vec::new();
            for _ in 0..30 {
                let last = idle.previous;
                let act = idle.choose();
                assert!(choices.contains(&act));
                assert_ne!(last, act);
                seen.push(act);
            }
            assert!(choices.iter().all(|a| seen.contains(a)));
        }
    }
}

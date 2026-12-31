//! Joint positions below are in the local 512 px coordinate system of each
//! drawing. Table edges, book spines, elbows and paws act as fixed supports.
use super::{Act, Character, Frame, Pose, Scene, texture};
use Act::*;
use Scene::*;
use image::RgbaImage;
use std::f32::consts::{PI, TAU};
use tiny_skia::Pixmap;

impl Character {
    pub fn moves(self) -> &'static [(Scene, &'static str)] {
        match self {
            Self::Xingling => &[
                (Idle(Chin), "托腮"),
                (Idle(Read), "翻书"),
                (Idle(Drink), "喝茶"),
                (Idle(Hair), "理发带"),
                (Idle(Yawn), "哈欠"),
                (Idle(Rub), "揉眼睛"),
                (Idle(Stretch), "伸懒腰"),
                (Idle(Sleep), "趴桌睡觉"),
                (Idle(Wake), "招手"),
                (Gaming, "玩游戏"),
                (Busy, "敲键盘"),
                (Memory, "抱箱子"),
            ],
            Self::Juzi => &[
                (Idle(Chin), "歪头"),
                (Idle(Read), "读书"),
                (Idle(Drink), "喝茶"),
                (Idle(Yawn), "哈欠"),
                (Idle(Stretch), "伸懒腰"),
                (Gaming, "玩游戏"),
                (Idle(Sleep), "抱星星睡"),
                (Idle(Wake), "打招呼"),
                (Happy, "庆祝"),
                (Sweep, "扫地"),
                (Busy, "敲键盘"),
                (Memory, "抱箱子"),
            ],
        }
    }
}

pub struct Library {
    girl: [RgbaImage; 2],
    cat: [RgbaImage; 2],
}

fn sheet(data: &[u8]) -> RgbaImage {
    let mut image = texture(data);
    assert_eq!(image.dimensions(), (1536, 1024));
    // Faint alpha noise on blank parts of the atlas must not steal clicks.
    for p in image.pixels_mut() {
        if p[3] <= 4 {
            p.0 = [0; 4]
        }
    }
    image
}
impl Library {
    pub fn load() -> Self {
        Self {
            girl: [
                sheet(include_bytes!("../../assets/xingling-break.png")),
                sheet(include_bytes!("../../assets/xingling-react.png")),
            ],
            cat: [
                sheet(include_bytes!("../../assets/juzi.png")),
                sheet(include_bytes!("../../assets/juzi-break.png")),
            ],
        }
    }
    pub fn render(&self, who: Character, scene: Scene, side: u32, p: Pose) -> Pixmap {
        let (pages, index) = match who {
            Character::Xingling => (
                &self.girl,
                match scene {
                    Idle(Chin) => 0,
                    Idle(Read) => 1,
                    Idle(Drink) => 2,
                    Idle(Hair) => 3,
                    Idle(Yawn) => 4,
                    Idle(Rub) => 5,
                    Idle(Stretch) => 6,
                    Idle(Sleep) => 7,
                    Idle(Wake) => 8,
                    Gaming => 9,
                    Busy => 10,
                    Memory => 11,
                    _ => unreachable!("handled by main rig"),
                },
            ),
            Character::Juzi => (
                &self.cat,
                match scene {
                    Busy => 1,
                    Memory => 2,
                    Idle(Sleep) => 3,
                    Sweep => 4,
                    Happy => 5,
                    Idle(Chin | Tilt | Hair) => 6,
                    Idle(Read) => 7,
                    Idle(Drink) => 8,
                    Idle(Yawn | Rub) => 9,
                    Idle(Stretch) => 10,
                    Gaming => 11,
                    _ => 0,
                },
            ),
        };
        let (left, top) = ((index % 3) as f32 * 512., ((index % 6) / 3) as f32 * 512.);
        let mut frame = Frame::new(side, &pages[index / 6], 1.);
        let rect = [left + 0.5, top + 0.5, left + 510., top + 510.];
        // Only the cat's greeting uses the eyelid geometry. Keep tessellation
        // stable on the other poses when the main rig's blink timer fires.
        let cells = if who == Character::Juzi && index == 0 {
            64
        } else {
            36
        };
        frame.grid(rect, cells, cells, |u, v, _, _| {
            let (x, y) = (u - left, v - top);
            let (x, y) = match who {
                Character::Xingling => girl(index, x, y, p),
                Character::Juzi => cat(index, x, y, p),
            };
            (x * 860. / 512., y * 860. / 512.)
        });
        frame.finish()
    }
}

// Smoothly distribute an effector's motion through the tissue around it.
fn weight(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let w = (1. - ((x - cx) / rx).powi(2) - ((y - cy) / ry).powi(2)).max(0.);
    w * w * (3. - 2. * w)
}
fn rotate(dx: &mut f32, dy: &mut f32, x: f32, y: f32, a: f32) {
    let (s, c) = a.sin_cos();
    *dx += x * (c - 1.) - y * s;
    *dy += x * s + y * (c - 1.);
}

fn girl(i: usize, x: f32, y: f32, p: Pose) -> (f32, f32) {
    let t = p.time;
    let wave = |hz: f32| (TAU * t * hz).sin();
    let lock = ((436. - y) / 120.).clamp(0., 1.);
    let hair = ((x - 256.).abs() / 190.).powi(2).min(1.) * (y / 340.).min(1.);
    let mut dx = hair * (t * 2.3 - y * 0.007).sin() * 5. * lock;
    let mut dy = -4.5 * p.breath * lock;
    let w = |cx, cy, rx, ry| weight(x, y, cx, cy, rx, ry);
    let head = w(256., 120., 170., 162.);
    dx += head * p.turn * 4.;
    dy -= head * p.nod * 3.;
    match i {
        0 => {
            // Cheek and supporting hand drift together over the elbow.
            rotate(
                &mut dx,
                &mut dy,
                x - 219.,
                y - 263.,
                head * wave(0.22) * 0.036,
            );
        }
        1 => {
            // Finger guides the lifted page around the spine.
            let page = w(192., 389., 103., 87.);
            rotate(
                &mut dx,
                &mut dy,
                x - 256.,
                y - 471.,
                page * wave(0.34) * 0.20,
            );
            dy += head * wave(0.34) * 3.;
        }
        2 => {
            // Hands share the same grip as the mug.
            let sip = (0.5 + 0.5 * wave(0.29)).powi(2);
            let cup = w(257., 238., 118., 135.);
            dy += cup * (13. - 17. * sip) - head * 3. * sip;
            rotate(&mut dx, &mut dy, x - 257., y - 205., -0.09 * cup * sip);
        }
        3 => {
            let ribbon = w(141., 159., 86., 115.);
            rotate(
                &mut dx,
                &mut dy,
                x - 104.,
                y - 318.,
                ribbon * wave(0.61) * 0.052,
            );
            dy -= ribbon * wave(0.45) * 5.;
        }
        4 => {
            let yawn = (0.5 + 0.5 * wave(0.26)).powi(2);
            dy -= yawn * (w(250., 187., 79., 110.) * 7. + head * 6.);
            dx += w(229., 212., 81., 112.) * wave(0.35) * 4.;
        }
        5 => {
            let fist = w(197., 174., 59., 56.);
            dx += fist * wave(1.32) * 5.;
            dy += fist * (TAU * t * 1.32).cos() * 3.;
        }
        6 => {
            // Waist stays seated while the two shoulders lean together.
            rotate(
                &mut dx,
                &mut dy,
                x - 262.,
                y - 382.,
                wave(0.22) * lock * 0.044,
            );
            dy += ((170. - y) / 135.).clamp(0., 1.) * (6. + 6. * wave(0.27));
        }
        7 => {
            let sleep = w(234., 303., 186., 134.);
            dy = -(2. + 3. * sleep) * p.breath * lock;
            dx = dx * 0.34 + sleep * wave(0.20) * 1.5;
        }
        8 => {
            // Hand waves at the wrist, forearm pivots at the elbow.
            let pulse = wave(1.35);
            rotate(
                &mut dx,
                &mut dy,
                x - 157.,
                y - 416.,
                pulse * 0.052 * w(157., 260., 88., 183.),
            );
            rotate(
                &mut dx,
                &mut dy,
                x - 161.,
                y - 288.,
                pulse * 0.16 * w(143., 213., 91., 103.),
            );
        }
        9 => {
            let pad = w(274., 335., 133., 89.);
            rotate(
                &mut dx,
                &mut dy,
                x - 274.,
                y - 342.,
                wave(0.85) * 0.072 * pad,
            );
            dy += 3. * wave(2.1) * pad;
            dy -= w(250., 314., 24., 26.) * wave(3.8) * 2.;
        }
        10 => {
            dy += head * wave(0.46) * 4.;
            for (cx, delay) in [(133., 0.), (387., PI)] {
                dy += w(cx, 426., 42., 52.) * (t * 19. + delay).sin() * 3.;
            }
        }
        11 => {
            let load = w(264., 320., 194., 142.);
            dy += load * (wave(0.74) * 4. + wave(2.7));
            rotate(
                &mut dx,
                &mut dy,
                x - 260.,
                y - 401.,
                load * wave(0.47) * 0.035,
            );
        }
        _ => unreachable!(),
    }
    let (mx, bottom, span) = match i {
        0..=2 => (256., 502., 396.),
        3..=5 => (256., 505., 396.),
        6 => (265., 505., 378.),
        7 => (257., 505., 384.),
        8 => (254., 505., 388.),
        9 => (266., 507., 380.),
        10 => (259., 507., 382.),
        _ => (254., 507., 388.),
    };
    // Match the front edge of the main rig's desk in every drawing.
    (
        251.5 + (x + dx - mx) * 355. / span,
        501. + (y + dy - bottom) * 0.945,
    )
}

fn cat(i: usize, x: f32, y: f32, p: Pose) -> (f32, f32) {
    let t = p.time;
    let w = |cx, cy, rx, ry| weight(x, y, cx, cy, rx, ry);
    let top = ((441. - y) / 250.).clamp(0., 1.);
    let mut dx = top * (p.turn * 6. + (t * 1.8).sin() * 2.4);
    let mut dy = -top * (p.breath * 5. + p.nod * 2.);
    let wave = |hz: f32| (TAU * hz * t).sin();
    match i {
        0 => {
            let paw = w(126., 270., 83., 111.);
            // Acknowledging a panel click keeps the paws planted while the
            // head nods. The raised paw follows a tap in a wider arc.
            let head = w(268., 153., 230., 180.);
            rotate(&mut dx, &mut dy, x - 262., y - 275., p.tilt * head);
            dy -= p.nod * head * 21.;
            rotate(
                &mut dx,
                &mut dy,
                x - 181.,
                y - 335.,
                paw * (0.14 * wave(0.68) + p.wink * 0.21),
            );
            dx += w(425., 326., 85., 130.) * 9. * wave(0.49);
            for (cx, cy, shut) in [
                (211., 186., 1. - p.open * (1. - p.wink)),
                (322., 176., 1. - p.open),
            ] {
                let lid = w(cx, cy, 72., 85.);
                // Close along a smiling arc. Leave a thin eyelid instead of
                // folding the two edges of the eye onto one scanline.
                let arc = 10. * ((x - cx) / 36.).powi(2) - 2.;
                dy += (cy + arc - y) * (lid * 1.09).min(0.93) * shut;
                dx += lid * p.eye_x * 3.;
            }
        }
        1 => dy += w(211., 321., 115., 40.) * 3. * wave(3.2),
        2 => dy += w(286., 308., 181., 113.) * 6. * wave(0.53),
        3 => {
            dx = 0.;
            dy = -w(270., 242., 270., 176.) * p.breath * 7.
        }
        4 => rotate(
            &mut dx,
            &mut dy,
            x - 302.,
            y - 255.,
            w(287., 322., 157., 195.) * 0.089 * wave(1.1),
        ),
        5 => dy += w(269., 167., 255., 213.) * 9. * wave(1.2),
        6 => rotate(
            &mut dx,
            &mut dy,
            x - 239.,
            y - 281.,
            top * (0.065 * wave(0.33) + p.tilt),
        ),
        7 => dy += w(162., 211., 182., 143.) * 7. * wave(0.38),
        8 => dy += w(321., 281., 133., 101.) * 7. * wave(0.38),
        9 => {
            dx += w(185., 229., 81., 73.) * 6. * wave(1.05);
            dy += w(277., 209., 83., 80.) * 4. * wave(0.38)
        }
        10 => {
            dx += w(321., 75., 142., 118.) * 13. * wave(0.42);
            dy -= w(344., 223., 168., 124.) * 5. * wave(0.25)
        }
        11 => rotate(
            &mut dx,
            &mut dy,
            x - 291.,
            y - 327.,
            w(302., 302., 164., 118.) * 0.082 * wave(1.2),
        ),
        _ => unreachable!(),
    }
    (x + dx, y + dy)
}

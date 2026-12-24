//! The seat of a player: what the program that starts a game and the program that shows it say to each other.
//!
//! The one outside, such as a launcher, never knows a key, a graphics card or a window. It asks right before each tick
//! what the player wants ([`Question::Now`]), and gives that to the game. So every input takes one way, whether it
//! comes from a person, from a [`Recording`] or later from the network. The answers come from a process that a game may
//! have taken over, and they are treated like that.

mod recording;

use game_interface::plain;
use serde_json::{Value, json};
use std::time::Duration;
use supervisor::{Failure, Input, Running};

pub use recording::Recording;

/// The number of the person in front of this computer.
pub const PLAYER: u32 = 1;

/// Walking forward, as a number for [`Question::Press`]. Buttons have the numbers of the game interface.
pub const FORWARD: u32 = 1 << 18;

/// Where a window is, so that the next one can be there too. See `window::Place`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub large: bool,
    pub whole: bool,
}

/// Where the pictures of a game go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// Into a window for a person, at this place if there is one.
    Window(Option<Place>),
    /// Into a window outside of every monitor, for tests. Its inside has this size.
    Away(u32, u32),
    /// Nowhere. A picture of this size is drawn whenever somebody asks with [`Question::Draw`]. Somebody may still
    /// listen, for example when an editor shows the pictures to a person.
    Asked(u32, u32),
}

/// What a player program hears first, see `supervisor::Setup::opening`.
#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    /// Name of the game.
    pub title: String,
    /// Name of an interface to the graphics card.
    pub backend: String,
    pub screen: Screen,
    /// At most so many pictures in a second, or 0 for as many as the monitor wants.
    pub rate: u32,
    /// May the speakers be used? A window for tests sends them silence.
    pub sound: bool,
    /// How exact pictures are: pixels that an outline may be wrong, and the smallest radius that is drawn.
    pub detail: [f32; 2],
    /// Where the player looks at the beginning: angle around y, and angle up.
    pub look: [f32; 2],
    /// Camera and what it looks at, in metres. Without it, the game says where the camera is.
    pub camera: Option<[f32; 6]>,
}

impl Opening {
    pub fn new(title: impl Into<String>, backend: impl Into<String>, screen: Screen) -> Opening {
        let (title, backend) = (title.into(), backend.into());
        Opening { title, backend, screen, rate: 0, sound: false, detail: [1.0, 0.5], look: [0.0; 2], camera: None }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let screen = match self.screen {
            Screen::Window(None) => json!("window"),
            Screen::Window(Some(p)) => json!([p.x, p.y, p.width, p.height, p.large, p.whole]),
            Screen::Away(width, height) => json!({ "away": [width, height] }),
            Screen::Asked(width, height) => json!({ "asked": [width, height] }),
        };
        let all = json!({
            "title": self.title, "backend": self.backend, "screen": screen, "rate": self.rate, "sound": self.sound,
            "detail": self.detail, "look": self.look, "camera": self.camera,
        });
        all.to_string().into_bytes()
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Opening> {
        let all: Value = serde_json::from_slice(bytes).ok()?;
        let whole = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
        let size = |v: &Value| Some((whole(&v[0])?, whole(&v[1])?));
        let screen = &all["screen"];
        let screen = if screen == "window" {
            Screen::Window(None)
        } else if screen.is_array() {
            let corner = |v: &Value| v.as_i64().and_then(|n| i32::try_from(n).ok());
            Screen::Window(Some(Place {
                x: corner(&screen[0])?,
                y: corner(&screen[1])?,
                width: whole(&screen[2])?,
                height: whole(&screen[3])?,
                large: screen[4].as_bool()?,
                whole: screen[5].as_bool()?,
            }))
        } else if let Some((width, height)) = size(&screen["away"]) {
            Screen::Away(width, height)
        } else {
            let (width, height) = size(&screen["asked"])?;
            Screen::Asked(width, height)
        };
        Some(Opening {
            title: all["title"].as_str()?.into(),
            backend: all["backend"].as_str()?.into(),
            screen,
            rate: all["rate"].as_u64()?.try_into().ok()?,
            sound: all["sound"].as_bool()?,
            detail: numbers(&all["detail"])?,
            look: numbers(&all["look"])?,
            camera: if all["camera"].is_null() { None } else { Some(numbers(&all["camera"])?) },
        })
    }
}

fn numbers<const N: usize>(all: &Value) -> Option<[f32; N]> {
    let all: Option<Vec<f32>> = all.as_array()?.iter().map(|v| v.as_f64().map(|n| n as f32)).collect();
    all?.try_into().ok()
}

/// What somebody outside can ask a player program, with `Running::ask`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Question {
    /// What the player wants and how the window is. Answer: [`Now`].
    Now,
    /// Draw a picture, so far between the last two ticks, for somebody who looks there: angle around y and angle up.
    /// Only for [`Screen::Asked`]. Answer: the seconds that this only waited, as text.
    Draw { blend: f32, look: [f32; 2] },
    /// What was measured. Answer: an object in JSON. `true` forgets all times afterwards.
    Facts(bool),
    /// The last picture. Answer: four bytes for each pixel, line by line.
    Picture,
    /// Lets the player look there: angle around y and angle up. Answer: nothing.
    Look([f32; 2]),
    /// Lets the player hold these keys and no others, for tools that measure. Answer: nothing.
    Press(u32),
    /// From now on, pictures have this width and height. Only for [`Screen::Asked`]. Answer: nothing.
    Size(u32, u32),
}

impl Question {
    pub fn to_bytes(self) -> Vec<u8> {
        let all: [u32; 4] = match self {
            Question::Now => [1, 0, 0, 0],
            Question::Draw { blend, look: [angle, up] } => [2, blend.to_bits(), angle.to_bits(), up.to_bits()],
            Question::Facts(forget) => [3, forget.into(), 0, 0],
            Question::Picture => [4, 0, 0, 0],
            Question::Look([angle, up]) => [5, 0, angle.to_bits(), up.to_bits()],
            Question::Press(keys) => [6, keys, 0, 0],
            Question::Size(width, height) => [7, 0, width, height],
        };
        all.map(u32::to_le_bytes).concat()
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Question> {
        let [kind, number, angle, up] = words(bytes)?;
        Some(match kind {
            1 => Question::Now,
            2 => Question::Draw { blend: f32::from_bits(number), look: [angle, up].map(f32::from_bits) },
            3 => Question::Facts(number != 0),
            4 => Question::Picture,
            5 => Question::Look([angle, up].map(f32::from_bits)),
            6 => Question::Press(number),
            7 => Question::Size(angle, up),
            _ => return None,
        })
    }
}

fn words<const N: usize>(bytes: &[u8]) -> Option<[u32; N]> {
    let (words, []) = bytes.as_chunks::<4>() else { return None };
    <[[u8; 4]; N]>::try_from(words).ok().map(|all| all.map(u32::from_le_bytes))
}

/// What the player wants, and how the window is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub buttons: u32,
    pub axes: [f32; 4],
    /// The inside of the window in pixels.
    pub size: (u32, u32),
    /// `None` as long as there is no window.
    pub place: Option<Place>,
    pub focus: bool,
    /// The game holds the mouse.
    pub mouse: bool,
    /// The player wants to leave.
    pub closing: bool,
}

impl Now {
    pub fn to_bytes(&self) -> Vec<u8> {
        let place = self.place.unwrap_or(Place { x: 0, y: 0, width: 0, height: 0, large: false, whole: false });
        let marks = [self.focus, self.mouse, self.closing, self.place.is_some(), place.large, place.whole];
        let marks = marks.iter().rev().fold(0, |all, mark| all << 1 | u32::from(*mark));
        let [a, b, c, d] = self.axes.map(f32::to_bits);
        let (x, y) = (place.x.cast_unsigned(), place.y.cast_unsigned());
        [self.buttons, a, b, c, d, self.size.0, self.size.1, marks, x, y, place.width, place.height]
            .map(u32::to_le_bytes)
            .concat()
    }

    /// Whoever wrote this may want to do harm, so every number is one that can be used.
    pub fn from_bytes(bytes: &[u8]) -> Option<Now> {
        let [buttons, a, b, c, d, wide, high, marks, x, y, width, height] = words(bytes)?;
        let is = |n: u32| marks >> n & 1 != 0;
        let axes = [a, b, c, d].map(f32::from_bits).map(|v| if v.is_finite() { v.clamp(-10.0, 10.0) } else { 0.0 });
        let (x, y) = (x.cast_signed(), y.cast_signed());
        Some(Now {
            buttons,
            axes,
            size: (wide, high),
            place: is(3).then_some(Place { x, y, width, height, large: is(4), whole: is(5) }),
            focus: is(0),
            mouse: is(1),
            closing: is(2),
        })
    }

    /// For the inbox of the next tick.
    pub fn input(&self) -> Input {
        Input { player: PLAYER, buttons: self.buttons, axes: self.axes }
    }
}

/// How long a player program may think about a question, unless it has to draw.
const THINKING: Duration = Duration::from_secs(5);
const DRAWING: Duration = Duration::from_secs(30);
/// Longest text that is taken from there.
const FACTS: usize = 1 << 20;

/// An answer that means nothing.
pub fn nonsense(what: &str) -> Failure {
    let message = format!("the process of the game sent {what}");
    Failure { cause: supervisor::Cause::Nonsense, message, log: Default::default() }
}

/// What the player wants right now. After an error, the next tick starts the game again.
pub fn now(running: &mut Running) -> Result<Now, Failure> {
    let answer = running.ask(Question::Now.to_bytes(), THINKING)?;
    Now::from_bytes(&answer).ok_or_else(|| nonsense("no input"))
}

/// Lets the player look somewhere, for example where a recording says.
pub fn look(running: &mut Running, look: [f32; 2]) -> Result<(), Failure> {
    running.ask(Question::Look(look).to_bytes(), THINKING).map(|_| ())
}

/// Lets the player hold these keys until the next call. See [`Question::Press`].
pub fn press(running: &mut Running, keys: u32) -> Result<(), Failure> {
    running.ask(Question::Press(keys).to_bytes(), THINKING).map(|_| ())
}

/// Lets the next pictures have another size. See [`Question::Size`].
pub fn resize(running: &mut Running, (width, height): (u32, u32)) -> Result<(), Failure> {
    running.ask(Question::Size(width, height).to_bytes(), DRAWING).map(|_| ())
}

/// Draws a picture. Returns how long that only waited for the card, if the answer is true.
pub fn draw(running: &mut Running, blend: f32, look: [f32; 2]) -> Result<Duration, Failure> {
    let answer = running.ask(Question::Draw { blend, look }.to_bytes(), DRAWING)?;
    let seconds = std::str::from_utf8(&answer).ok().and_then(|text| text.parse().ok()).unwrap_or(0.0);
    Ok(Duration::try_from_secs_f64(seconds).unwrap_or_default().min(DRAWING))
}

/// What was measured in there, with text that is safe to print.
pub fn facts(running: &mut Running, forget: bool) -> Result<serde_json::Map<String, Value>, Failure> {
    let answer = running.ask(Question::Facts(forget).to_bytes(), DRAWING)?;
    let facts = answer.get(..answer.len().min(FACTS)).and_then(|text| serde_json::from_slice(text).ok());
    match facts.map(safe) {
        Some(Value::Object(facts)) => Ok(facts),
        _ => Err(nonsense("no facts")),
    }
}

/// The last picture: four bytes for each pixel, line by line.
pub fn picture(running: &mut Running, (width, height): (u32, u32)) -> Result<Vec<u8>, Failure> {
    let pixels = running.ask(Question::Picture.to_bytes(), DRAWING)?;
    let right = pixels.len() as u64 == 4 * u64::from(width) * u64::from(height);
    if right { Ok(pixels) } else { Err(nonsense("a picture of another size")) }
}

/// The same with text that cannot disturb a terminal.
fn safe(value: Value) -> Value {
    let text = |text: &str| plain(text.as_bytes(), 1000);
    match value {
        Value::String(s) => text(&s).into(),
        Value::Array(all) => all.into_iter().map(safe).collect(),
        Value::Object(all) => {
            all.into_iter().map(|(name, v)| (text(&name), safe(v))).collect::<serde_json::Map<_, _>>().into()
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: Place = Place { x: -7, y: 12, width: 800, height: 600, large: false, whole: true };

    #[test]
    fn everything_survives_the_way_through_the_pipe() {
        let screens =
            [Screen::Window(None), Screen::Window(Some(PLACE)), Screen::Away(320, 200), Screen::Asked(u32::MAX, 1)];
        for screen in screens {
            for camera in [None, Some([1.1, -2.0, 3e5, 0.0, 0.0, 0.1])] {
                let opening = Opening {
                    rate: 60,
                    sound: camera.is_some(),
                    look: [0.1, -1.5],
                    camera,
                    ..Opening::new("A \"game\"\n", "dx12", screen)
                };
                assert_eq!(Opening::from_bytes(&opening.to_bytes()), Some(opening));
            }
        }
        for bad in [
            "",
            "{}",
            "[]",
            r#"{"title":"","backend":"","screen":"window","rate":0,"sound":true,"detail":[1],"look":[0,0]}"#,
        ] {
            assert_eq!(Opening::from_bytes(bad.as_bytes()), None, "{bad}");
        }
        for q in [
            Question::Now,
            Question::Draw { blend: 0.3, look: [-1.0, 0.2] },
            Question::Facts(true),
            Question::Facts(false),
            Question::Picture,
            Question::Look([1.0, -0.5]),
            Question::Press(FORWARD),
            Question::Size(320, 200),
        ] {
            assert_eq!(Question::from_bytes(&q.to_bytes()), Some(q));
        }
        assert_eq!(Question::from_bytes(&[9; 16]), None);
        assert_eq!(Question::from_bytes(&[1; 15]), None);
        for n in 0..64u32 {
            let is = |bit: u32| n >> bit & 1 != 0;
            let place = is(3).then_some(Place { large: is(4), whole: is(5), ..PLACE });
            let now = Now {
                buttons: n,
                axes: [0.5, -1.0, 3.1, n as f32 / 64.0],
                size: (1, 2),
                place,
                focus: is(0),
                mouse: is(1),
                closing: is(2),
            };
            assert_eq!(Now::from_bytes(&now.to_bytes()), Some(now));
        }
    }

    #[test]
    fn a_process_that_lies_gives_harmless_numbers() {
        let bad = Now { axes: [f32::NAN, f32::INFINITY, -1e30, 2.0], ..Now::default() };
        assert_eq!(Now::from_bytes(&bad.to_bytes()).map(|n| n.axes), Some([0.0, 0.0, -10.0, 2.0]));
        assert_eq!(Now::from_bytes(&[0; 47]), None);
        assert_eq!(Now::from_bytes(&[0; 52]), None);
    }

    #[test]
    fn text_from_a_game_is_made_safe() {
        let bad = json!({ "a\u{1b}[2J": ["\u{9b}31m", { "b": "x\ny" }, 1.5] });
        let good = safe(bad).to_string();
        // JSON writes the first kind of control character with a backslash, and leaves the other as it is.
        assert!(!good.contains("\\u") && !good.contains('\u{9b}') && good.contains("1.5"), "{good}");
    }
}

//! Sounds of a game. Each one has a place, and a listener hears it from a side and from a distance.
//!
//! [`Mixer::open`] sends them to the speakers. A computer without any is no error, and neither is a device that
//! disappears: sounds go on in silence, and come back with the next device. [`Mixer::by_hand`] fills a buffer when
//! somebody asks, for tests. Both are the same mixer.
//!
//! Only programs for players contain this crate (D-0013), and it is the only one that knows kira and cpal.

mod device;
mod made;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use glam::{Quat, Vec3};
use kira::effect::{Effect, EffectBuilder};
use kira::info::Info;
use kira::listener::ListenerHandle;
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle, StaticSoundSettings};
use kira::track::{MainTrackBuilder, SpatialTrackBuilder};
use kira::{AudioManager, AudioManagerSettings, Capacities};
use kira::{Decibels, Easing, Frame, PlaybackRate, Tween};

use device::{Device, Out};

/// So many sounds are heard at once. If there are more, the quietest are left out.
pub const MOST: usize = 64;
/// Closer than this, a sound is as loud as it can be, in metres.
pub const NEAR: f32 = 2.0;
/// Further away than this, nobody hears anything.
pub const FAR: f32 = 80.0;
/// What a volume of 0 means, in decibels.
const SILENCE: f32 = -60.0;
/// Samples in a second, until a device wants another number.
pub const RATE: u32 = 48_000;
/// A sound that has to make room fades so quickly that nobody hears a click.
const ROOM: Duration = Duration::from_millis(8);

/// One sound that a game wants to be heard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Play {
    /// Its number in the game interface.
    pub sound: u64,
    pub place: Vec3,
    /// From 0 to 1.
    pub volume: f32,
}

/// Where somebody hears from. Turned by nothing, they look along -z, and their right ear points to +x.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ear {
    pub place: Vec3,
    pub turn: Quat,
}

/// What happens with the sounds of [`Mixer::open`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speakers {
    /// They are heard.
    Loud,
    /// The device gets nothing but silence. For tests of the way to it.
    Mute,
    /// There is no device. Sounds only take their time.
    None,
}

struct Voice {
    handle: StaticSoundHandle,
    place: Vec3,
    volume: f32,
}

/// Plays the sounds of one game.
pub struct Mixer {
    manager: AudioManager<Out>,
    listener: ListenerHandle,
    ear: Ear,
    /// By number. The first one is empty.
    made: Vec<StaticSoundData>,
    voices: Vec<Voice>,
    /// Those of the current call that might be heard, with how loud they are here.
    wanted: Vec<(f32, Play)>,
    /// Small differences, so that steps do not sound like a machine.
    different: VecDeque<f64>,
    left_out: u64,
    device: Option<Device>,
    out: Out,
}

/// How loud a sound of this volume is for somebody at this distance, from 0 to 1.
fn loudness(volume: f32, distance: f32) -> f32 {
    let far = ((distance - NEAR) / (FAR - NEAR)).clamp(0.0, 1.0);
    if far >= 1.0 { 0.0 } else { volume * Decibels(SILENCE * far).as_amplitude() }
}

impl Mixer {
    /// For the speakers of this computer, as soon as there are some.
    pub fn open(speakers: Speakers) -> Result<Mixer, String> {
        let mut mixer = Mixer::by_hand()?;
        mixer.device = Some(Device::start(mixer.out.clone(), speakers)?);
        Ok(mixer)
    }

    /// Only [`Mixer::fill`] lets time go on.
    pub fn by_hand() -> Result<Mixer, String> {
        let out = Out::default();
        let settings = AudioManagerSettings {
            // Those that make room need one a little longer.
            capacities: Capacities { sub_track_capacity: 4 * MOST, listener_capacity: 1, ..Capacities::default() },
            main_track_builder: MainTrackBuilder::new().sound_capacity(0).with_effect(Soft),
            internal_buffer_size: 128,
            backend_settings: out.clone(),
        };
        let Ok(mut manager) = AudioManager::new(settings);
        let ear = Ear { place: Vec3::ZERO, turn: Quat::IDENTITY };
        let listener = manager.add_listener(ear.place, ear.turn).map_err(|e| e.to_string())?;
        let made = made::all().map(|samples| StaticSoundData {
            sample_rate: RATE,
            frames: Arc::from_iter(samples.into_iter().map(Frame::from_mono)),
            settings: StaticSoundSettings::new(),
            slice: None,
        });
        Ok(Mixer {
            manager,
            listener,
            ear,
            made: made.into(),
            voices: Vec::with_capacity(MOST),
            wanted: Vec::new(),
            different: VecDeque::from([1.0, 1.04, 0.97, 1.02, 0.95, 1.05, 0.99]),
            left_out: 0,
            device: None,
            out,
        })
    }

    /// From now on, somebody hears from here. They get there in this time, as they do in the picture.
    pub fn listen(&mut self, ear: Ear, within: Duration) {
        if ear == self.ear || !(ear.place.is_finite() && ear.turn.is_finite()) {
            return;
        }
        // Somebody who appears somewhere else does not fly there.
        let within = if ear.place.distance(self.ear.place) > 10.0 { Duration::ZERO } else { within };
        let tween = Tween { duration: within, easing: Easing::Linear, ..Tween::default() };
        self.listener.set_position(ear.place, tween);
        self.listener.set_orientation(ear.turn, tween);
        self.ear = ear;
    }

    /// Plays everything that is loud enough, and the loudest first. Returns the number of a sound that nobody knows, if
    /// there was one.
    pub fn play(&mut self, sounds: impl IntoIterator<Item = Play>) -> Option<u64> {
        let mut unknown = None;
        self.wanted.clear();
        let here = self.ear.place;
        let mut asked = 0;
        for play in sounds {
            asked += 1;
            if !(1..=self.made.len() as u64).contains(&play.sound) {
                unknown = Some(play.sound);
                continue;
            }
            let loud = loudness(play.volume, play.place.distance(here));
            // Not a number is not louder than anything.
            if loud > 1e-3 {
                self.wanted.push((loud, play));
                // Whatever a game asks for, only a few are kept.
                if self.wanted.len() >= 4 * MOST {
                    self.keep_loudest();
                }
            }
        }
        if asked == 0 {
            return None;
        }
        self.voices.retain(|voice| voice.handle.state() != PlaybackState::Stopped);
        self.keep_loudest();
        let mut wanted = std::mem::take(&mut self.wanted);
        wanted.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (loud, play) in &wanted {
            if self.voices.len() >= MOST && !self.make_room(*loud) {
                break;
            }
            self.begin(*play);
        }
        self.wanted = wanted;
        unknown
    }

    fn keep_loudest(&mut self) {
        if self.wanted.len() > MOST {
            self.wanted.select_nth_unstable_by(MOST, |a, b| b.0.total_cmp(&a.0));
            self.left_out += (self.wanted.len() - MOST) as u64;
            self.wanted.truncate(MOST);
        }
    }

    /// Ends the quietest sound, if it is quieter than this.
    fn make_room(&mut self, than: f32) -> bool {
        let here = self.ear.place;
        let loud = |voice: &Voice| loudness(voice.volume, voice.place.distance(here));
        let quietest = self.voices.iter().enumerate().min_by(|a, b| loud(a.1).total_cmp(&loud(b.1)));
        self.left_out += 1;
        let Some(place) = quietest.filter(|(_, voice)| loud(voice) < than).map(|(place, _)| place) else {
            return false;
        };
        let mut gone = self.voices.swap_remove(place);
        gone.handle.stop(Tween { duration: ROOM, ..Tween::default() });
        true
    }

    fn begin(&mut self, play: Play) {
        let builder = SpatialTrackBuilder::new()
            .sub_track_capacity(0)
            .sound_capacity(1)
            .distances((NEAR, FAR))
            .persist_until_sounds_finish(true);
        let Some(made) = self.made.get(play.sound as usize - 1) else { return };
        self.different.rotate_left(1);
        let rate = self.different.front().copied().unwrap_or(1.0);
        let volume = Decibels(20.0 * play.volume.max(1e-3).log10());
        // Sounds that make room are still there for a moment. If there are far too many of them, this one is not heard.
        let Ok(mut track) = self.manager.add_spatial_sub_track(&self.listener, play.place, builder) else {
            self.left_out += 1;
            return;
        };
        if let Ok(handle) = track.play(made.volume(volume).playback_rate(PlaybackRate(rate))) {
            self.voices.push(Voice { handle, place: play.place, volume: play.volume });
        }
    }

    /// Sounds that can be heard right now.
    pub fn playing(&self) -> usize {
        self.voices.iter().filter(|voice| voice.handle.state() != PlaybackState::Stopped).count()
    }

    /// Sounds that were not heard to the end, because there were too many.
    pub fn left_out(&self) -> u64 {
        self.left_out
    }

    /// Name of the device that plays them.
    pub fn device(&self) -> Option<String> {
        self.device.as_ref().and_then(Device::name)
    }

    /// Why there are none to be heard, if somebody should know. Each reason comes once.
    pub fn take_note(&self) -> Option<String> {
        self.device.as_ref().and_then(Device::take_note)
    }

    /// The next samples: left, right, left, right, [`RATE`] of each in a second. Only without speakers.
    pub fn fill(&mut self, buffer: &mut [f32]) {
        self.out.fill(buffer, 2);
    }
}

/// Many sounds together can be louder than a speaker. This squeezes the loudest parts instead of cutting them off.
struct Soft;

impl EffectBuilder for Soft {
    type Handle = ();
    fn build(self) -> (Box<dyn Effect>, ()) {
        (Box::new(self), ())
    }
}

impl Effect for Soft {
    fn process(&mut self, all: &mut [Frame], _: f64, _: &Info<'_>) {
        const LINEAR: f32 = 0.6;
        let squeeze = |v: f32| {
            let more = (v.abs() - LINEAR).max(0.0) / (1.0 - LINEAR);
            if more > 0.0 { v.signum() * (LINEAR + (1.0 - LINEAR) * more.tanh()) } else { v }
        };
        for frame in all {
            *frame = Frame::new(squeeze(frame.left), squeeze(frame.right));
        }
    }
}

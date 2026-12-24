//! The way to the speakers. A thread keeps a device open and looks for another one when it is gone.

use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use kira::backend::{Backend, Renderer};

use crate::{RATE, Speakers};

/// How often somebody looks whether the player has chosen another device.
const LOOK: Duration = Duration::from_millis(1000);
/// Without a device, sounds go on in portions of this length.
const PORTION: Duration = Duration::from_millis(50);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Whoever panicked while holding a lock has already ended this process.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whoever makes the samples. Only one at a time takes some: a device, a test, or nobody.
#[derive(Clone, Default)]
pub struct Out(Arc<Mutex<Option<Renderer>>>);

impl Out {
    pub fn fill(&self, buffer: &mut [f32], channels: u16) {
        if let Some(renderer) = &mut *lock(&self.0) {
            renderer.on_start_processing();
            renderer.process(buffer, channels);
        }
    }

    fn set_rate(&self, rate: u32) {
        if let Some(renderer) = &mut *lock(&self.0) {
            renderer.on_change_sample_rate(rate);
        }
    }
}

impl Backend for Out {
    type Settings = Out;
    type Error = Infallible;

    fn setup(out: Out, _: usize) -> Result<(Out, u32), Infallible> {
        Ok((out, RATE))
    }

    fn start(&mut self, renderer: Renderer) -> Result<(), Infallible> {
        *lock(&self.0) = Some(renderer);
        Ok(())
    }
}

#[derive(Default)]
struct Said {
    name: Option<String>,
    note: Option<String>,
}

/// The thread that knows the device.
pub struct Device {
    /// It ends when this is gone.
    stop: Option<mpsc::Sender<Infallible>>,
    thread: Option<JoinHandle<()>>,
    said: Arc<Mutex<Said>>,
}

impl Device {
    pub fn start(out: Out, speakers: Speakers) -> Result<Device, String> {
        let (stop, stopped) = mpsc::channel();
        let said = Arc::new(Mutex::new(Said::default()));
        let work = {
            let said = said.clone();
            move || match speakers {
                Speakers::None => be_silent(&out, &stopped, Duration::MAX),
                _ => play(&out, speakers == Speakers::Mute, &stopped, &said),
            }
        };
        let thread = std::thread::Builder::new().name("sound".into()).spawn(work);
        let thread = thread.map_err(|e| format!("no memory for a thread: {e}"))?;
        Ok(Device { stop: Some(stop), thread: Some(thread), said })
    }

    pub fn name(&self) -> Option<String> {
        lock(&self.said).name.clone()
    }

    pub fn take_note(&self) -> Option<String> {
        lock(&self.said).note.take()
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn is_over(stopped: &mpsc::Receiver<Infallible>, wait: Duration) -> bool {
    !matches!(stopped.recv_timeout(wait), Err(RecvTimeoutError::Timeout))
}

/// Sounds take their time, although nobody hears them. Otherwise all of them would begin with the next device.
fn be_silent(out: &Out, stopped: &mpsc::Receiver<Infallible>, time: Duration) {
    let mut nothing = vec![0.0; 2 * (RATE as usize * PORTION.as_millis() as usize / 1000)];
    out.set_rate(RATE);
    let began = Instant::now();
    while began.elapsed() < time && !is_over(stopped, PORTION) {
        out.fill(&mut nothing, 2);
    }
}

/// The device that the player has chosen in the system.
fn chosen() -> Option<(cpal::Device, String)> {
    let device = cpal::default_host().default_output_device()?;
    let name = device.id().ok()?.to_string();
    Some((device, name))
}

fn play(out: &Out, mute: bool, stopped: &mpsc::Receiver<Infallible>, said: &Mutex<Said>) {
    let mut told = false;
    while !is_over(stopped, Duration::ZERO) {
        let gone = Arc::new(AtomicBool::new(false));
        let opened = chosen()
            .ok_or("there is no device for sound".to_owned())
            .and_then(|(device, name)| Ok((open(&device, out, mute, &gone).map_err(|e| e.to_string())?, device, name)));
        match opened {
            Err(why) => {
                if !std::mem::replace(&mut told, true) {
                    lock(said).note = Some(format!("nobody hears sounds: {why}"));
                }
                be_silent(out, stopped, 2 * LOOK);
            }
            Ok((stream, device, name)) => {
                told = false;
                lock(said).name = Some(device.description().map_or(name.clone(), |d| d.name().to_owned()));
                while !is_over(stopped, LOOK) {
                    if gone.load(Relaxed) || chosen().is_none_or(|(_, now)| now != name) {
                        break;
                    }
                }
                lock(said).name = None;
                drop(stream);
            }
        }
    }
}

fn open(device: &cpal::Device, out: &Out, mute: bool, gone: &Arc<AtomicBool>) -> Result<cpal::Stream, cpal::Error> {
    let config = device.default_output_config()?.config();
    let (out, gone) = (out.clone(), gone.clone());
    out.set_rate(config.sample_rate);
    let channels = config.channels;
    let fill = move |buffer: &mut [f32], _: &cpal::OutputCallbackInfo| {
        out.fill(buffer, channels);
        if mute {
            buffer.fill(0.0);
        }
    };
    let fail = move |why: cpal::Error| {
        use cpal::ErrorKind::*;
        if matches!(why.kind(), DeviceNotAvailable | StreamInvalidated) {
            gone.store(true, Relaxed);
        }
    };
    let stream = device.build_output_stream(config, fill, fail, None)?;
    stream.play()?;
    Ok(stream)
}

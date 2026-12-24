//! Finding a card, opening it, and noticing when something fails.

use std::fmt;
use std::pin::pin;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use wgpu::wgc;

use crate::resource::Rooms;
use crate::{Error, Memory, dx12, memory};

/// How many textures one group of bindings may hold.
pub const MAX_TEXTURES: u32 = 2048;

/// Longer than any frame of a test on the slowest backend.
const PATIENCE: Duration = Duration::from_secs(60);

/// The way we talk to the card. Never changed silently: what was asked for is used, or opening fails (D-0010).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Backend {
    Dx12,
    Vulkan,
    /// Microsoft's renderer on the processor. Slow, needs no graphics card, and is part of every Windows.
    Warp,
}

impl Backend {
    pub const ALL: [Backend; 3] = [Backend::Dx12, Backend::Vulkan, Backend::Warp];

    pub fn name(self) -> &'static str {
        match self {
            Backend::Dx12 => "dx12",
            Backend::Vulkan => "vulkan",
            Backend::Warp => "warp",
        }
    }

    fn native(self) -> wgpu::Backends {
        match self {
            Backend::Dx12 | Backend::Warp => wgpu::Backends::DX12,
            Backend::Vulkan => wgpu::Backends::VULKAN,
        }
    }
}

impl fmt::Display for Backend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Backend {
    type Err = Error;
    fn from_str(text: &str) -> Result<Backend, Error> {
        Backend::ALL
            .into_iter()
            .find(|b| b.name() == text)
            .ok_or_else(|| Error::Missing(format!("no backend is called '{text}'. There are dx12, vulkan and warp")))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A card with its own memory.
    Discrete,
    /// Part of the processor, shares the memory of the computer.
    Integrated,
    /// No graphics hardware at all.
    Software,
    Other,
}

/// What the driver says about a card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub backend: Backend,
    pub name: String,
    pub kind: Kind,
    /// Name and version of the driver.
    pub driver: String,
    pub vendor: u32,
    pub device: u32,
}

impl Card {
    fn read(backend: Backend, info: &wgpu::AdapterInfo) -> Card {
        Card {
            backend,
            name: info.name.trim().to_owned(),
            kind: match info.device_type {
                wgpu::DeviceType::DiscreteGpu => Kind::Discrete,
                wgpu::DeviceType::IntegratedGpu => Kind::Integrated,
                wgpu::DeviceType::Cpu => Kind::Software,
                _ => Kind::Other,
            },
            driver: format!("{} {}", info.driver, info.driver_info).trim().to_owned(),
            vendor: info.vendor,
            device: info.device,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub backend: Backend,
    /// Only a card whose name contains this. Without it, a card with its own memory is preferred.
    pub card: Option<String>,
    /// Let driver and wgpu check everything they can. Slow, for finding mistakes. See [`Gpu::complaints`].
    pub validation: bool,
    /// Groups with textures that can exist at once. DX12 takes memory for all of them when the card opens, about 90 KB
    /// for each.
    pub texture_groups: u32,
}

impl Settings {
    pub fn new(backend: Backend) -> Settings {
        // A scene needs one, and two more for a moment when its textures arrive.
        Settings { backend, card: None, validation: false, texture_groups: 8 }
    }
}

/// An open card. Things made with one `Gpu` cannot be used with another.
pub struct Gpu {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    /// Both are only needed to find out what a window can show.
    pub(crate) instance: wgpu::Instance,
    pub(crate) adapter: wgpu::Adapter,
    /// wgpu's inner device. Its `poll` returns an error for a lost card, where the outer one panics.
    core: Arc<wgc::device::Device>,
    core_queue: Arc<wgc::device::queue::Queue>,
    watch: Arc<Watch>,
    counter: Option<memory::Counter>,
    card: Card,
    limits: wgpu::Limits,
    timestamps: bool,
    pub(crate) rooms: Arc<Rooms>,
    pub(crate) texture_groups: u32,
    pub(crate) validation: bool,
    /// Functions of shaders that were not ready.
    pub(crate) translated: AtomicU32,
}

/// Collects what wgpu reports outside of a call.
#[derive(Default)]
struct Watch {
    failed: AtomicBool,
    lost: Mutex<Option<String>>,
    first: Mutex<Option<Error>>,
}

impl Watch {
    fn check(&self) -> Result<(), Error> {
        if !self.failed.load(Ordering::Acquire) {
            return Ok(());
        }
        // A lost card stays lost, and explains whatever else is reported.
        if let Some(why) = self.lost.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return Err(Error::Lost(why));
        }
        self.failed.store(false, Ordering::Release);
        self.first.lock().unwrap_or_else(PoisonError::into_inner).take().map_or(Ok(()), Err)
    }

    fn lose(&self, why: String) {
        self.lost.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(why);
        self.failed.store(true, Ordering::Release);
    }
}

/// wgpu's functions wait like in a browser. On a computer they are finished at once.
pub(crate) fn now<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(done) = future.as_mut().poll(&mut context) {
            return done;
        }
        std::thread::yield_now();
    }
}

fn instance(backend: Backend, validation: bool) -> wgpu::Instance {
    let mut description = wgpu::InstanceDescriptor::new_without_display_handle();
    description.backends = backend.native();
    // The same in development and release builds, so that tests see what players see. wgpu would switch on checks of
    // indirect draws otherwise, and with them behaviour that is missing in our releases (engine/docs/renderer.md).
    description.flags = if validation { wgpu::InstanceFlags::debugging() } else { wgpu::InstanceFlags::empty() };
    // By default wgpu takes a newer compiler if one happens to be installed. Then every computer behaves differently.
    description.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
    wgpu::Instance::new(description)
}

fn adapters(instance: &wgpu::Instance, backend: Backend) -> Vec<(Card, wgpu::Adapter)> {
    let mut found: Vec<_> = now(instance.enumerate_adapters(backend.native()))
        .into_iter()
        .map(|a| (Card::read(backend, &a.get_info()), a))
        .filter(|(card, _)| (card.kind == Kind::Software) == (backend == Backend::Warp))
        .collect();
    found.sort_by_key(|(card, _)| card.kind != Kind::Discrete);
    found
}

/// The cards that a backend offers, best first. Empty if the backend is missing.
pub fn cards(backend: Backend) -> Vec<Card> {
    adapters(&instance(backend, false), backend).into_iter().map(|(card, _)| card).collect()
}

/// Without these a card cannot draw our pictures. Graphics hardware from about 2015 on has them all.
fn needed() -> wgpu::Features {
    use wgpu::Features as F;
    F::INDIRECT_FIRST_INSTANCE
        | F::IMMEDIATES
        | F::RG11B10UFLOAT_RENDERABLE
        | F::DEPTH_CLIP_CONTROL
        | F::TEXTURE_COMPRESSION_BC
        | F::TEXTURE_BINDING_ARRAY
        | F::PARTIALLY_BOUND_BINDING_ARRAY
        | F::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
}

impl Gpu {
    pub fn open(settings: &Settings) -> Result<Gpu, Error> {
        let Settings { backend, card, validation, .. } = settings;
        let texture_groups = settings.texture_groups.clamp(1, 255);
        let instance = instance(*backend, *validation);
        let found = adapters(&instance, *backend);
        if found.is_empty() {
            return Err(Error::Missing(format!(
                "{backend} does not work on this computer: no graphics card offers it"
            )));
        }
        let names: Vec<String> = found.iter().map(|(c, _)| c.name.clone()).collect();
        let (card, adapter) = found
            .into_iter()
            .find(|(c, _)| card.as_ref().is_none_or(|part| c.name.to_lowercase().contains(&part.to_lowercase())))
            .ok_or_else(|| {
                let wanted = card.as_deref().unwrap_or_default();
                Error::Missing(format!("no card is called '{wanted}'. {backend} offers: {}", names.join(", ")))
            })?;

        let offered = adapter.features();
        let missing: Vec<&str> = (needed() - offered).iter_names().map(|(name, _)| name).collect();
        if !missing.is_empty() {
            let what = missing.join(", ");
            return Err(Error::Missing(format!("{} with {backend} is too old for us. It lacks: {what}", card.name)));
        }
        let timestamps = offered.contains(wgpu::Features::TIMESTAMP_QUERY);
        let has = adapter.limits();
        let limits = wgpu::Limits {
            max_immediate_size: 64,
            max_texture_dimension_2d: has.max_texture_dimension_2d.min(16384),
            max_storage_buffers_per_shader_stage: has.max_storage_buffers_per_shader_stage.min(16),
            max_storage_buffer_binding_size: has.max_storage_buffer_binding_size.min(1 << 30),
            max_buffer_size: has.max_buffer_size.min(1 << 30),
            max_sampled_textures_per_shader_stage: has.max_sampled_textures_per_shader_stage.min(MAX_TEXTURES + 16),
            max_binding_array_elements_per_shader_stage: MAX_TEXTURES,
            // The default takes memory for a million on DX12, which are 30 MB. Room for one group more than we count is for
            // everything that is not a texture, and for another one because a frame in the making can hold what is gone.
            max_non_sampler_bindings: (texture_groups + 2) * MAX_TEXTURES,
            ..wgpu::Limits::default()
        };
        let (device, queue) = now(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("device"),
            required_features: needed()
                | (offered & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::PASSTHROUGH_SHADERS)),
            required_limits: limits.clone(),
            // Small things share blocks of this size, and large ones get their own. By default blocks grow to 64 MB, and
            // most of the last one stays empty. This is the smallest size that wgpu allows.
            memory_hints: wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: 4 << 20..4 << 20 },
            ..Default::default()
        }))
        .map_err(|e| Error::Missing(format!("{} with {backend} cannot be opened: {e}", card.name)))?;

        let watch = Arc::new(Watch::default());
        device.on_uncaptured_error(Arc::new({
            let watch = watch.clone();
            move |error: wgpu::Error| {
                let error = Error::from_wgpu("graphics", &error);
                watch.first.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(error);
                watch.failed.store(true, Ordering::Release);
            }
        }));
        device.set_device_lost_callback({
            let watch = watch.clone();
            move |_, message| watch.lose(message)
        });
        let inner = || Error::Missing("wgpu runs without its own core".to_owned());
        Ok(Gpu {
            core: device.as_core().ok_or_else(inner)?,
            core_queue: queue.as_core().ok_or_else(inner)?,
            counter: memory::Counter::new(&card),
            instance,
            adapter,
            device,
            queue,
            watch,
            card,
            limits,
            timestamps,
            rooms: Arc::default(),
            texture_groups,
            validation: *validation,
            translated: AtomicU32::new(0),
        })
    }

    pub fn card(&self) -> &Card {
        &self.card
    }

    pub fn backend(&self) -> Backend {
        self.card.backend
    }

    /// Whether passes can be timed. True for every card we know.
    pub fn has_timestamps(&self) -> bool {
        self.timestamps
    }

    /// The largest buffer, and the largest part of one that a shader can see.
    pub fn max_buffer(&self) -> u64 {
        self.limits.max_buffer_size.min(self.limits.max_storage_buffer_binding_size)
    }

    pub fn max_texture_side(&self) -> u32 {
        self.limits.max_texture_dimension_2d
    }

    /// What this process uses on the card, counted by the operating system and not by us.
    pub fn memory(&self) -> Option<Memory> {
        self.counter.as_ref()?.read()
    }

    /// Names and sizes of everything we hold in the memory of the card, the largest first. Behind it the size of the
    /// blocks that wgpu took from the driver to put them in. For finding out what needs memory.
    pub fn contents(&self) -> (Vec<(String, u64)>, u64) {
        let Some(report) = self.device.generate_allocator_report() else { return Default::default() };
        let mut all: Vec<(String, u64)> = report.allocations.into_iter().map(|a| (a.name, a.size)).collect();
        all.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
        (all, report.total_reserved_bytes)
    }

    /// Has anything failed since the last call? Every function of this crate asks.
    pub fn check(&self) -> Result<(), Error> {
        // wgpu refuses all work of a lost device from the first moment on, but tells about it only when the card has
        // nothing left to do. So ask, instead of waiting for its message.
        if self.core.check_is_valid().is_err() {
            self.watch.lose("wgpu gave it up".to_owned());
        }
        self.watch.check()
    }

    /// Does two things that make pipelines, which is most of the work of a start.
    ///
    /// On DX12 both at the same time. Microsoft's compiler runs again at every start, and this saves a third of the
    /// time until the first picture. On Vulkan one after the other. There it would only help the very first start, by
    /// 0.15 of 0.8 seconds, and AMD's driver keeps about 20 MB for every thread on which it ever compiled something.
    pub fn both<A: Send, B>(&self, one: impl FnOnce() -> A + Send, other: impl FnOnce() -> B) -> (A, B) {
        if self.backend() == Backend::Vulkan {
            return (one(), other());
        }
        std::thread::scope(|scope| {
            let one = scope.spawn(one);
            let other = other();
            (one.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)), other)
        })
    }

    /// Runs something that makes one thing, and returns its error instead of leaving it to the next caller.
    pub(crate) fn make<T>(&self, what: &str, make: impl FnOnce(&wgpu::Device) -> T) -> Result<T, Error> {
        use wgpu::ErrorFilter::{Internal, OutOfMemory, Validation};
        self.check()?;
        let scopes = [Internal, OutOfMemory, Validation].map(|filter| self.device.push_error_scope(filter));
        let made = make(&self.device);
        let mut failed = None;
        for scope in scopes.into_iter().rev() {
            failed = failed.or(now(scope.pop()));
        }
        self.check()?;
        match failed {
            None => Ok(made),
            Some(error) => {
                // A lost card first shows as some other error. Asking for finished work reveals it.
                self.poll()?;
                Err(Error::from_wgpu(what, &error))
            }
        }
    }

    /// Sends commands to the card and returns the number of this package, for [`Gpu::wait`].
    pub(crate) fn submit(&self, commands: wgpu::CommandBuffer) -> Result<u64, Error> {
        let number = commands.as_core().and_then(|c| self.core_queue.submit(&[c]));
        self.check()?;
        number.ok_or_else(|| Error::invalid("submit", "the commands were refused"))
    }

    /// Lets finished work report itself. Never waits.
    pub(crate) fn poll(&self) -> Result<(), Error> {
        self.maintain(wgpu::wgt::PollType::Poll)
    }

    /// Waits until a package of commands is finished.
    pub(crate) fn wait(&self, number: u64) -> Result<(), Error> {
        self.maintain(wgpu::wgt::PollType::Wait { submission_index: Some(number), timeout: Some(PATIENCE) })
    }

    /// Waits until the card has nothing left to do.
    pub fn wait_until_idle(&self) -> Result<(), Error> {
        self.maintain(wgpu::wgt::PollType::Wait { submission_index: None, timeout: Some(PATIENCE) })
    }

    fn maintain(&self, how: wgpu::wgt::PollType<u64>) -> Result<(), Error> {
        self.check()?;
        let done = self.core.poll(how);
        if let Some(why) = dx12::failed(&self.device) {
            self.watch.lose(why);
        }
        self.check()?;
        match done {
            Ok(_) => Ok(()),
            Err(wgc::device::WaitIdleError::Timeout) => Err(Error::Timeout),
            Err(other) => {
                self.watch.lose(other.to_string());
                Err(Error::Lost(other.to_string()))
            }
        }
    }

    /// What the debug layer of DX12 did not like since the last call. `None` if it does not run: it needs
    /// [`Settings::validation`], and the optional feature "Graphics Tools" of Windows. wgpu 31 loses these messages.
    pub fn complaints(&self) -> Option<Vec<String>> {
        dx12::complaints(&self.device)
    }

    /// Makes the card disappear, as a crashed driver would. For tests: our device is gone, nobody else notices.
    #[doc(hidden)]
    pub fn lose(&self) {
        if !dx12::remove(&self.device) {
            // Not wgpu's own `destroy`, which also wants all memory for uploads back first. A real crash does not ask.
            self.core.destroy();
        }
    }
}

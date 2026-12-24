use crate::{
    GameError, Limits, Mode, Settings,
    game::{Host, link},
};
use game_interface::{
    description::{self, BadDescription, Description},
    exports, imports, plain,
};
use std::{
    sync::{Arc, mpsc},
    thread::JoinHandle,
    time::Duration,
};
use wasmtime::{
    Config, ExternType, InstancePre, Module, ModuleVersionStrategy, OptLevel, ValType, WasmBacktraceDetails,
};

/// Exact version of Wasmtime. Part of the cache key, because Wasmtime itself only compares the
/// major version, and a security fix changes only the last number. A test compares it with
/// `Cargo.lock`.
pub(crate) const WASMTIME: &str = "48.0.12";

/// Compiles games. One is enough for a whole program, and it can be cloned and shared.
#[derive(Clone)]
pub struct Engine(pub(crate) Arc<EngineInner>);

pub(crate) struct EngineInner {
    pub wasmtime: wasmtime::Engine,
    pub settings: Settings,
    _ticker: Option<Ticker>,
}

impl Engine {
    /// Fails only if the settings contradict each other or the processor is not supported.
    pub fn new(settings: Settings) -> Result<Engine, GameError> {
        let wasmtime = wasmtime::Engine::new(&config(&settings))
            .map_err(|e| GameError::refused(format!("the runtime cannot start: {e:#}")))?;
        let ticker = (settings.mode == Mode::Development).then(|| Ticker::new(wasmtime.clone()));
        Ok(Engine(Arc::new(EngineInner { wasmtime, settings, _ticker: ticker })))
    }
    pub fn settings(&self) -> &Settings {
        &self.0.settings
    }

    /// Checks and compiles a module. Takes milliseconds to seconds and much memory, so programs
    /// that run games do it in another process and keep the result.
    pub fn compile(&self, module: &[u8]) -> Result<Code, GameError> {
        let limit = self.0.settings.limits.module;
        if module.len() > limit {
            return Err(GameError::refused(format!(
                "the module has {} bytes, more than the limit of {limit}",
                module.len()
            )));
        }
        let refused = |e: BadDescription| GameError::refused(e.to_string());
        let section = description::find(module).map_err(refused)?;
        let description = Description::parse(section).map_err(refused)?;
        let compiled = Module::new(&self.0.wasmtime, module)
            .map_err(|e| GameError::refused(plain(format!("the module is not valid: {e:#}").as_bytes(), 1000)))?;
        Code::new(self.clone(), blake3::hash(module).into(), section.to_vec(), description, compiled)
    }
}

fn config(settings: &Settings) -> Config {
    let development = settings.mode == Mode::Development;
    let mut c = Config::new();
    // Only what the game interface allows. Every other proposal is code we would have to trust.
    c.wasm_simd(true)
        .wasm_bulk_memory(true)
        .wasm_multi_value(true)
        .wasm_relaxed_simd(false)
        .wasm_multi_memory(false)
        .wasm_memory64(false)
        .wasm_tail_call(false)
        .wasm_custom_page_sizes(false)
        .wasm_wide_arithmetic(false);
    c.cranelift_opt_level(OptLevel::Speed);
    c.max_wasm_stack(settings.limits.stack);
    c.epoch_interruption(development);
    c.wasm_backtrace_details(if development { WasmBacktraceDetails::Enable } else { WasmBacktraceDetails::Disable });
    c.module_version(ModuleVersionStrategy::Custom(WASMTIME.into())).expect("the version is short");
    c
}

/// How often a development build looks at the clock.
pub(crate) const BEAT: Duration = Duration::from_millis(10);

/// Counts the time for development builds, whose code compares the count with its deadline.
struct Ticker(Option<(mpsc::Sender<()>, JoinHandle<()>)>);

impl Ticker {
    fn new(engine: wasmtime::Engine) -> Ticker {
        let (stop, stopped) = mpsc::channel();
        let beat = move || {
            while stopped.recv_timeout(BEAT) == Err(mpsc::RecvTimeoutError::Timeout) {
                engine.increment_epoch();
            }
        };
        let thread =
            std::thread::Builder::new().name("game clock".into()).spawn(beat).expect("the system can start a thread");
        Ticker(Some((stop, thread)))
    }
}
impl Drop for Ticker {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.0.take() {
            drop(stop);
            let _ = thread.join();
        }
    }
}

/// A checked and compiled module, ready to run any number of games.
#[derive(Clone)]
pub struct Code(pub(crate) Arc<CodeInner>);

pub(crate) struct CodeInner {
    pub engine: Engine,
    pub hash: [u8; 32],
    /// The description as it is in the module, and what it says.
    pub section: Vec<u8>,
    pub description: Description,
    pub module: Module,
    pub ready: InstancePre<Host>,
    pub can_migrate: bool,
}

impl Code {
    pub(crate) fn new(
        engine: Engine,
        hash: [u8; 32],
        section: Vec<u8>,
        description: Description,
        module: Module,
    ) -> Result<Code, GameError> {
        let can_migrate = check_shape(&module)?;
        let ready = link(&engine, &module)?;
        Ok(Code(Arc::new(CodeInner { engine, hash, section, description, module, ready, can_migrate })))
    }
    /// BLAKE3 of the module this was made from.
    pub fn hash(&self) -> [u8; 32] {
        self.0.hash
    }
    pub fn description(&self) -> &Description {
        &self.0.description
    }
    pub(crate) fn limits(&self) -> &Limits {
        &self.0.engine.0.settings.limits
    }
}

/// Compares imports and exports with the interface. Returns whether the game has `migrate`.
fn check_shape(module: &Module) -> Result<bool, GameError> {
    let refused = |text: String| Err(GameError::refused(plain(text.as_bytes(), 300)));
    for import in module.imports() {
        let known = import.module() == imports::MODULE && [imports::LOG, imports::PANIC].contains(&import.name());
        if !known {
            return refused(format!(
                "the game imports \"{}.{}\", which no engine offers. Does it use a library that needs an operating system?",
                import.module(),
                import.name()
            ));
        }
    }
    let export = |name: &str| module.get_export(name);
    match export(exports::MEMORY) {
        Some(ExternType::Memory(m)) if !m.is_64() && !m.is_shared() => {}
        _ => return refused(format!("the game has no usable export \"{}\"", exports::MEMORY)),
    }
    let is_call = |t: &ExternType| {
        let ExternType::Func(f) = t else { return false };
        let int = |v: ValType| matches!(v, ValType::I32);
        f.params().len() == 1 && f.results().len() == 1 && f.params().chain(f.results()).all(int)
    };
    for name in [exports::RESERVE, exports::START, exports::TICK] {
        if !export(name).is_some_and(|t| is_call(&t)) {
            return refused(format!("the game has no function \"{name}\" that takes and returns one i32"));
        }
    }
    match export(exports::MIGRATE) {
        None => Ok(false),
        Some(t) if is_call(&t) => Ok(true),
        Some(_) => refused(format!("the function \"{}\" does not take and return one i32", exports::MIGRATE)),
    }
}

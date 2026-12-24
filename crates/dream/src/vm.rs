use serde::Serialize;
use serde::de::DeserializeOwned;
use wasmtime::{
    AsContext, AsContextMut, Caller, Engine, Extern, Global, Instance, Memory, Module, Store, Trap,
    TypedFunc, Val,
};

/// The kernel built into this binary.
pub const KERNEL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/kernel.wasm"));
/// The shell built into this binary: the sealed drsh of this release.
pub const SHELL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shell.wasm"));
const COMPILED: [(&str, &[u8], &[u8]); 2] = [
    (
        "kernel",
        KERNEL,
        include_bytes!(concat!(env!("OUT_DIR"), "/kernel.cwasm")),
    ),
    (
        "shell",
        SHELL,
        include_bytes!(concat!(env!("OUT_DIR"), "/shell.cwasm")),
    ),
];

/// The bytes of the built-in kernel. A debug build runs the kernel at
/// `DREAM_TEST_KERNEL` instead, if it is set: `just kernel-release` runs
/// the e2e suite against a candidate kernel that way. A release build
/// never reads the variable.
pub fn built_in_kernel() -> Vec<u8> {
    crate::home::test_kernel().unwrap_or_else(|| KERNEL.to_vec())
}

/// The fuel of one kernel call: far more than any call takes (a commit
/// of a full filesystem takes about 1% of it).
pub const KERNEL_FUEL: u64 = 20_000_000_000;
/// The fuel of one update of a shell: far more than a line within the
/// shell's work limit takes.
pub const SHELL_FUEL: u64 = 200_000_000_000;
/// The fuel of a module's start-up: Wasmtime copies its data segments into
/// its memory with WASM code (about one unit a byte: 150 thousand for the
/// shell, 53 thousand for the kernel), then runs its start function, if it
/// has one. It is room to fill the most memory a module may have twice.
pub const START_FUEL: u64 = 1 << 31;
/// The fuel of a call that a test makes run out (`DREAM_FAULT`).
pub const LITTLE_FUEL: u64 = 100;
/// The most memory each module may have.
pub const MEMORY: usize = 1 << 30;
/// The stack of each thread that runs WASM code: room for the WASM stack
/// and the supervisor's own frames.
pub const THREAD_STACK: usize = 16 << 20;

/// Wasmtime, set up for Dream (see `wasm_config.rs`).
pub fn engine() -> Result<Engine, String> {
    Engine::new(&crate::wasm_config::config()).map_err(|e| format!("cannot start Wasmtime: {e}"))
}

/// Compile a module. [`KERNEL`] and [`SHELL`] are not compiled again: the
/// build script compiled them with the settings of [`engine`], for this
/// binary's target and its baseline CPU, and a boot loads that code. If
/// this Wasmtime cannot load it, or the build could not make it (the
/// files are empty), they are compiled here like any other module.
pub fn compile(engine: &Engine, bytes: &[u8]) -> Result<Module, String> {
    if let Some(module) = compiled_by_the_build(engine, bytes) {
        return Ok(module);
    }
    Module::new(engine, bytes).map_err(|e| format!("it is not a WASM module Dream can run: {e}"))
}

fn compiled_by_the_build(engine: &Engine, bytes: &[u8]) -> Option<Module> {
    let (name, _, code) = COMPILED
        .iter()
        .find(|(_, wasm, code)| *wasm == bytes && !code.is_empty())?;
    // SAFETY: `code` is what `Engine::precompile_module` of this same
    // Wasmtime made from these exact bytes in the build script, and it is
    // part of this binary; Wasmtime checks that its settings fit `engine`.
    match unsafe { Module::deserialize(engine, code) } {
        Ok(module) => Some(module),
        Err(e) => {
            eprintln!(
                "dream: the {name} module's compiled code does not fit this Wasmtime ({e}); compiling it now"
            );
            None
        }
    }
}

/// How a call into a module stopped early.
#[derive(Debug)]
pub enum Stopped {
    /// It ran out of fuel.
    Fuel,
    /// It trapped: why, with the module's panic message if it had one.
    Trap(String),
}

impl Stopped {
    fn of(error: &wasmtime::Error, panic: Option<String>) -> Stopped {
        if error.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) {
            return Stopped::Fuel;
        }
        Stopped::Trap(match panic {
            Some(panic) => format!("{error} ({panic})"),
            None => error.to_string(),
        })
    }
}

/// The exports of a module that the supervisor calls.
pub struct Guest {
    memory: Memory,
    alloc: TypedFunc<u32, u32>,
    call: TypedFunc<(u32, u32), u64>,
    stack: Option<Global>,
}

impl Guest {
    pub fn of(store: &mut impl AsContextMut, instance: &Instance) -> Result<Guest, String> {
        let missing = |what: &str| format!("it has no `{what}` export");
        let memory = instance
            .get_memory(&mut *store, "memory")
            .ok_or_else(|| missing("memory"))?;
        let alloc = instance
            .get_typed_func(&mut *store, "dream_alloc")
            .map_err(|_| missing("dream_alloc"))?;
        let call = instance
            .get_typed_func(&mut *store, "dream_call")
            .map_err(|_| missing("dream_call"))?;
        let stack = instance.get_global(&mut *store, "__stack_pointer");
        Ok(Guest {
            memory,
            alloc,
            call,
            stack,
        })
    }

    /// Make `request` with `fuel`, and give the answer.
    pub fn invoke<T: DeserializeOwned>(
        &self,
        mut store: impl AsContextMut,
        request: &impl Serialize,
        fuel: u64,
    ) -> wasmtime::Result<T> {
        let bytes = serde_json::to_vec(request)?;
        store.as_context_mut().set_fuel(fuel)?;
        let len = u32::try_from(bytes.len())?;
        let at = self.alloc.call(&mut store, len)?;
        self.memory
            .write(&mut store, usize::try_from(at)?, &bytes)?;
        let packed = self.call.call(&mut store, (at, len))?;
        let place = usize::try_from(packed >> 32)?;
        let len = usize::try_from(packed & u64::from(u32::MAX))?;
        let answer = self
            .memory
            .data(&store)
            .get(place..place.saturating_add(len))
            .ok_or_else(|| wasmtime::Error::msg("the answer is outside the module's memory"))?;
        Ok(dream_kernel::wire::from_slice(answer)?)
    }

    /// Copy the module's memory and stack pointer into `snapshot`.
    pub fn save(&self, store: impl AsContextMut, snapshot: &mut Snapshot) {
        let mut store = store;
        snapshot.memory.clear();
        snapshot.memory.extend_from_slice(self.memory.data(&store));
        snapshot.stack = self.stack.map(|g| g.get(&mut store));
    }

    /// Put the module back as `snapshot` saved it.
    pub fn restore(&self, store: impl AsContextMut, snapshot: &Snapshot) -> Result<(), String> {
        let mut store = store;
        let data = self.memory.data_mut(&mut store);
        let saved = snapshot.memory.len();
        let (kept, grown) = data.split_at_mut(saved.min(data.len()));
        kept.copy_from_slice(snapshot.memory.get(..kept.len()).unwrap_or_default());
        grown.fill(0);
        if let (Some(global), Some(value)) = (self.stack, snapshot.stack) {
            global
                .set(&mut store, value)
                .map_err(|e| format!("cannot restore the stack pointer: {e}"))?;
        }
        Ok(())
    }
}

/// A module's memory and stack pointer, as they were before a call.
#[derive(Default)]
pub struct Snapshot {
    memory: Vec<u8>,
    stack: Option<Val>,
}

fn memory_of<T>(caller: &mut Caller<'_, T>) -> wasmtime::Result<Memory> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| wasmtime::Error::msg("the module has no memory"))
}

/// The `len` bytes at `at` in the memory of `caller`'s module.
pub fn read<T>(caller: &mut Caller<'_, T>, at: u32, len: u32) -> wasmtime::Result<Vec<u8>> {
    let memory = memory_of(caller)?;
    let at = usize::try_from(at)?;
    let len = usize::try_from(len)?;
    memory
        .data(caller.as_context())
        .get(at..at.saturating_add(len))
        .map(<[u8]>::to_vec)
        .ok_or_else(|| wasmtime::Error::msg("the call is outside the module's memory"))
}

/// Write `bytes` at `at` in the memory of `caller`'s module.
pub fn write<T>(caller: &mut Caller<'_, T>, at: u32, bytes: &[u8]) -> wasmtime::Result<()> {
    let memory = memory_of(caller)?;
    memory.write(caller.as_context_mut(), usize::try_from(at)?, bytes)?;
    Ok(())
}

/// The JSON of a host answer, as the module reads it.
pub fn answer(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec())
}

/// `Json` as `T`, or a trap.
pub fn parse<T: DeserializeOwned>(bytes: &[u8]) -> wasmtime::Result<T> {
    Ok(dream_kernel::wire::from_slice(bytes)?)
}

/// A fresh store of `engine` with `data`, limited to [`MEMORY`], with
/// [`START_FUEL`] for the module's start-up.
pub fn store<T: Limited>(engine: &Engine, data: T) -> Result<Store<T>, String> {
    let mut store = Store::new(engine, data);
    store.limiter(|data| data.limits());
    store
        .set_fuel(START_FUEL)
        .map_err(|e| format!("cannot give the module its start-up fuel: {e}"))?;
    Ok(store)
}

/// What a store's data gives Wasmtime to limit the module's memory.
pub trait Limited {
    fn limits(&mut self) -> &mut wasmtime::StoreLimits;
}

/// The memory limits of one module.
pub fn limits() -> wasmtime::StoreLimits {
    wasmtime::StoreLimitsBuilder::new()
        .memory_size(MEMORY)
        .instances(1)
        .build()
}

impl Stopped {
    /// How it stopped, after `error` from a call into a module whose panic
    /// message (if any) is `panic`.
    pub fn after(error: &wasmtime::Error, panic: Option<String>) -> Stopped {
        Stopped::of(error, panic)
    }
}

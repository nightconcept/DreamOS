use wasmtime::Config;

const WASM_STACK: usize = 8 << 20;

/// The Wasmtime settings of Dream, for the supervisor (`vm.rs`) and for the
/// build script, which compiles the built-in kernel and shell with them.
/// Fuel metering on, and a module's memory filled at start-up the same way
/// on every OS (Windows has no copy-on-write memory images), so start-up
/// takes the same fuel everywhere.
pub fn config() -> Config {
    let mut config = Config::new();
    config.consume_fuel(true);
    config.memory_init_cow(false);
    config.max_wasm_stack(WASM_STACK);
    config.async_stack_size(WASM_STACK + (1 << 20));
    config
}

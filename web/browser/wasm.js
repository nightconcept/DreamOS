const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** A trap or a failed import inside a module: the instance cannot go on. */
export class Stopped extends Error {
  constructor(module, why) {
    super(`${module} stopped: ${why}`);
    this.name = "Stopped";
    this.why = why;
  }
}

/**
 * One instance of a Dream module (kernel.wasm, shell.wasm or engine.wasm):
 * a call goes in as JSON through `dream_alloc` and `dream_call`, and the
 * answer comes back as JSON, as the native supervisor's `Guest` does it.
 * `imports(guest)` gives the module's imports; they reach the instance's
 * memory through `guest.read` and answer through `guest.answer`.
 */
export class Guest {
  #name;
  #instance = null;
  #pending = new Uint8Array(0);
  #panic = null;
  #snapshot = null;

  static start(name, module, imports) {
    const guest = new Guest(name);
    guest.#instance = new WebAssembly.Instance(module, imports(guest));
    if (guest.#instance.exports._initialize) guest.#instance.exports._initialize();
    return guest;
  }

  constructor(name) {
    this.#name = name;
  }

  get memory() {
    return this.#instance.exports.memory;
  }

  read(at, len) {
    return decoder.decode(new Uint8Array(this.memory.buffer, at, len).slice());
  }

  answer(text) {
    this.#pending = encoder.encode(text);
    return this.#pending.length;
  }

  take(at) {
    new Uint8Array(this.memory.buffer, at, this.#pending.length).set(this.#pending);
    this.#pending = new Uint8Array(0);
  }

  panicked(at, len) {
    this.#panic = this.read(at, len);
  }

  export(name) {
    return this.#instance.exports[name];
  }

  invoke(request) {
    return JSON.parse(this.call(JSON.stringify(request)));
  }

  call(text) {
    const bytes = encoder.encode(text);
    const exports = this.#instance.exports;
    try {
      const at = exports.dream_alloc(bytes.length);
      new Uint8Array(this.memory.buffer, at, bytes.length).set(bytes);
      const packed = BigInt.asUintN(64, exports.dream_call(at, bytes.length));
      const place = Number(packed >> 32n);
      const len = Number(packed & 0xffffffffn);
      return decoder.decode(new Uint8Array(this.memory.buffer, place, len));
    } catch (e) {
      const why = this.#panic ?? (e instanceof Stopped ? e.why : String(e));
      this.#panic = null;
      throw new Stopped(this.#name, why);
    }
  }

  save() {
    const stack = this.#instance.exports.__stack_pointer;
    this.#snapshot = { memory: new Uint8Array(this.memory.buffer).slice(), stack: stack?.value };
  }

  restore() {
    const { memory, stack } = this.#snapshot;
    const now = new Uint8Array(this.memory.buffer);
    now.set(memory);
    now.fill(0, memory.length);
    if (stack !== undefined) this.#instance.exports.__stack_pointer.value = stack;
  }
}

/**
 * The whole WASI surface the app engine gets (decision 0014): the clocks,
 * random bytes, an empty environment, and stdout and stderr to the console.
 * No files, no preopens, no sockets.
 */
export function wasi(guest, log) {
  const EBADF = 8;
  const view = () => new DataView(guest.memory.buffer);
  return {
    clock_time_get(id, _precision, out) {
      const ns = id === 0
        ? BigInt(Date.now()) * 1000000n
        : BigInt(Math.round(performance.now() * 1e6));
      view().setBigUint64(out, ns, true);
      return 0;
    },
    random_get(at, len) {
      crypto.getRandomValues(new Uint8Array(guest.memory.buffer, at, len));
      return 0;
    },
    environ_sizes_get(count, size) {
      view().setUint32(count, 0, true);
      view().setUint32(size, 0, true);
      return 0;
    },
    environ_get() {
      return 0;
    },
    fd_write(fd, iovs, count, written) {
      if (fd !== 1 && fd !== 2) return EBADF;
      const v = view();
      let total = 0;
      let text = "";
      for (let i = 0; i < count; i++) {
        const at = v.getUint32(iovs + i * 8, true);
        const len = v.getUint32(iovs + i * 8 + 4, true);
        text += guest.read(at, len);
        total += len;
      }
      log(text);
      v.setUint32(written, total, true);
      return 0;
    },
    fd_close() {
      return EBADF;
    },
    fd_fdstat_get() {
      return EBADF;
    },
    fd_seek() {
      return EBADF;
    },
    proc_exit(code) {
      throw new Stopped("engine.wasm", `it exited with ${code}`);
    },
  };
}

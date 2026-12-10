import { BrowserStore } from "./store.js";
import { Guest, Stopped, wasi } from "./wasm.js";
import { Pane } from "./surfaces.js";

const HOST_CALLS = { major: 1, minor: 0 };
const MAX_EVENT_VALUE = 64 * 1024;
const NO_SUPERVISOR =
  "Dream in the browser has no supervisor: it runs the kernel and the shell this page loaded, so kernel status, swaps and rollbacks need the native `dream`";
const ANOTHER_TAB =
  "Dream is open in another tab of this browser, and one tab at a time runs its computer. Close that tab, and this one starts.";

const post = (message) => self.postMessage(message);
const json = (value) => JSON.stringify(value);

class Lost extends Error {}

class Supervisor {
  #store;
  #kernel;
  #shell;
  #engine = null;
  #engineModule;
  #build;
  #size;
  #session = null;
  #hungUp = false;
  #pane = new Pane();
  #timer = null;
  #queue = [];
  #running = false;
  #down = null;

  constructor({ store, kernel, engineModule, build, size }) {
    this.#store = store;
    this.#kernel = kernel;
    this.#engineModule = engineModule;
    this.#build = build;
    this.#size = size;
  }

  static async boot({ modules, build, size, key }) {
    const store = await BrowserStore.open();
    let supervisor = null;
    const kernel = Guest.start("kernel.wasm", modules.kernel, (guest) => ({
      dream_host: {
        call: (at, len) => guest.answer(json(supervisor.hostCall(JSON.parse(guest.read(at, len))))),
        take: (at) => guest.take(at),
        panicked: (at, len) => guest.panicked(at, len),
      },
    }));
    supervisor = new Supervisor({ store, kernel, engineModule: modules.engine, build, size });
    const shell = supervisor.#startShell(modules.shell);
    const abi = shell.invoke({ op: "abi" });
    const booted = kernel.invoke({ op: "boot", host_calls: HOST_CALLS, shell_abi: abi, old_apps: null });
    if (booted.Err) throw new Error(`the DreamKernel did not boot: ${json(booted.Err)}`);
    await store.flush();
    supervisor.#shell = shell;
    supervisor.#open(key);
    return supervisor;
  }

  #startShell(module) {
    return Guest.start("shell.wasm", module, (guest) => ({
      dream_shell: {
        syscall: (at, len) => guest.answer(json(this.#syscall(JSON.parse(guest.read(at, len))))),
        app: (at, len) => guest.answer(this.#app(guest.read(at, len))),
        take: (at) => guest.take(at),
        panicked: (at, len) => guest.panicked(at, len),
      },
    }));
  }

  #called(answer) {
    if (answer && "Err" in answer && (answer.Err === "Lost" || answer.Err === "Busy")) {
      throw new Lost(`the kernel refused the call: ${answer.Err}`);
    }
    return answer.Ok;
  }

  #open(key) {
    const fresh = Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, "0")).join("");
    const opened = this.#called(this.#kernel.invoke({ op: "open", key, fresh_key: fresh, kind: "Browser" }));
    if (opened.Err !== undefined) throw new Error("the DreamKernel has no room for a session");
    this.#session = opened.Ok;
    this.#shell.invoke({ op: "start", history: opened.Ok.history, cwd: opened.Ok.cwd });
    post({ session: opened.Ok.key });
  }

  hostCall(call) {
    switch (call.op) {
      case "now":
        return { unix_ms: Date.now(), offset_min: -new Date().getTimezoneOffset() };
      case "monotonic_ms":
        return Math.floor(performance.now());
      case "term_size":
        return this.#size;
      case "hang_up":
        if (this.#session && call.session === this.#session.id) this.#hungUp = true;
        return null;
      case "probe":
        return null;
      default:
        return this.#store.serve(call);
    }
  }

  #syscall(call) {
    return this.#called(this.#kernel.invoke({ op: "syscall", session: this.#session.id, call }));
  }

  #engineGuest() {
    this.#engine ??= Guest.start("engine.wasm", this.#engineModule, (guest) => ({
      wasi_snapshot_preview1: wasi(guest, (text) => console.warn(`engine.wasm: ${text}`)),
      dream_engine: {
        syscall: (at, len) => guest.answer(json(this.#appSyscall(JSON.parse(guest.read(at, len))))),
        write: (at, len) => post({ text: guest.read(at, len) }),
        take: (at) => guest.take(at),
      },
    }));
    return this.#engine;
  }

  #appSyscall(asked) {
    const session = this.#session.id;
    const request = asked.syscall
      ? { op: "app_syscall", session, pid: asked.syscall.pid, call: asked.syscall.call }
      : { op: "app_read_done", session, pid: asked.read_done.pid, keys: asked.read_done.keys };
    try {
      return this.#kernel.invoke(request);
    } catch (e) {
      this.#down = e;
      throw e;
    }
  }

  #app(text) {
    const call = JSON.parse(text);
    if (call.op === "supervise") return json({ Err: NO_SUPERVISOR });
    const limit = call.env.limits.time;
    post({ app: { limit_ms: limit.secs * 1000 + Math.floor(limit.nanos / 1e6) } });
    try {
      return this.#engineGuest().call(text);
    } catch (e) {
      this.#engine = null;
      if (this.#down || !(e instanceof Stopped)) throw this.#down ?? e;
      const crashed = { Crashed: `the app engine stopped (${e.message})` };
      return json(call.op === "load" ? { Err: crashed } : { value: { Err: crashed }, waited_ms: 0, turn_ms: null });
    } finally {
      post({ app: null });
    }
  }

  receive(message) {
    if (message.resize) {
      this.#size = message.resize;
      return;
    }
    if (message.keys !== undefined && message.keys !== "") this.#enqueue({ Keys: message.keys });
    if (message.event) {
      const event = uiEvent(message.event);
      if (event) this.#enqueue({ Event: event });
    }
  }

  start() {
    const stamp = this.#build.stamp ?? null;
    this.#enqueue({ Start: { client: "Browser", version: this.#build.version, stamp } });
  }

  #enqueue(input) {
    this.#queue.push(input);
    if (!this.#running) this.#drain();
  }

  async #drain() {
    this.#running = true;
    try {
      while (this.#queue.length > 0) {
        const input = this.#queue.shift();
        if (input.Keys !== undefined) this.#kernel.invoke({ op: "touched", session: this.#session.id });
        const effects = await this.#update(input);
        this.#apply(effects);
        if (this.#hungUp) {
          this.#hangUp();
          return;
        }
      }
    } catch (e) {
      post({ restart: e instanceof Stopped || e instanceof Lost ? e.message : `a bug stopped it: ${e}` });
      return;
    } finally {
      this.#running = false;
    }
  }

  async #update(first) {
    const effects = [];
    let input = first;
    for (;;) {
      const since = this.#called(this.#kernel.invoke({ op: "begin", session: this.#session.id, input, replay: false }));
      if (since.Err !== undefined) throw new Error(`Dream could not save this line (${since.Err})`);
      await this.#store.flush();
      this.#engine?.export("dream_reset")();
      const updated = this.#shell.invoke({ op: "update", input, since: since.Ok, fault: null });
      const finished = this.#called(this.#kernel.invoke({ op: "finish", session: this.#session.id, left: updated.left }));
      if (finished.done.Err !== undefined) throw new Error(`Dream could not save this line (${finished.done.Err})`);
      await this.#store.flush();
      effects.push(...updated.effects);
      if (!updated.left.more) return effects;
      input = { Keys: "" };
    }
  }

  #apply(effects) {
    for (const effect of effects) {
      if (effect.Output !== undefined) {
        post({ text: effect.Output });
      } else if (effect.Timer) {
        clearTimeout(this.#timer);
        const { id, after_ms } = effect.Timer;
        this.#timer = setTimeout(() => this.#enqueue({ Timer: id }), after_ms);
      } else if (effect.Surface) {
        for (const message of this.#pane.apply(effect.Surface)) post(message);
      }
    }
    for (const message of this.#pane.sync()) post(message);
  }

  #hangUp() {
    const by = this.#kernel.invoke({ op: "killed_by", session: this.#session.id }).Ok;
    post({ ended: by == null ? "Session ended." : `Session ended: killed by session ${by}.` });
  }
}

function uiEvent(event) {
  if (event === null || typeof event !== "object") return null;
  const { app, id, type, value } = event;
  const kinds = ["click", "change", "submit"];
  if (typeof app !== "string" || !/^[A-Za-z][A-Za-z0-9_-]{0,63}$/.test(app)) return null;
  if (typeof id !== "string" || !/^[A-Za-z0-9_.:-]{1,64}$/.test(id)) return null;
  if (!kinds.includes(type)) return null;
  const given = value === undefined || value === null ? null : value;
  if (given !== null && (typeof given !== "string" || new TextEncoder().encode(given).length > MAX_EVENT_VALUE)) return null;
  if ((type === "click") !== (given === null)) return null;
  return given === null ? { app, id, kind: type } : { app, id, kind: type, value: given };
}

async function compile(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`GET ${url}: HTTP ${response.status}`);
  return WebAssembly.compile(await response.arrayBuffer());
}

let supervisor = null;
const early = [];

self.onmessage = (event) => {
  if (event.data.start) {
    run(event.data.start);
  } else if (supervisor) {
    supervisor.receive(event.data);
  } else {
    early.push(event.data);
  }
};

async function run({ size, key }) {
  let tried = false;
  const boot = async () => {
    tried = true;
    try {
      const [kernel, shell, engine, build] = await Promise.all([
        compile(new URL("../wasm/kernel.wasm", import.meta.url)),
        compile(new URL("../wasm/shell.wasm", import.meta.url)),
        compile(new URL("../wasm/engine.wasm", import.meta.url)),
        fetch(new URL("../build.json", import.meta.url)).then((r) => r.json()),
      ]);
      supervisor = await Supervisor.boot({ modules: { kernel, shell, engine }, build, size, key });
      supervisor.start();
      for (const message of early.splice(0)) supervisor.receive(message);
    } catch (e) {
      post({ failed: e instanceof Error ? e.message : String(e) });
      return;
    }
    await new Promise(() => {});
  };
  if (!navigator.locks) {
    await boot();
    return;
  }
  await navigator.locks.request("dream-computer", { ifAvailable: true }, async (lock) => {
    if (lock) await boot();
    else post({ waiting: ANOTHER_TAB });
  });
  if (!tried) await navigator.locks.request("dream-computer", boot);
}

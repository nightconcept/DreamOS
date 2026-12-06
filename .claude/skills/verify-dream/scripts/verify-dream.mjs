#!/usr/bin/env node
// verify-dream: launch Dream, drive it like a user, keep the evidence, clean up.
//
// node .claude/skills/verify-dream/scripts/verify-dream.mjs <command> [options]
// (or `just verify <command> [options]`). Run `help` for the commands.

import { spawn, spawnSync } from "node:child_process";
import {
  appendFileSync, closeSync, existsSync, mkdirSync, mkdtempSync, openSync,
  readFileSync, readdirSync, rmSync, writeFileSync,
} from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..", "..", "..");
const TARGET = resolve(ROOT, process.env.CARGO_TARGET_DIR || "target");
const VERIFY_DIR = resolve(process.env.DREAM_VERIFY_DIR || join(TARGET, "verify"));
const STATE = join(VERIFY_DIR, "current.json");
const ME = "verify-dream";
const READY_MS = 20_000;
const STOP_MS = 5_000;

// ---------------------------------------------------------------- help text

const HELP = {
  main: `${ME}: one way for an agent to launch Dream, drive it like a user,
keep the evidence and clean up. Only one Dream is up at a time (per
evidence folder).

Usage: ${ME} <command> [options]        (just verify <command> [options])

Commands:
  up       Start dream: temp DREAM_HOME, a free port, --no-open
  doctor   Check that Dream is healthy (process, HTTP) and ready (a prompt)
  run      Type lines into the terminal socket; print each line's output
  shot     Open the page in a browser, type, and save a screenshot
  rpc      Call a JSON-RPC method on /rpc, as an agent does, with the token
  restart  Stop dream (Ctrl-C, or --kill for a crash) and start it again
           on the same DREAM_HOME: to check what persists
  down     Stop dream, remove its DREAM_HOME, check nothing is left
  help     Show this, or the help of one command: ${ME} help run

Every command takes --json: then it prints one JSON object on stdout.
Exit codes: 0 done, 1 failed (the message says what to do), 2 bad usage.

Evidence goes to ${rel(VERIFY_DIR)}/<run>/: transcript.txt (paste-ready),
transcript.jsonl (with the raw escapes), shot-*.png and .txt, dream.log
(dream's stdout and stderr), summary.json (from down). down keeps it.
Set DREAM_VERIFY_DIR to use another evidence folder.

Example:
  ${ME} up --name F3-04-r1
  ${ME} doctor
  ${ME} run "mkdir notes" "ls" --expect notes
  ${ME} shot --type "ls\\n" --wait-for notes
  ${ME} down`,
  up: `Usage: ${ME} up [--name <label>] [--bin <path>] [--json]

Starts \`dream up --port 0 --no-open --ready-json\` in the background with a
new temp DREAM_HOME, waits for its ready line, and saves the state in
${rel(STATE)}. The port is the one dream prints (the OS picks a free one).

  --name <label>  Name the evidence folder (letters, digits, - _ .).
                  Default: the UTC time, like 2026-12-05T15-31-52Z.
  --bin <path>    The dream binary. Default: DREAM_BIN, else
                  <CARGO_TARGET_DIR or target>/debug/dream[.exe].
                  Build it first: just build.

Prints the URL, the DREAM_HOME, the pid and the evidence folder.
Fails if a Dream from this tool is already up: run \`${ME} down\` first.`,
  doctor: `Usage: ${ME} doctor [--json]

Checks the Dream that \`up\` started:
  healthy  the process runs, GET / gives 200 with the page, GET /api/config
           gives JSON
  ready    the terminal socket gives a session key and a prompt
It opens one new terminal session and runs no line (so the history does
not change). Exit 0 only when Dream is healthy and ready.`,
  run: `Usage: ${ME} run <line>... [--file <path>] [options]

Types each line and Enter into the terminal socket, one after the other,
in one session, as a user types in the page. After each line it waits for
the next prompt, then prints the line, its rendered output (no escapes)
and its status:
  ok        the prompt came back green
  error     the prompt came back red; "error" names it (drsh::shell::...)
  timeout   no prompt in time; Ctrl-C was sent to stop the line
  closed    the server closed the session (for example after \`kill\`)

  --file <path>       Read more lines from a file, one per line (blank
                      lines are skipped). They run after the arguments.
  --expect <text>     Fail (exit 1) unless the output of some line holds
                      <text>. Repeat it for more texts.
  --timeout <sec>     Wait for each prompt at most this long. Default 30.
  --cols <n>          Terminal width. Default 120. --rows <n>: default 40.
  --new-session       Start a new session. By default run goes on with the
                      session of the last run (same folder, shared history).
                      Variables never carry over between runs: put \`let\`
                      and its use in one run.

Each line is appended to transcript.txt and transcript.jsonl. Exit 0 when
every line got its prompt (an error status is still exit 0) and every
--expect was found.`,
  shot: `Usage: ${ME} shot [--type <text>]... [--key <Key>]... [--wait-for <text>]
                 [--name <label>] [--width N --height N] [--full-page] [--json]

Opens Dream's page in headless Chromium (tests/browser/screenshot.mjs),
types into the terminal, and saves shot-<n>[-label].png with the visible
text in a .txt next to it, in the evidence folder. The page opens its own
session: its folder starts at ~, and it shares files and history.

  --type <text>    Type text. "\\n" presses Enter. Repeatable, in order.
  --key <Key>      Press a key: Enter, Tab, ArrowUp, Control+C ...
  --wait-for <t>   Wait up to 10 s for this text on the screen.

Needs Playwright: cd tests/browser && npm ci && npx playwright install chromium`,
  rpc: `Usage: ${ME} rpc <method> [<params as JSON>] [--no-token] [--json]

POSTs one JSON-RPC 2.0 call to /rpc, as an agent does: with the token from
DREAM_HOME/token as \`Authorization: Bearer <token>\`. Calls run in the
agents' session (kind agent in \`ps\`), on the same files and history as
the terminal. Prints the reply's text and value, or its error.

  Methods: shell.run {"line"}, fs.read {"path"}, fs.write {"path","text"},
           fs.list {"path"}, fs.remove {"path","recursive"}, sys.info
  --no-token   Send no token (the reply is HTTP 401).

Example:
  ${ME} rpc shell.run '{"line": "ls | length"}'
  ${ME} rpc fs.write '{"path": "/home/a.txt", "text": "hi"}'

Each call is appended to transcript.txt and transcript.jsonl. Exit 0 when
the reply is HTTP 200 with a result; 1 for an error reply or another status.`,
  restart: `Usage: ${ME} restart [--kill] [--json]

Stops the dream that \`up\` started and starts it again on the same
DREAM_HOME and, if it is free, the same port. Use it to check what
persists: files and history stay, /tmp is emptied, variables are gone.

  --kill   Stop it with SIGKILL, as a crash or power cut would, not Ctrl-C.
           (On Windows every stop is a kill: TerminateProcess.)

The next run goes on with the saved session. Its output is appended to
dream.log.`,
  down: `Usage: ${ME} down [--json]

Stops the dream that \`up\` started (Ctrl-C first, a kill after ${STOP_MS / 1000} s),
removes its DREAM_HOME, and checks that no process, port or folder is left.
Writes summary.json in the evidence folder, which it keeps. Exit 1 if a
check fails. With nothing up, it does nothing and exits 0.`,
};

function rel(p) {
  const r = relative(ROOT, p);
  return r && !r.startsWith("..") ? r : p;
}

// ---------------------------------------------------------------- output

class Fail extends Error {
  constructor(message, hint, code = 1, extra = {}) {
    super(message);
    this.hint = hint;
    this.code = code;
    this.extra = extra;
  }
}

function emit(json, obj, text) {
  if (json) console.log(JSON.stringify(obj, null, 2));
  else console.log(text);
}

// ---------------------------------------------------------------- args

function parseArgs(argv, spec) {
  // spec: { flag: "bool" | "value" | "list" }
  const opts = { _: [] };
  for (const [k, kind] of Object.entries(spec)) if (kind === "list") opts[k] = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--") { opts._.push(...argv.slice(i + 1)); break; }
    if (!a.startsWith("--") || a === "-") { opts._.push(a); continue; }
    let name = a.slice(2);
    let value;
    const eq = name.indexOf("=");
    if (eq >= 0) { value = name.slice(eq + 1); name = name.slice(0, eq); }
    const kind = spec[name];
    if (!kind) throw new Fail(`unknown option --${name}`, `see: ${ME} help`, 2);
    if (kind === "bool") { opts[name] = true; continue; }
    if (value === undefined) {
      if (i + 1 >= argv.length) throw new Fail(`--${name} needs a value`, `see: ${ME} help`, 2);
      value = argv[++i];
    }
    if (kind === "list") opts[name].push(value);
    else opts[name] = value;
  }
  return opts;
}

function positiveInt(value, flag, fallback) {
  if (value === undefined) return fallback;
  const n = Number(value);
  if (!Number.isInteger(n) || n <= 0) throw new Fail(`${flag} must be a positive whole number, not ${JSON.stringify(value)}`, undefined, 2);
  return n;
}

// ---------------------------------------------------------------- state

function readState() {
  if (!existsSync(STATE)) return null;
  try {
    return JSON.parse(readFileSync(STATE, "utf8"));
  } catch (e) {
    throw new Fail(`cannot read ${rel(STATE)}: ${e.message}`, `delete it after you check no dream from it runs`);
  }
}

function needState() {
  const state = readState();
  if (!state) throw new Fail("Dream is not up", `run: ${ME} up`);
  if (!state.url) throw new Fail(`Dream (pid ${state.pid}) never reported it was ready`, `run: ${ME} down, then: ${ME} up`);
  return state;
}

function writeState(state) {
  mkdirSync(VERIFY_DIR, { recursive: true });
  writeFileSync(STATE, JSON.stringify(state, null, 2) + "\n");
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e.code === "EPERM";
  }
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function dreamBin(flag) {
  if (flag) return resolve(flag);
  if (process.env.DREAM_BIN) return resolve(process.env.DREAM_BIN);
  return join(TARGET, "debug", process.platform === "win32" ? "dream.exe" : "dream");
}

function stamp() {
  return new Date().toISOString().replace(/\.\d+Z$/, "Z").replace(/:/g, "-");
}

function evidence(state, name) {
  return join(state.run_dir, name);
}

// ---------------------------------------------------------------- terminal

// The idle prompt at the end of the output: `❯` in green (32, after a line
// that worked), red (31, after an error) or another color, then a space.
const IDLE = /\r\x1b\[J\x1b\[([0-9;]+)m❯\x1b\[0m $/;
// The submitted line, drawn again after its `❯` when Enter is pressed.
const ECHO = /\x1b\[[0-9;]+m❯\x1b\[0m [^\r]*\r\n/;

/** Text without escape sequences (CSI, OSC, ESC 7 / ESC 8), like the e2e harness's `plain`. */
function plain(text) {
  return text
    // The status repaint of the submitted line's `❯` after a wait (`sleep`).
    .replace(/\x1b7[^\x1b]*(?:\x1b\[[0-9;]*[A-Za-z][^\x1b]*)*\x1b8/g, "")
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "")
    .replace(/\x1b\][^\x07]*(\x07|\x1b\\)/g, "")
    .replace(/\x1b[78]/g, "");
}

function wsUrl(url, query) {
  const u = new URL("/ws/terminal", url);
  u.protocol = u.protocol === "https:" ? "wss:" : "ws:";
  for (const [k, v] of Object.entries(query)) if (v !== undefined) u.searchParams.set(k, String(v));
  return u.toString();
}

/** A terminal session over the WebSocket, like the page's. */
class Term {
  static open(url, query, timeoutMs) {
    return new Promise((done, fail) => {
      const t = new Term();
      const ws = new WebSocket(wsUrl(url, query));
      ws.binaryType = "arraybuffer";
      t.ws = ws;
      const timer = setTimeout(() => fail(new Fail(`the terminal socket did not open in ${timeoutMs / 1000} s`, `run: ${ME} doctor`)), timeoutMs);
      ws.onopen = () => { clearTimeout(timer); done(t); };
      ws.onerror = () => { clearTimeout(timer); fail(new Fail(`cannot open the terminal socket at ${wsUrl(url, query)}`, `is Dream up? run: ${ME} doctor`)); };
      ws.onmessage = (e) => {
        if (typeof e.data === "string") t.screen += e.data;
        else t.controls.push(new TextDecoder().decode(e.data));
        t.wake();
      };
      ws.onclose = (e) => { t.closed = { code: e.code, reason: e.reason }; t.wake(); };
    });
  }

  constructor() {
    this.screen = "";
    this.controls = [];
    this.closed = null;
    this.waiters = [];
  }

  wake() {
    const w = this.waiters;
    this.waiters = [];
    for (const f of w) f();
  }

  /** Wait until `test()` is true; false on timeout or a closed socket. */
  async until(test, timeoutMs) {
    const deadline = Date.now() + timeoutMs;
    while (!test()) {
      if (this.closed) return test();
      const left = deadline - Date.now();
      if (left <= 0) return false;
      await new Promise((r) => {
        const timer = setTimeout(r, left);
        this.waiters.push(() => { clearTimeout(timer); r(); });
      });
    }
    return true;
  }

  sessionKey() {
    for (const c of this.controls) {
      try {
        const key = JSON.parse(c).session;
        if (key) return key;
      } catch {
        // Not JSON: ignore.
      }
    }
    return null;
  }

  send(text) {
    this.ws.send(text);
  }

  async close() {
    if (this.closed) return;
    this.ws.close();
    await this.until(() => false, 2000);
  }
}

/** Split what a line printed into its output, from the text after its echo up to the final prompt. */
function parseLine(slice) {
  const echo = ECHO.exec(slice);
  const idle = IDLE.exec(slice);
  const start = echo ? echo.index + echo[0].length : 0;
  const end = idle ? idle.index : slice.length;
  const raw = slice.slice(start, end);
  let lines = plain(raw).split("\r\n");
  // The region ends with: a blank line, the prompt's info line, and the
  // break after it. A line with no output has no blank line (`clear` neither).
  if (idle) {
    if (lines.length && lines[lines.length - 1] === "") lines.pop();
    lines.pop(); // the info line (clock, folder ...)
    if (lines.length && lines[lines.length - 1] === "") lines.pop();
  }
  const output = lines.join("\n");
  const color = idle ? idle[1] : null;
  const status = color === "32" ? "ok" : color === "31" ? "error" : color ? "unknown" : null;
  const m = /^Error: (\S+)/m.exec(output);
  return { output, status, error: m ? m[1] : null, raw: slice };
}

async function runLine(term, line, timeoutMs) {
  const from = term.screen.length;
  term.send(`${line}\r`);
  const done = await term.until(() => {
    const s = term.screen.slice(from);
    return s.includes("\r\n") && IDLE.test(s);
  }, timeoutMs);
  const slice = term.screen.slice(from);
  if (done) return { line, ...parseLine(slice) };
  const parsed = parseLine(slice);
  if (term.closed) {
    return { line, ...parsed, status: "closed", output: plain(slice.replace(ECHO, "")).replace(/\r\n/g, "\n").trim() };
  }
  // Stop the line, so the session is free for the next run.
  term.send("\x03");
  await term.until(() => IDLE.test(term.screen.slice(from)), 3000);
  return { line, ...parsed, status: "timeout", output: plain(slice.replace(ECHO, "")).replace(/\r\n/g, "\n").trim() };
}

// ---------------------------------------------------------------- commands

/** The url in dream's ready line in `log` after byte `offset`, or null. */
function readyUrl(log, offset) {
  if (!existsSync(log)) return null;
  for (const l of readFileSync(log).subarray(offset).toString("utf8").split(/\r?\n/)) {
    try {
      const j = JSON.parse(l);
      if (j && j.url) return j.url;
    } catch {
      // The banner, not the ready line.
    }
  }
  return null;
}

/**
 * Start `dream up` in the background on `home`, its output appended to
 * `log`, and wait for its ready line. Gives { pid, url, args }.
 */
async function startDream(bin, home, log, port, onSpawn) {
  const offset = existsSync(log) ? readFileSync(log).length : 0;
  const fd = openSync(log, "a");
  const args = ["up", "--port", String(port), "--no-open", "--ready-json"];
  const child = spawn(bin, args, {
    env: { ...process.env, DREAM_HOME: home },
    stdio: ["ignore", fd, fd],
    detached: true,
    windowsHide: true,
  });
  closeSync(fd);
  // Save the pid at once: if this helper is killed before the ready line,
  // `down` can still find and stop the dream.
  if (child.pid && onSpawn) onSpawn(child.pid, offset);
  let spawnError = null;
  child.once("error", (e) => (spawnError = e));
  const output = () => readFileSync(log).subarray(offset).toString("utf8");

  const deadline = Date.now() + READY_MS;
  let url = null;
  while (Date.now() < deadline) {
    url = readyUrl(log, offset);
    if (url || spawnError || child.exitCode !== null || child.signalCode !== null) break;
    await sleep(50);
  }
  if (!url) {
    if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    const tail = output().trim().split(/\r?\n/).slice(-5).join("\n");
    const why = spawnError ? `cannot start ${bin}: ${spawnError.message}`
      : child.exitCode !== null || child.signalCode !== null ? `dream exited (${child.exitCode ?? child.signalCode}) before it was ready`
      : `dream printed no ready line in ${READY_MS / 1000} s`;
    throw new Fail(why, `read ${rel(log)}${tail ? `; its end:\n${tail}` : ""}`);
  }
  child.unref();
  return { pid: child.pid, url, args };
}

/**
 * Stop dream: Ctrl-C (SIGINT) and a SIGKILL after STOP_MS, or SIGKILL at
 * once with `kill`. Windows has no signals here: TerminateProcess, which is
 * a kill. Gives { gone, how }.
 */
async function stopDream(pid, kill) {
  let how = "it had already stopped";
  if (alive(pid)) {
    if (process.platform === "win32") {
      process.kill(pid);
      how = "TerminateProcess (a kill)";
    } else if (kill) {
      process.kill(pid, "SIGKILL");
      how = "SIGKILL (a crash)";
    } else {
      process.kill(pid, "SIGINT");
      how = "Ctrl-C (SIGINT)";
      if (!(await waitGone(pid, STOP_MS))) {
        process.kill(pid, "SIGKILL");
        how = `SIGKILL, after Ctrl-C did not stop it in ${STOP_MS / 1000} s`;
      }
    }
  }
  return { gone: await waitGone(pid, STOP_MS), how };
}

async function cmdUp(argv) {
  const o = parseArgs(argv, { name: "value", bin: "value", json: "bool", help: "bool" });
  if (o.help) return help("up");
  if (o._.length) throw new Fail(`unexpected argument ${o._[0]}`, `see: ${ME} help up`, 2);
  if (o.name !== undefined && !/^[A-Za-z0-9._-]+$/.test(o.name)) {
    throw new Fail(`--name may hold only letters, digits, - _ and .: ${JSON.stringify(o.name)}`, undefined, 2);
  }
  const old = readState();
  if (old && alive(old.pid)) {
    throw new Fail(`Dream is already up (pid ${old.pid}, ${old.url ?? "not ready"})`, `run: ${ME} down`);
  }
  let stale = null;
  if (old) {
    // A run whose dream died: clean up what it left, then start fresh.
    rmSync(old.home, { recursive: true, force: true, maxRetries: 5 });
    rmSync(STATE, { force: true });
    stale = `cleaned up a run whose dream had stopped (pid ${old.pid}, ${rel(old.run_dir)})`;
  }
  const bin = dreamBin(o.bin);
  if (!existsSync(bin)) throw new Fail(`the dream binary is not at ${bin}`, "build it: just build (or pass --bin, or set DREAM_BIN)");

  const name = o.name || stamp();
  const runDir = join(VERIFY_DIR, name);
  if (existsSync(runDir) && readdirSync(runDir).length) {
    throw new Fail(`the evidence folder ${rel(runDir)} already holds files`, "pick another --name, or move that folder");
  }
  mkdirSync(runDir, { recursive: true });
  const home = mkdtempSync(join(tmpdir(), "dream-verify-"));
  const log = join(runDir, "dream.log");
  const state = {
    pid: null, url: null, port: null, home, bin, log_offset: 0,
    run_dir: runDir, started: new Date().toISOString(), session: null, runs: 0, shots: 0,
  };
  let started;
  try {
    // The state holds the pid from the spawn on, before the ready line.
    started = await startDream(bin, home, log, 0, (pid, offset) => {
      Object.assign(state, { pid, log_offset: offset });
      writeState(state);
    });
  } catch (e) {
    rmSync(home, { recursive: true, force: true, maxRetries: 5 });
    rmSync(STATE, { force: true });
    throw e;
  }
  const { pid, url, args } = started;
  Object.assign(state, { pid, url, port: Number(new URL(url).port) });
  writeState(state);
  appendFileSync(evidence(state, "transcript.txt"),
    `# verify-dream run ${name}\n# dream ${args.join(" ")} (pid ${state.pid}) at ${url}\n# DREAM_HOME ${home} (temp, removed by down)\n\n`);
  emit(o.json, { ok: true, ...state, stale },
    `${stale ? `note: ${stale}\n` : ""}Dream is up.
  url:       ${url}
  pid:       ${state.pid}
  DREAM_HOME ${home}
  evidence:  ${rel(runDir)}
Next: ${ME} doctor`);
}

async function httpCheck(url, path) {
  const res = await fetch(new URL(path, url), { signal: AbortSignal.timeout(10_000) });
  return { status: res.status, body: await res.text() };
}

async function cmdDoctor(argv) {
  const o = parseArgs(argv, { json: "bool", help: "bool" });
  if (o.help) return help("doctor");
  const state = needState();
  const checks = [];
  const check = (name, ok, detail) => checks.push({ name, ok, detail });

  check("process", alive(state.pid), alive(state.pid) ? `pid ${state.pid} runs` : `pid ${state.pid} is not running`);
  try {
    const page = await httpCheck(state.url, "/");
    const ok = page.status === 200 && page.body.includes("<title>Dream</title>");
    check("page", ok, `GET / gave ${page.status}${ok ? " with the Dream page" : ""}`);
  } catch (e) {
    check("page", false, `GET / failed: ${e.cause?.code || e.message}`);
  }
  try {
    const cfg = await httpCheck(state.url, "/api/config");
    JSON.parse(cfg.body);
    check("config", cfg.status === 200, `GET /api/config gave ${cfg.status}: ${cfg.body.trim()}`);
  } catch (e) {
    check("config", false, `GET /api/config failed: ${e.cause?.code || e.message}`);
  }
  const healthy = checks.every((c) => c.ok);
  let ready = false;
  if (healthy) {
    try {
      const term = await Term.open(state.url, { cols: 120, rows: 40 }, 10_000);
      const prompt = await term.until(() => term.sessionKey() && IDLE.test(term.screen), 10_000);
      const greeting = plain(term.screen).split("\r\n")[0].trim();
      ready = Boolean(prompt);
      check("terminal", ready, ready ? `session ${term.sessionKey()}, greeting "${greeting}", prompt shown`
        : term.closed ? `the socket closed: ${plain(term.screen).trim() || `code ${term.closed.code}`}` : "no session key and prompt in 10 s");
      await term.close();
    } catch (e) {
      check("terminal", false, e.message);
    }
  } else {
    check("terminal", false, "skipped: Dream is not healthy");
  }
  const result = { ok: healthy && ready, healthy, ready, url: state.url, pid: state.pid, checks };
  const text = [
    ...checks.map((c) => `${c.ok ? "ok  " : "FAIL"} ${c.name.padEnd(8)} ${c.detail}`),
    healthy && ready ? "Dream is healthy and ready." : `Dream is ${healthy ? "healthy but not ready" : "not healthy"}. Read ${rel(evidence(state, "dream.log"))}, then: ${ME} down && ${ME} up`,
  ].join("\n");
  emit(o.json, result, text);
  if (!result.ok) process.exitCode = 1;
}

async function cmdRun(argv) {
  const o = parseArgs(argv, {
    file: "value", expect: "list", timeout: "value", cols: "value", rows: "value",
    "new-session": "bool", json: "bool", help: "bool",
  });
  if (o.help) return help("run");
  const lines = [...o._];
  if (o.file) {
    let text;
    try {
      text = readFileSync(resolve(o.file), "utf8");
    } catch (e) {
      throw new Fail(`cannot read --file ${o.file}: ${e.code || e.message}`, undefined, 2);
    }
    lines.push(...text.split(/\r?\n/).filter((l) => l.trim() !== ""));
  }
  if (!lines.length) throw new Fail("no line to run", `give lines: ${ME} run "ls" "pwd" (see ${ME} help run)`, 2);
  for (const l of lines) {
    if (l.trim() === "") throw new Fail("a line is empty", "drop it: an empty line runs nothing", 2);
    if (/[\r\n]/.test(l)) throw new Fail(`a line holds a line break: ${JSON.stringify(l)}`, "give each line as its own argument", 2);
  }
  const timeoutMs = positiveInt(o.timeout, "--timeout", 30) * 1000;
  const cols = positiveInt(o.cols, "--cols", 120);
  const rows = positiveInt(o.rows, "--rows", 40);
  const state = needState();
  if (!alive(state.pid)) throw new Fail(`dream (pid ${state.pid}) is not running`, `read ${rel(evidence(state, "dream.log"))}, then: ${ME} down && ${ME} up`);

  const wanted = o["new-session"] ? undefined : state.session || undefined;
  const term = await Term.open(state.url, { cols, rows, session: wanted }, 10_000);
  const ready = await term.until(() => term.sessionKey() && IDLE.test(term.screen), 10_000);
  if (!ready) {
    await term.close();
    const why = term.closed ? `the session closed: ${plain(term.screen).trim() || `code ${term.closed.code}`}` : "no prompt in 10 s";
    throw new Fail(`the terminal is not ready (${why})`, `run: ${ME} doctor`);
  }
  const session = term.sessionKey();
  const resumed = wanted ? session === wanted : false;
  const results = [];
  for (const line of lines) {
    const r = await runLine(term, line, timeoutMs);
    results.push(r);
    if (r.status === "closed") break;
  }
  await term.close();

  state.session = session;
  state.runs += 1;
  writeState(state);

  const expects = o.expect.map((text) => ({ text, found: results.some((r) => r.output.includes(text)) }));
  const transcript = evidence(state, "transcript.txt");
  const head = `## run ${state.runs} (session ${session.slice(0, 8)}${resumed ? ", resumed" : wanted ? ", new: the old one was gone" : ", new"}, ${cols}x${rows})`;
  const body = results.map(showResult).join("\n\n");
  const tail = expects.map((e) => `[expect ${JSON.stringify(e.text)}: ${e.found ? "found" : "NOT FOUND"}]`).join("\n");
  appendFileSync(transcript, `${head}\n${body}${tail ? `\n${tail}` : ""}\n\n`);
  for (const r of results) {
    appendFileSync(evidence(state, "transcript.jsonl"), JSON.stringify({
      run: state.runs, time: new Date().toISOString(), session, ...r,
    }) + "\n");
  }

  const unfinished = results.filter((r) => r.status === "timeout" || r.status === "closed");
  const skipped = lines.length - results.length;
  const missing = expects.filter((e) => !e.found);
  const ok = !unfinished.length && !missing.length && !skipped;
  const out = results.map(({ raw, ...r }) => r);
  const problems = [
    ...unfinished.map((r) => `${JSON.stringify(r.line)}: ${r.status === "timeout" ? `no prompt in ${timeoutMs / 1000} s (Ctrl-C sent); raise --timeout if it is slow` : "the server closed the session"}`),
    ...(skipped ? [`${skipped} line(s) did not run: the session closed`] : []),
    ...missing.map((e) => `--expect ${JSON.stringify(e.text)} is not in the output`),
  ];
  emit(o.json, { ok, session, resumed, results: out, expect: expects, transcript: transcript, problems },
    `${body}${tail ? `\n${tail}` : ""}${problems.length ? `\n\nFAIL ${problems.join("\nFAIL ")}` : ""}\n(transcript: ${rel(transcript)})`);
  if (!ok) process.exitCode = 1;
}

async function cmdRpc(argv) {
  const o = parseArgs(argv, { "no-token": "bool", json: "bool", help: "bool" });
  if (o.help) return help("rpc");
  const [method, params, ...extra] = o._;
  if (!method) throw new Fail("no method to call", `give one: ${ME} rpc sys.info (see ${ME} help rpc)`, 2);
  if (extra.length) throw new Fail(`unexpected argument ${extra[0]}`, "give the params as one JSON argument", 2);
  let parsed;
  if (params !== undefined) {
    try {
      parsed = JSON.parse(params);
    } catch (e) {
      throw new Fail(`the params are not JSON: ${e.message}`, `like: ${ME} rpc shell.run '{"line": "ls"}'`, 2);
    }
  }
  const state = needState();
  const headers = { "content-type": "application/json" };
  if (!o["no-token"]) {
    let token;
    try {
      token = readFileSync(join(state.home, "token"), "utf8").trim();
    } catch (e) {
      throw new Fail(`cannot read the token: ${e.code || e.message}`, `run: ${ME} doctor`);
    }
    headers.authorization = `Bearer ${token}`;
  }
  const call = { jsonrpc: "2.0", id: 1, method, ...(parsed === undefined ? {} : { params: parsed }) };
  let res;
  try {
    res = await fetch(new URL("/rpc", state.url), {
      method: "POST", headers, body: JSON.stringify(call), signal: AbortSignal.timeout(60_000),
    });
  } catch (e) {
    throw new Fail(`POST /rpc failed: ${e.cause?.code || e.message}`, `run: ${ME} doctor`);
  }
  const body = await res.text();
  let reply = null;
  try {
    reply = JSON.parse(body);
  } catch {
    reply = null;
  }
  const ok = res.status === 200 && Boolean(reply?.result);
  const shown = reply?.result
    ? `${reply.result.text}${reply.result.text && !reply.result.text.endsWith("\n") ? "\n" : ""}value: ${JSON.stringify(reply.result.value)}\n[ok]`
    : reply?.error
      ? `${reply.error.data?.text ?? ""}[error ${reply.error.code}${reply.error.data?.name ? ` ${reply.error.data.name}` : ""}] ${reply.error.message}`
      : `[HTTP ${res.status}] ${body}`;
  const head = `rpc ${method}${params === undefined ? "" : ` ${params}`}${o["no-token"] ? " (no token)" : ""}`;
  appendFileSync(evidence(state, "transcript.txt"), `## ${head}\nHTTP ${res.status}\n${shown}\n\n`);
  appendFileSync(evidence(state, "transcript.jsonl"), JSON.stringify({
    rpc: method, time: new Date().toISOString(), params: parsed ?? null, status: res.status, reply: reply ?? body,
  }) + "\n");
  emit(o.json, { ok, status: res.status, reply: reply ?? body }, `❯ ${head}\nHTTP ${res.status}\n${shown}`);
  if (!ok) process.exitCode = 1;
}

function showResult(r) {
  const status = r.status === "error" && r.error ? `error ${r.error}` : r.status;
  return `❯ ${r.line}\n${r.output ? `${r.output}\n` : ""}[${status}]`;
}

async function cmdShot(argv) {
  const o = parseArgs(argv, {
    type: "list", key: "list", "wait-for": "value", name: "value", width: "value", height: "value",
    "full-page": "bool", json: "bool", help: "bool",
  });
  if (o.help) return help("shot");
  if (o._.length) throw new Fail(`unexpected argument ${o._[0]}`, `use --type to type text (see ${ME} help shot)`, 2);
  if (o.name !== undefined && !/^[A-Za-z0-9._-]+$/.test(o.name)) {
    throw new Fail(`--name may hold only letters, digits, - _ and .: ${JSON.stringify(o.name)}`, undefined, 2);
  }
  const state = needState();
  if (!alive(state.pid)) throw new Fail(`dream (pid ${state.pid}) is not running`, `read ${rel(evidence(state, "dream.log"))}, then: ${ME} down && ${ME} up`);
  const browserDir = join(ROOT, "tests", "browser");
  if (!existsSync(join(browserDir, "node_modules", "@playwright", "test"))) {
    throw new Fail("Playwright is not installed", "run: cd tests/browser && npm ci && npx playwright install chromium");
  }
  const n = state.shots + 1;
  const png = evidence(state, `shot-${n}${o.name ? `-${o.name}` : ""}.png`);
  // Keep the order of --type and --key as given on the command line.
  const steps = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    for (const flag of ["type", "key"]) {
      if (a === `--${flag}`) steps.push(`--${flag}`, argv[++i]);
      else if (a.startsWith(`--${flag}=`)) steps.push(`--${flag}`, a.slice(flag.length + 3));
    }
  }
  const args = [join(browserDir, "screenshot.mjs"), state.url, "--out", png, ...steps];
  if (o["wait-for"] !== undefined) args.push("--wait-for", o["wait-for"]);
  if (o.width !== undefined) args.push("--width", String(positiveInt(o.width, "--width")));
  if (o.height !== undefined) args.push("--height", String(positiveInt(o.height, "--height")));
  if (o["full-page"]) args.push("--full-page");
  const r = spawnSync(process.execPath, args, { cwd: browserDir, encoding: "utf8", timeout: 120_000 });
  const outLine = (r.stdout || "").trim().split(/\r?\n/).pop() || "";
  if (r.status !== 0 || outLine.startsWith("ERROR")) {
    const why = outLine.replace(/^ERROR screenshot: /, "") || (r.error ? r.error.message : (r.stderr || "").trim().split("\n")[0]) || `exit ${r.status}`;
    throw new Fail(`the screenshot failed: ${why}`, /chromium is not installed/.test(why)
      ? "run: cd tests/browser && npx playwright install chromium"
      : `check the page with: ${ME} doctor`);
  }
  state.shots = n;
  writeState(state);
  const txt = png.replace(/\.png$/, ".txt");
  const shown = existsSync(txt) ? readFileSync(txt, "utf8") : "";
  appendFileSync(evidence(state, "transcript.txt"),
    `## shot ${n}: ${rel(png)}\n# ${steps.concat(o["wait-for"] !== undefined ? ["--wait-for", o["wait-for"]] : []).map((s) => JSON.stringify(s)).join(" ")}\n${shown}\n`);
  emit(o.json, { ok: true, png, txt, text: shown },
    `${png}\n(visible text: ${txt}; read the PNG to see the page)`);
}

function portOpen(port) {
  return new Promise((done) => {
    const sock = connect({ host: "127.0.0.1", port });
    const end = (open) => { sock.destroy(); done(open); };
    // A refused loopback connect takes about 2 s on Windows: wait longer.
    sock.setTimeout(10_000, () => end(true));
    sock.once("connect", () => end(true));
    sock.once("error", () => end(false));
  });
}

/**
 * Wait at most `ms` for dream (`pid`) to be gone: on Windows, until the
 * system has closed all its files too, so its DREAM_HOME can be removed.
 * Gives false if it is still there then.
 */
async function waitGone(pid, ms) {
  if (process.platform === "win32") return waitReleased(pid, ms);
  const deadline = Date.now() + ms;
  while (alive(pid)) {
    if (Date.now() > deadline) return false;
    await sleep(50);
  }
  return true;
}

/**
 * Windows: wait at most `ms` until the process object of `pid` is signaled.
 * A killed process gets its exit code (so `alive` is false) before the
 * system has closed its handles; until then SQLite's files in DREAM_HOME
 * are still open, and removing it fails with EPERM. The object is signaled
 * only after every handle and mapped file of the process is closed. Node
 * cannot wait on a pid it did not spawn, so PowerShell does.
 */
function waitReleased(pid, ms) {
  const script = [
    `try { $p = [System.Diagnostics.Process]::GetProcessById(${Number(pid)}) } catch { exit 0 }`,
    `if ($p.WaitForExit(${Number(ms)})) { exit 0 } else { exit 1 }`,
  ].join("; ");
  const r = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], {
    windowsHide: true,
    timeout: ms + 30_000,
  });
  if (r.error) throw new Fail(`cannot wait for dream (pid ${pid}) to end: ${r.error.message}`, "this is a bug in verify-dream; report it with the command you ran");
  return r.status === 0;
}

async function cmdDown(argv) {
  const o = parseArgs(argv, { json: "bool", help: "bool" });
  if (o.help) return help("down");
  const state = readState();
  if (!state) {
    emit(o.json, { ok: true, nothing: true, checks: [] }, "Nothing is up: nothing to clean up.");
    return;
  }
  const checks = [];
  const { gone, how } = await stopDream(state.pid, false);
  checks.push({ name: "process", ok: gone, detail: gone ? `pid ${state.pid} stopped: ${how}` : `pid ${state.pid} still runs; stop it by hand` });
  // A dream that never reported ready has no url in the state: take the port
  // from its ready line in the log, if it printed one.
  const url = state.url || readyUrl(join(state.run_dir, "dream.log"), state.log_offset || 0);
  const port = url ? Number(new URL(url).port) : state.port;
  if (port) {
    const open = await portOpen(port);
    checks.push({ name: "port", ok: !open, detail: open ? `port ${port} still answers; find its owner and stop it` : `port ${port} is closed` });
  } else {
    checks.push({ name: "port", ok: true, detail: "dream never printed its port, so there is none to close" });
  }
  rmSync(state.home, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  const left = existsSync(state.home);
  checks.push({ name: "home", ok: !left, detail: left ? `${state.home} is still there; remove it by hand` : `${state.home} is removed` });
  const ok = checks.every((c) => c.ok);
  const summary = {
    ok, url: state.url, pid: state.pid, home: state.home, started: state.started,
    stopped: new Date().toISOString(), runs: state.runs, shots: state.shots, checks,
  };
  writeFileSync(evidence(state, "summary.json"), JSON.stringify(summary, null, 2) + "\n");
  appendFileSync(evidence(state, "transcript.txt"),
    `## down\n${checks.map((c) => `${c.ok ? "ok  " : "FAIL"} ${c.name.padEnd(8)} ${c.detail}`).join("\n")}\n`);
  rmSync(STATE, { force: true });
  const files = existsSync(state.run_dir) ? readdirSync(state.run_dir).sort() : [];
  emit(o.json, { ...summary, run_dir: state.run_dir, files: files.map((f) => join(state.run_dir, f)) }, [
    ...checks.map((c) => `${c.ok ? "ok  " : "FAIL"} ${c.name.padEnd(8)} ${c.detail}`),
    `Evidence kept in ${rel(state.run_dir)}: ${files.join(", ")}`,
  ].join("\n"));
  if (!ok) process.exitCode = 1;
}

function help(topic) {
  const text = HELP[topic];
  if (!text) throw new Fail(`no help for ${JSON.stringify(topic)}`, `commands: ${Object.keys(HELP).filter((k) => k !== "main").join(", ")}`, 2);
  console.log(text);
}

// ---------------------------------------------------------------- main

async function cmdRestart(argv) {
  const o = parseArgs(argv, { kill: "bool", json: "bool", help: "bool" });
  if (o.help) return help("restart");
  if (o._.length) throw new Fail(`unexpected argument ${o._[0]}`, `see: ${ME} help restart`, 2);
  const state = needState();
  const before = { pid: state.pid, url: state.url };
  const { gone, how } = await stopDream(state.pid, o.kill);
  if (!gone) throw new Fail(`dream (pid ${state.pid}) did not stop`, "stop it by hand, then run restart again");
  const log = evidence(state, "dream.log");
  // Ask for the same port, so the page's address stays; dream takes the
  // next free one if it is still taken.
  state.restarts = (state.restarts || 0) + 1;
  const { pid, url } = await startDream(state.bin, state.home, log, state.port, (newPid, offset) => {
    Object.assign(state, { pid: newPid, url: null, log_offset: offset });
    writeState(state);
  });
  Object.assign(state, { pid, url, port: Number(new URL(url).port) });
  writeState(state);
  appendFileSync(evidence(state, "transcript.txt"),
    `## restart ${state.restarts}: stopped pid ${before.pid} with ${how}; pid ${pid} at ${url}, same DREAM_HOME\n\n`);
  emit(o.json, { ok: true, stopped: before, how, pid, url, port: state.port, home: state.home },
    `Dream restarted on the same DREAM_HOME.
  stopped:   pid ${before.pid}, with ${how}
  url:       ${url}${url === before.url ? " (same)" : ` (was ${before.url})`}
  pid:       ${pid}
The next run goes on with the saved session (folder and history, no variables).`);
}

const COMMANDS = { up: cmdUp, doctor: cmdDoctor, run: cmdRun, shot: cmdShot, rpc: cmdRpc, restart: cmdRestart, down: cmdDown };

async function main() {
  const [cmd, ...rest] = process.argv.slice(2);
  if (!cmd || cmd === "help" || cmd === "--help" || cmd === "-h") return help(rest[0] || "main");
  const f = COMMANDS[cmd];
  if (!f) throw new Fail(`unknown command ${JSON.stringify(cmd)}`, `commands: up, doctor, run, shot, rpc, restart, down (see ${ME} help)`, 2);
  await f(rest);
}

main().catch((e) => {
  const json = process.argv.includes("--json");
  const fail = e instanceof Fail ? e : new Fail(e.message || String(e), "this is a bug in verify-dream; report it with the command you ran");
  if (json) console.log(JSON.stringify({ ok: false, error: fail.message, hint: fail.hint ?? null, ...fail.extra }, null, 2));
  else console.error(`${ME}: ${fail.message}${fail.hint ? `\n  ${fail.hint}` : ""}`);
  process.exitCode = fail.code;
});

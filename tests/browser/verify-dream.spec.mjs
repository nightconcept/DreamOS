// F3-04: the verify-dream helper (.claude/skills/verify-dream/scripts/verify-dream.mjs)
// launches Dream, drives it through the terminal socket and the page, keeps
// the evidence and cleans up. These tests run it as an agent does, so the
// skill cannot rot.

import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { dreamBin } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const HELPER = join(ROOT, ".claude", "skills", "verify-dream", "scripts", "verify-dream.mjs");
const FEATURES = join(ROOT, ".claude", "skills", "verify-dream", "features");
const TARGET = resolve(ROOT, process.env.CARGO_TARGET_DIR || "target");

/** A fresh evidence folder for one test, under target/. */
function verifyDir(name) {
  const dir = join(TARGET, "browser", "verify-dream", `${name}-${process.pid}`);
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  return dir;
}

/** Run the helper; give its exit code and its parsed --json output. */
function helper(dir, ...args) {
  return helperWith({}, dir, ...args);
}

function helperWith(extraEnv, dir, ...args) {
  const r = spawnSync(process.execPath, [HELPER, ...args, "--json"], {
    env: { ...process.env, DREAM_VERIFY_DIR: dir, DREAM_BIN: dreamBin(), ...extraEnv },
    encoding: "utf8",
    timeout: 120_000,
  });
  let json;
  try {
    json = JSON.parse(r.stdout);
  } catch {
    throw new Error(`verify-dream ${args.join(" ")} printed no JSON (exit ${r.status}):\n${r.stdout}\n${r.stderr}`);
  }
  return { code: r.status, json };
}

function portOpen(port) {
  return new Promise((done) => {
    const sock = connect({ host: "127.0.0.1", port });
    sock.once("connect", () => { sock.destroy(); done(true); });
    sock.once("error", () => done(false));
  });
}

test("verify-dream launches Dream, drives it, keeps the evidence and leaves nothing behind", async () => {
  test.setTimeout(180_000);
  const dir = verifyDir("end-to-end");
  try {
    const up = helper(dir, "up", "--name", "e2e");
    expect(up.code, JSON.stringify(up.json)).toBe(0);
    expect(up.json.url).toMatch(/^http:\/\/127\.0\.0\.1:\d+$/);
    expect(existsSync(up.json.home)).toBe(true);
    const runDir = join(dir, "e2e");
    expect(up.json.run_dir).toBe(runDir);

    // A second up while one runs is refused, and says what to do.
    const again = helper(dir, "up");
    expect(again.code).toBe(1);
    expect(again.json.error).toContain("already up");
    expect(again.json.hint).toContain("down");

    const doctor = helper(dir, "doctor");
    expect(doctor.code, JSON.stringify(doctor.json)).toBe(0);
    expect(doctor.json).toMatchObject({ ok: true, healthy: true, ready: true });
    expect(doctor.json.checks.map((c) => c.name)).toEqual(["process", "page", "config", "terminal"]);

    const run = helper(dir, "run", "mkdir notes", "ls", "nope", "let x = 3", "$x + 1", "--expect", "notes");
    expect(run.code, JSON.stringify(run.json)).toBe(0);
    expect(run.json.results.map((r) => [r.line, r.status, r.error])).toEqual([
      ["mkdir notes", "ok", null],
      ["ls", "ok", null],
      ["nope", "error", "drsh::parser::unknown_command"],
      ["let x = 3", "ok", null],
      ["$x + 1", "ok", null],
    ]);
    expect(run.json.results[0].output).toBe("");
    expect(run.json.results[1].output).toContain("│ 0 │ notes │ dir  │");
    expect(run.json.results[2].output).toMatch(/^Error: drsh::parser::unknown_command\n {2}× unknown command `nope`/);
    expect(run.json.results[4].output).toBe("4");

    const rpc = helper(dir, "rpc", "shell.run", '{"line": "ls | get name"}');
    expect(rpc.code, JSON.stringify(rpc.json)).toBe(0);
    expect(rpc.json.reply.result.value).toEqual(["notes"]);
    const written = helper(dir, "rpc", "fs.write", '{"path": "/home/notes/r.txt", "text": "from rpc"}');
    expect(written.code, JSON.stringify(written.json)).toBe(0);
    const failed = helper(dir, "rpc", "fs.read", '{"path": "nope.txt"}');
    expect(failed.code).toBe(1);
    expect(failed.json.reply.error.data.name).toBe("drsh::shell::not_found");
    const refused = helper(dir, "rpc", "sys.info", "--no-token");
    expect(refused.code).toBe(1);
    expect(refused.json.status).toBe(401);
    const seen = helper(dir, "run", "cat notes/r.txt");
    expect(seen.json.results[0].output).toBe("from rpc");

    // The feature map has a file for each builtin family that `help` lists.
    const families = helper(dir, "run", "help | get family | uniq | to text");
    const names = families.json.results[0].output.split("\n").filter((f) => f !== "topic");
    expect(names).toContain("files");
    for (const family of names) {
      expect(existsSync(join(FEATURES, `${family}.md`)), `features/${family}.md`).toBe(true);
    }

    // The next run goes on in the same session: same folder, no variables.
    const cd = helper(dir, "run", "cd notes");
    expect(cd.code).toBe(0);
    const resumed = helper(dir, "run", "pwd", "sleep 1sec");
    expect(resumed.json.resumed).toBe(true);
    expect(resumed.json.results.map((r) => [r.output, r.status])).toEqual([["/home/notes", "ok"], ["", "ok"]]);

    // restart --kill crashes dream and starts it on the same DREAM_HOME:
    // files and the folder persist, /tmp is emptied, variables are gone.
    helper(dir, "run", "\"keep me\" | save a.txt", "\"scratch\" | save /tmp/s.txt", "let y = 1");
    const restart = helper(dir, "restart", "--kill");
    expect(restart.code, JSON.stringify(restart.json)).toBe(0);
    expect(restart.json.pid).not.toBe(up.json.pid);
    expect(restart.json.home).toBe(up.json.home);
    const after = helper(dir, "run", "pwd", "cat a.txt", "ls /tmp | length", "$y");
    expect(after.json.results.map((r) => [r.output.split("\n")[0], r.status])).toEqual([
      ["/home/notes", "ok"],
      ["keep me", "ok"],
      ["0", "ok"],
      ["Error: drsh::shell::variable_not_found", "error"],
    ]);

    // A missing --expect fails the run, and a stuck line times out.
    const missing = helper(dir, "run", "echo hello", "sleep 10sec", "echo after", "--expect", "goodbye", "--timeout", "2");
    expect(missing.code).toBe(1);
    expect(missing.json.results.map((r) => r.status)).toEqual(["ok", "timeout", "ok"]);
    expect(missing.json.expect).toEqual([{ text: "goodbye", found: false }]);
    expect(missing.json.problems.join("\n")).toContain("--expect \"goodbye\" is not in the output");

    const shot = helper(dir, "shot", "--type", "ls /\\n", "--wait-for", "/config", "--name", "ls");
    expect(shot.code, JSON.stringify(shot.json)).toBe(0);
    expect(shot.json.png).toBe(join(runDir, "shot-1-ls.png"));
    expect(existsSync(shot.json.png)).toBe(true);
    expect(readFileSync(shot.json.txt, "utf8")).toContain("/config");

    const down = helper(dir, "down");
    expect(down.code, JSON.stringify(down.json)).toBe(0);
    expect(down.json.checks.map((c) => [c.name, c.ok])).toEqual([["process", true], ["port", true], ["home", true]]);

    // Nothing is left: no process, port, DREAM_HOME or state.
    expect(await portOpen(restart.json.port)).toBe(false);
    expect(existsSync(up.json.home)).toBe(false);
    expect(existsSync(join(dir, "current.json"))).toBe(false);
    let running = true;
    try { process.kill(restart.json.pid, 0); } catch { running = false; }
    expect(running).toBe(false);

    // The evidence survived the cleanup.
    for (const f of ["dream.log", "transcript.txt", "transcript.jsonl", "summary.json", "shot-1-ls.png", "shot-1-ls.txt"]) {
      expect(existsSync(join(runDir, f)), f).toBe(true);
    }
    const transcript = readFileSync(join(runDir, "transcript.txt"), "utf8");
    expect(transcript).toContain("❯ ls\n╭");
    expect(transcript).toContain("[error drsh::parser::unknown_command]");
    expect(transcript).toContain("❯ pwd\n/home/notes\n[ok]");
    expect(transcript).toContain("## shot 1:");
    expect(transcript).toContain("## restart 1: stopped pid");
    expect(transcript).toContain("ok   home");
    expect(readFileSync(join(runDir, "dream.log"), "utf8")).toContain("DREAM v");
    expect(JSON.parse(readFileSync(join(runDir, "summary.json"), "utf8")).ok).toBe(true);
  } finally {
    helper(dir, "down");
  }
});

test("down cleans up a dream whose helper was killed before the ready line", async () => {
  test.skip(process.platform === "win32", "the slow start uses a shell script");
  test.setTimeout(60_000);
  const dir = verifyDir("killed-helper");
  // A slow binary: it waits 3 s, then becomes the real dream (same pid).
  const slow = join(dir, "slow-dream.sh");
  writeFileSync(slow, `#!/bin/sh\ntrap 'exit 130' INT TERM\nsleep 3 &\nwait $!\nexec "${dreamBin()}" "$@"\n`);
  chmodSync(slow, 0o755);
  const env = { DREAM_VERIFY_DIR: dir, DREAM_BIN: slow };
  const up = spawn(process.execPath, [HELPER, "up", "--name", "killed", "--json"], { env: { ...process.env, ...env }, stdio: "ignore" });
  const statePath = join(dir, "current.json");
  let pid = null;
  let home = null;
  try {
    for (let i = 0; i < 100 && !existsSync(statePath); i++) await new Promise((r) => setTimeout(r, 50));
    // The state must exist while dream is still starting.
    expect(existsSync(statePath), "current.json is written right after the spawn").toBe(true);
    const saved = JSON.parse(readFileSync(statePath, "utf8"));
    ({ pid, home } = saved);
    expect(pid).toBeGreaterThan(0);
    expect(saved.url, "dream is not ready yet").toBeNull();
    const exited = new Promise((r) => up.once("exit", r));
    up.kill("SIGKILL");   // the agent's command timeout, before the ready line
    await exited;
    expect(() => process.kill(pid, 0)).not.toThrow();   // the orphan still runs

    const down = helper(dir, "down");
    expect(down.code, JSON.stringify(down.json)).toBe(0);
    expect(down.json.checks.map((c) => [c.name, c.ok])).toEqual([["process", true], ["port", true], ["home", true]]);
    let running = true;
    try { process.kill(pid, 0); } catch { running = false; }
    expect(running).toBe(false);
    expect(existsSync(home)).toBe(false);
    expect(existsSync(statePath)).toBe(false);
    expect(existsSync(join(dir, "killed", "summary.json"))).toBe(true);
  } finally {
    up.kill("SIGKILL");
    if (pid) try { process.kill(pid, "SIGKILL"); } catch { /* gone */ }
    helper(dir, "down");
  }
});

test("verify-dream says what to do when Dream is not up", () => {
  const dir = verifyDir("not-up");
  for (const cmd of [["run", "ls"], ["doctor"], ["shot"], ["rpc", "sys.info"]]) {
    const r = helper(dir, ...cmd);
    expect(r.code, cmd.join(" ")).toBe(1);
    expect(r.json).toMatchObject({ ok: false, error: "Dream is not up", hint: "run: verify-dream up" });
  }
  const down = helper(dir, "down");
  expect(down.code).toBe(0);
  expect(down.json).toMatchObject({ ok: true, nothing: true });
  const usage = helper(dir, "run");
  expect(usage.code).toBe(2);
  expect(usage.json.error).toBe("no line to run");
  const unknown = helper(dir, "start");
  expect(unknown.code).toBe(2);
  expect(unknown.json.hint).toContain("up, doctor, run, shot, rpc, restart, down");
});

test("each feature file has the four headings", () => {
  const files = readdirSync(FEATURES).filter((f) => f.endsWith(".md"));
  expect(files.length).toBeGreaterThan(0);
  for (const f of files) {
    const headings = readFileSync(join(FEATURES, f), "utf8").split(/\r?\n/).filter((l) => l.startsWith("## "));
    expect(headings, f).toEqual(["## What it is", "## How to drive it", "## What proves it works", "## Known limits"]);
  }
});

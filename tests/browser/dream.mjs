// Start the real dream binary for a browser test, like the Rust e2e harness:
// `dream up --port <n> --no-open --ready-json` with a temp DREAM_HOME.

import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const READY_MS = 15_000;

/** `DREAM_BIN`, else `<CARGO_TARGET_DIR or target>/debug/dream[.exe]`. */
export function dreamBin() {
  if (process.env.DREAM_BIN) return process.env.DREAM_BIN;
  const target = resolve(ROOT, process.env.CARGO_TARGET_DIR || "target");
  return join(target, "debug", process.platform === "win32" ? "dream.exe" : "dream");
}

/** A fresh temp DREAM_HOME. Remove it with `removeHome`. */
export function tempHome() {
  return mkdtempSync(join(tmpdir(), "dream-browser-"));
}

export function removeHome(home) {
  rmSync(home, { recursive: true, force: true, maxRetries: 5 });
}

/**
 * Start dream and wait for its ready line. Returns { url, stop, kill }.
 * `stop()` ends the process and waits for it to exit; `kill()` does it with
 * SIGKILL, so dream gets no chance to shut down.
 */
export function startDream({ home, port = 0 }) {
  const child = spawn(dreamBin(), ["up", "--port", String(port), "--no-open", "--ready-json"], {
    env: { ...process.env, DREAM_HOME: home, NO_COLOR: "1" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let output = "";
  const exited = new Promise((done) => child.once("exit", done));
  const stop = async (signal = "SIGTERM") => {
    if (child.exitCode === null && child.signalCode === null) child.kill(signal);
    await exited;
  };
  const kill = () => stop("SIGKILL");
  return new Promise((ready, fail) => {
    const timer = setTimeout(() => {
      stop();
      fail(new Error(`dream did not print its ready line in ${READY_MS} ms:\n${output}`));
    }, READY_MS);
    const onData = (chunk) => {
      output += chunk;
      for (const line of output.split("\n")) {
        try {
          const { url } = JSON.parse(line);
          if (url) {
            clearTimeout(timer);
            child.stdout.off("data", onData);
            child.stdout.resume();
            ready({ url, stop, kill });
            return;
          }
        } catch {
          // Not the ready line (the banner).
        }
      }
    };
    child.stdout.setEncoding("utf8").on("data", onData);
    child.stderr.setEncoding("utf8").on("data", (chunk) => (output += chunk));
    child.once("error", (e) => {
      clearTimeout(timer);
      fail(new Error(`cannot start ${dreamBin()}: ${e.message}`));
    });
    child.once("exit", (code) => {
      clearTimeout(timer);
      fail(new Error(`dream exited with ${code} before it was ready:\n${output}`));
    });
  });
}

/** The scripted stand-in for Claude Code (`tests/e2e/src/bin/claude-stand-in.rs`), built next to dream. */
export function claudeStandIn() {
  return join(dirname(dreamBin()), process.platform === "win32" ? "claude-stand-in.exe" : "claude-stand-in");
}

/**
 * Start `dream chat --claude <stand-in> [...args]` on `home`, and wait until
 * it says it is attached. Returns { stop }.
 */
export function startBridge({ home, claude = claudeStandIn(), args = [] }) {
  const child = spawn(dreamBin(), ["chat", "--claude", claude, ...args], {
    env: { ...process.env, DREAM_HOME: home, NO_COLOR: "1" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let output = "";
  const exited = new Promise((done) => child.once("exit", done));
  const stop = async () => {
    if (child.exitCode === null && child.signalCode === null) child.kill();
    await exited;
  };
  return new Promise((ready, fail) => {
    const timer = setTimeout(() => {
      stop();
      fail(new Error(`dream chat did not attach in ${READY_MS} ms:\n${output}`));
    }, READY_MS);
    const onData = (chunk) => {
      output += chunk;
      if (output.includes("Claude Code is attached")) {
        clearTimeout(timer);
        ready({ stop });
      }
    };
    child.stdout.setEncoding("utf8").on("data", onData);
    child.stderr.setEncoding("utf8").on("data", onData);
    child.once("error", (e) => {
      clearTimeout(timer);
      fail(new Error(`cannot start ${dreamBin()} chat: ${e.message}`));
    });
    child.once("exit", (code) => {
      clearTimeout(timer);
      fail(new Error(`dream chat exited with ${code}:\n${output}`));
    });
  });
}

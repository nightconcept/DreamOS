// Start the real dream binary for a browser test, like the Rust e2e harness:
// `dream up --port <n> --no-open --ready-json` with a temp DREAM_HOME.

import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import net from "node:net";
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
 * Start dream and wait for its ready line. Returns { url, stop }.
 * `stop()` kills the process and waits for it to exit.
 */
export function startDream({ home, port = 0 }) {
  const child = spawn(dreamBin(), ["up", "--port", String(port), "--no-open", "--ready-json"], {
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
            ready({ url, stop });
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

/**
 * A TCP relay on a fixed local port that forwards to `target` (a URL).
 * A restarted dream gets a new port, because the old one can stay in
 * TIME_WAIT on macOS and Windows. The page keeps the relay's address, so it
 * sees a server restart on the same address. Returns { url, retarget, close }.
 */
export async function relay(target) {
  let upstream = new URL(target);
  const sockets = new Set();
  const server = net.createServer((client) => {
    const remote = net.connect(Number(upstream.port), upstream.hostname);
    for (const s of [client, remote]) {
      sockets.add(s);
      s.on("close", () => sockets.delete(s));
      s.on("error", () => {});
    }
    client.pipe(remote);
    remote.pipe(client);
    client.on("close", () => remote.destroy());
    remote.on("close", () => client.destroy());
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return {
    url: `http://127.0.0.1:${server.address().port}`,
    retarget(next) {
      upstream = new URL(next);
    },
    async close() {
      for (const s of sockets) s.destroy();
      await new Promise((done) => server.close(done));
    },
  };
}

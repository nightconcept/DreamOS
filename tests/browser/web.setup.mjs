import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");

test("just web-build writes the static site", () => {
  test.skip(process.platform === "win32", "the browser build pins wasi-sdk for Linux and macOS; CI builds and tests it on Linux");
  const built = spawnSync("python3", ["scripts/web_build.py"], { cwd: ROOT, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  expect(built.status, `${built.stdout}\n${built.stderr}`).toBe(0);
});

// Screenshot a web page so an agent can see it.
//
// node tests/browser/screenshot.mjs <url> [--out <path>] [--type <text>]...
//   [--key <Key>]... [--wait-for <text>] [--width 1280 --height 800] [--full-page]
//
// --type and --key run in the order given. "\n" in --type presses Enter.
// Prints one line: the absolute PNG path. The visible text goes next to it as .txt.
// On failure prints "ERROR screenshot: <reason>" and exits 1.

import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { GL_ARGS } from "./playwright.config.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const WAIT_MS = 10_000;
const INSTALL_HINT = "run: cd tests/browser && npx playwright install chromium";

function fail(reason) {
  console.log(`ERROR screenshot: ${String(reason).split("\n")[0]}`);
  process.exit(1);
}

function parseArgs(argv) {
  const opts = { url: null, out: null, steps: [], waitFor: null, width: 1280, height: 800, fullPage: false };
  const value = (i, flag) => {
    if (i >= argv.length) fail(`${flag} needs a value`);
    return argv[i];
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    switch (a) {
      case "--dark": opts.dark = true; break;
      case "--out": opts.out = value(++i, a); break;
      case "--type": opts.steps.push({ type: value(++i, a) }); break;
      case "--key": opts.steps.push({ key: value(++i, a) }); break;
      case "--wait-for": opts.waitFor = value(++i, a); break;
      case "--width": opts.width = Number(value(++i, a)); break;
      case "--height": opts.height = Number(value(++i, a)); break;
      case "--full-page": opts.fullPage = true; break;
      default:
        if (a.startsWith("--")) fail(`unknown option ${a}`);
        if (opts.url) fail(`unexpected argument ${a}`);
        opts.url = a;
    }
  }
  if (!opts.url) fail("usage: screenshot.mjs <url> [--out <path>] [--type <text>]... [--key <Key>]... [--wait-for <text>] [--width N --height N] [--full-page] [--dark]");
  if (!(opts.width > 0 && opts.height > 0)) fail("--width and --height must be positive numbers");
  return opts;
}

// Runs in the page: the rows on the terminal screen if present, else the body
// text. The WebGL renderer draws to a canvas, so read the xterm buffer.
// With `want`, returns whether that text is visible.
function visibleText(want) {
  const term = window.dreamTerminal;
  let text;
  if (term) {
    const buffer = term.buffer.active;
    const lines = [];
    for (let y = buffer.viewportY; y < buffer.viewportY + term.rows; y++) {
      lines.push(buffer.getLine(y)?.translateToString(true) ?? "");
    }
    text = lines.join("\n").replace(/\n+$/, "");
    const chat = document.getElementById("chat");
    if (chat && !chat.hidden) text += `\n${chat.innerText}`;
  } else {
    text = document.body ? document.body.innerText : "";
  }
  return want === undefined ? text : text.includes(want);
}

// The page drops keys typed before its terminal socket is open, so on the
// terminal page wait for the first prompt (it comes over the socket).
async function waitForPrompt(page) {
  if (!(await page.locator('script[src*="terminal.js"]').count())) return;
  try {
    // terminal.js sets window.dreamTerminal after its top-level awaits.
    await page.waitForFunction(() => Boolean(window.dreamTerminal), null, { timeout: WAIT_MS });
    await page.waitForFunction(visibleText, "❯", { timeout: WAIT_MS });
  } catch {
    throw new Error(`the terminal showed no prompt after ${WAIT_MS / 1000}s`);
  }
}

// Give focus once, before the first keystroke: xterm first, else the first editable field.
async function focusPage(page) {
  const target = page.locator(".xterm, input:not([type=hidden]), textarea, [contenteditable]:not([contenteditable=false])").first();
  if (await target.count()) await target.click();
  else await page.locator("body").click();
}

async function typeText(page, text) {
  const parts = text.replace(/\\n/g, "\n").replace(/\r\n?/g, "\n").split("\n");
  for (let i = 0; i < parts.length; i++) {
    if (parts[i]) await page.keyboard.type(parts[i]);
    if (i < parts.length - 1) await page.keyboard.press("Enter");
  }
}

function defaultOut() {
  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  return resolve(ROOT, "target", "browser", "screenshots", `${stamp}.png`);
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const out = opts.out ? resolve(opts.out) : defaultOut();
  const txt = out.replace(/\.png$/i, "") + ".txt";

  let browser;
  try {
    browser = await chromium.launch({ args: GL_ARGS });
  } catch (e) {
    const msg = String(e.message || e);
    if (/Executable doesn't exist|playwright install/i.test(msg)) fail(`chromium is not installed; ${INSTALL_HINT}`);
    fail(`cannot launch chromium: ${msg}`);
  }

  try {
    const page = await browser.newPage({ viewport: { width: opts.width, height: opts.height }, colorScheme: opts.dark ? "dark" : "light" });
    await page.goto(opts.url, { waitUntil: "load", timeout: WAIT_MS * 3 });

    let focused = false;
    for (const step of opts.steps) {
      if (!focused) { await waitForPrompt(page); await focusPage(page); focused = true; }
      if (step.type !== undefined) await typeText(page, step.type);
      else await page.keyboard.press(step.key);
    }

    if (opts.waitFor !== null) {
      try {
        await page.waitForFunction(visibleText, opts.waitFor, { timeout: WAIT_MS });
      } catch {
        throw new Error(`text not visible after ${WAIT_MS / 1000}s: ${JSON.stringify(opts.waitFor)}`);
      }
    }

    // Let the last input paint before the shot.
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

    mkdirSync(dirname(out), { recursive: true });
    await page.screenshot({ path: out, fullPage: opts.fullPage });
    writeFileSync(txt, (await page.evaluate(visibleText)) + "\n");
    console.log(out);
  } finally {
    await browser.close();
  }
}

main().catch((e) => fail(e.message || e));

// F1-04: the web terminal page, driven in a real browser against the real binary.
// Since F2-01 the server runs drsh: typed text shows after the `❯ ` prompt.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");
// The fixture: the theme file the page loads.
const THEMES = JSON.parse(readFileSync(join(ROOT, "web", "theme", "tokyo-night.json"), "utf8")).themes;
const DARK = THEMES["tokyo-night-dark"];
const LIGHT = THEMES["tokyo-night-light"];

/** A "#rrggbb" theme value as the browser reports a computed color: "rgb(r, g, b)". */
function rgb(hex) {
  const n = parseInt(hex.slice(1), 16);
  return `rgb(${n >> 16}, ${(n >> 8) & 255}, ${n & 255})`;
}

let home;
let dream;

test.beforeEach(() => {
  home = tempHome();
});

test.afterEach(async () => {
  if (dream) await dream.stop();
  dream = undefined;
  removeHome(home);
});

/** Open the page and wait until the terminal is up and focused. */
async function openTerminal(page, url) {
  await page.goto(url);
  await page.waitForFunction(() => window.dreamTerminal !== undefined);
  await page.locator("#terminal .xterm").click();
}

/** The xterm buffer, one string per line, trailing spaces trimmed. */
function screen(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const lines = [];
    for (let y = 0; y < buffer.length; y++) lines.push(buffer.getLine(y).translateToString(true));
    return lines.join("\n").replace(/\n+$/, "");
  });
}

async function expectScreen(page, text) {
  await expect.poll(() => screen(page)).toContain(text);
}

/** Page background and xterm background, as the browser shows them. */
function backgrounds(page) {
  return page.evaluate(() => ({
    page: getComputedStyle(document.body).backgroundColor,
    xterm: window.dreamTerminal.options.theme.background,
  }));
}

for (const [scheme, theme] of [["dark", DARK], ["light", LIGHT]]) {
  test(`typing hello shows it on the input line in Tokyo Night ${scheme}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);

    await page.keyboard.type("hello");
    await expectScreen(page, "❯ hello");
    await page.keyboard.press("Enter");
    await page.keyboard.type("echo from dream: wide 🥺, nerd  , no ligatures -> != ===");
    await expectScreen(page, "❯ hello\nError: drsh::parser::unknown_command\n  × unknown command `hello`");
    await expectScreen(page, "❯ echo from dream");

    expect(await backgrounds(page)).toEqual({
      page: rgb(theme.tokens.bg),
      xterm: theme.xterm.background,
    });
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    await page.screenshot({ path: join(SCREENSHOTS, `terminal-${scheme}.png`) });
    writeFileSync(join(SCREENSHOTS, `terminal-${scheme}.txt`), (await screen(page)) + "\n");
  });
}

test("auto theme switches live when the OS color scheme changes", async ({ page }) => {
  dream = await startDream({ home });
  await page.emulateMedia({ colorScheme: "dark" });
  await openTerminal(page, dream.url);
  expect(await backgrounds(page)).toEqual({ page: rgb(DARK.tokens.bg), xterm: DARK.xterm.background });

  await page.emulateMedia({ colorScheme: "light" });
  await expect.poll(() => backgrounds(page)).toEqual({ page: rgb(LIGHT.tokens.bg), xterm: LIGHT.xterm.background });

  await page.emulateMedia({ colorScheme: "dark" });
  await expect.poll(() => backgrounds(page)).toEqual({ page: rgb(DARK.tokens.bg), xterm: DARK.xterm.background });
});

for (const [name, theme, os] of [
  ["tokyo-night-light", LIGHT, "dark"],
  ["tokyo-night-dark", DARK, "light"],
]) {
  test(`theme = "${name}" in config.toml wins over an OS in ${os} mode`, async ({ page }) => {
    writeFileSync(join(home, "config.toml"), `theme = "${name}"\n`);
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: os });
    await openTerminal(page, dream.url);
    expect(await backgrounds(page)).toEqual({ page: rgb(theme.tokens.bg), xterm: theme.xterm.background });

    // A named theme ignores OS changes.
    await page.emulateMedia({ colorScheme: os === "dark" ? "light" : "dark" });
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
    expect(await backgrounds(page)).toEqual({ page: rgb(theme.tokens.bg), xterm: theme.xterm.background });
  });
}

test("the page reconnects after a server restart on the same port, without a reload", async ({ page }) => {
  dream = await startDream({ home });
  const port = Number(new URL(dream.url).port);
  // `localhost`, like the banner URL: the browser may connect over [::1], so
  // the restart must handle TIME_WAIT on IPv6 too.
  await openTerminal(page, `http://localhost:${port}`);
  await page.evaluate(() => (window.notReloaded = true));
  await page.keyboard.type("before");
  await expectScreen(page, "before");
  await expect(page.locator("#status")).toBeHidden();

  await dream.stop();
  await expect(page.locator("#status")).toBeVisible();
  await expect(page.locator("#status")).toHaveText("Disconnected. Reconnecting…");

  // The old connections sit in TIME_WAIT: the new process must still get the port.
  dream = await startDream({ home, port });
  expect(dream.url).toBe(`http://127.0.0.1:${port}`);
  await expect(page.locator("#status")).toBeHidden({ timeout: 15_000 });
  // The new process starts a new session: a greeting, then a fresh prompt.
  await expectScreen(page, "Last login:");
  await page.keyboard.type("after");
  await expectScreen(page, "❯ after");
  expect(await screen(page)).toContain("❯ before");
  expect(await page.evaluate(() => window.notReloaded)).toBe(true);
});

for (const [scheme, theme] of [["dark", DARK], ["light", LIGHT]]) {
  test(`no vendored color shows in Tokyo Night ${scheme}: the IME preview and the viewport use tokens`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);
    const colors = await page.evaluate(() => {
      const view = document.querySelector(".xterm .composition-view");
      view.classList.add("active"); // xterm shows it while an IME composes
      const style = (el) => getComputedStyle(el);
      return {
        compositionBackground: style(view).backgroundColor,
        compositionColor: style(view).color,
        viewport: style(document.querySelector(".xterm-viewport")).backgroundColor,
        shadow: style(document.querySelector(".xterm")).getPropertyValue("--vscode-scrollbar-shadow").trim(),
      };
    });
    expect(colors).toEqual({
      compositionBackground: rgb(theme.tokens["bg-alt"]),
      compositionColor: rgb(theme.tokens.fg),
      viewport: rgb(theme.tokens.bg),
      shadow: "transparent",
    });
  });
}

test("every color in the vendored xterm.css is overridden with a token in style.css", () => {
  const read = (file) => readFileSync(join(ROOT, "web", file), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const vendor = read("vendor/xterm/xterm.css");
  const ours = read("style.css");
  const norm = (selector) => selector.replace(/\s+/g, " ").trim();
  // Selector -> the property names our rules set under it.
  const ourProps = new Map();
  for (const [, selector, body] of ours.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const props = ourProps.get(norm(selector)) ?? new Set();
    for (const decl of body.split(";")) if (decl.includes(":")) props.add(decl.split(":")[0].trim());
    ourProps.set(norm(selector), props);
  }
  const missing = [];
  for (const [, selector, body] of vendor.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    // A color literal: hex or rgb(), except a fully transparent one.
    const literal = /#[0-9a-fA-F]{3,8}\b|rgba?\((?![^)]*,\s*0\s*\))[^)]*\)/;
    for (const line of body.split(";")) {
      if (!literal.test(line)) continue;
      const fallback = line.match(/var\((--[\w-]+),\s*(?:#|rgb)/);
      if (fallback) {
        // A custom property with a hard-coded fallback: we must set the property.
        if (!new RegExp(`${fallback[1]}\\s*:`).test(ours)) missing.push(`${norm(selector)}: ${fallback[1]}`);
      } else if (!ourProps.get(norm(selector))?.has(line.split(":")[0].trim())) {
        missing.push(`${norm(selector)}: ${line.trim()}`);
      }
    }
  }
  expect(missing, "xterm.css colors with no override in web/style.css").toEqual([]);
});

test("the page still renders in the dark theme when the theme file and config fail to load", async ({ page }) => {
  dream = await startDream({ home });
  await page.emulateMedia({ colorScheme: "light" });
  await page.route("**/theme/tokyo-night.json", (route) => route.abort());
  await page.route("**/api/config", (route) => route.abort());
  await openTerminal(page, dream.url);
  await page.keyboard.type("still here");
  await expectScreen(page, "still here");
  expect(await backgrounds(page)).toEqual({ page: rgb(DARK.tokens.bg), xterm: DARK.xterm.background });
  expect(await page.evaluate(() => document.documentElement.dataset.theme)).toBe("tokyo-night-dark");
});

test("a wide emoji takes two cells (unicode11)", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  // U+1F97A is new in Unicode 11: without the addon it would take one cell.
  await page.keyboard.insertText("a🥺b");
  await expectScreen(page, "a🥺b");
  const cells = await page.evaluate(() => {
    const term = window.dreamTerminal;
    const buffer = term.buffer.active;
    // The input line: "❯ a🥺b", so `a` is in cell 2.
    const line = buffer.getLine(buffer.baseY + buffer.cursorY);
    const cell = (x) => line.getCell(x);
    return {
      version: term.unicode.activeVersion,
      emoji: [cell(3).getChars(), cell(3).getWidth()],
      spacer: cell(4).getWidth(),
      after: [cell(5).getChars(), cell(5).getWidth()],
    };
  });
  expect(cells).toEqual({ version: "11", emoji: ["🥺", 2], spacer: 0, after: ["b", 1] });
});

test("the font stack is JetBrains Mono, then Nerd Font symbols, then emoji, with ligatures off", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  const fonts = await page.evaluate(() => ({
    regular: document.fonts.check('15px "JetBrains Mono"'),
    italic: document.fonts.check('italic 15px "JetBrains Mono"'),
    symbols: document.fonts.check('15px "Symbols Nerd Font Mono"', ""),
    family: window.dreamTerminal.options.fontFamily,
    // On .xterm, so both renderers get it: the DOM rows inherit it, and the
    // WebGL renderer draws each cell on its own (no ligature can form).
    features: getComputedStyle(document.querySelector(".xterm")).fontFeatureSettings,
  }));
  expect(fonts.regular).toBe(true);
  expect(fonts.italic).toBe(true);
  expect(fonts.symbols).toBe(true);
  expect(fonts.family).toMatch(/^"JetBrains Mono", "Symbols Nerd Font Mono", "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"/);
  // The browser may list the features in any order.
  expect(fonts.features.split(", ").sort()).toEqual(['"calt" 0', '"liga" 0']);
});

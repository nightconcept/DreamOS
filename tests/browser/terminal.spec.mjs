// F1-04: the web terminal page, driven in a real browser against the real binary.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { relay, removeHome, startDream, tempHome } from "./dream.mjs";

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
  test(`typing hello shows the echo in Tokyo Night ${scheme}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);

    await page.keyboard.type("hello");
    await expectScreen(page, "hello");
    await page.keyboard.press("Enter");
    await page.keyboard.type("echo from dream: wide 🥺, nerd  , no ligatures -> != ===");
    await expectScreen(page, "hello\necho from dream");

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

test("the page reconnects after a server restart without a reload", async ({ page }) => {
  dream = await startDream({ home });
  const proxy = await relay(dream.url);
  try {
    await openTerminal(page, proxy.url);
    await page.evaluate(() => (window.notReloaded = true));
    await page.keyboard.type("before");
    await expectScreen(page, "before");
    await expect(page.locator("#status")).toBeHidden();

    await dream.stop();
    await expect(page.locator("#status")).toBeVisible();
    await expect(page.locator("#status")).toHaveText("Disconnected. Reconnecting…");

    dream = await startDream({ home });
    proxy.retarget(dream.url);
    await expect(page.locator("#status")).toBeHidden({ timeout: 15_000 });
    await page.keyboard.press("Enter");
    await page.keyboard.type("after");
    await expectScreen(page, "before\nafter");
    expect(await page.evaluate(() => window.notReloaded)).toBe(true);
  } finally {
    await proxy.close();
  }
});

test("a wide emoji takes two cells (unicode11)", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  // U+1F97A is new in Unicode 11: without the addon it would take one cell.
  await page.keyboard.insertText("a🥺b");
  await expectScreen(page, "a🥺b");
  const cells = await page.evaluate(() => {
    const term = window.dreamTerminal;
    const line = term.buffer.active.getLine(0);
    const cell = (x) => line.getCell(x);
    return {
      version: term.unicode.activeVersion,
      emoji: [cell(1).getChars(), cell(1).getWidth()],
      spacer: cell(2).getWidth(),
      after: [cell(3).getChars(), cell(3).getWidth()],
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
    features: getComputedStyle(document.querySelector(".xterm-rows")).fontFeatureSettings,
  }));
  expect(fonts.regular).toBe(true);
  expect(fonts.italic).toBe(true);
  expect(fonts.symbols).toBe(true);
  expect(fonts.family).toMatch(/^"JetBrains Mono", "Symbols Nerd Font Mono", "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"/);
  // The browser may list the features in any order.
  expect(fonts.features.split(", ").sort()).toEqual(['"calt" 0', '"liga" 0']);
});

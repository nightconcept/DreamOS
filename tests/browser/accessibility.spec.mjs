// F1-07: terminal feel and accessibility basics, in a real browser against the real binary.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const THEMES = JSON.parse(readFileSync(join(ROOT, "web", "theme", "tokyo-night.json"), "utf8")).themes;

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

async function openTerminal(page, url) {
  await page.goto(url);
  await page.waitForFunction(() => window.dreamTerminal !== undefined);
  await page.locator("#terminal .xterm").click();
}

/** The row the cursor is on: the input line after `❯ `. */
function inputLine() {
  const buffer = window.dreamTerminal.buffer.active;
  return buffer.getLine(buffer.baseY + buffer.cursorY).translateToString(true);
}

function option(page, name) {
  return page.evaluate((n) => window.dreamTerminal.options[n], name);
}

test("the page has a language, a title and a named terminal", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  expect(await page.evaluate(() => document.documentElement.lang)).toBe("en");
  // The page's own title is "Dream". Since F1-09 the shell's OSC 2 title
  // replaces it (look.spec.mjs checks how it follows OSC 0 and 2).
  expect(await (await page.request.get(dream.url)).text()).toContain("<title>Dream</title>");
  await expect(page).toHaveTitle("dream — ~");
  await expect(page.getByRole("group", { name: "Dream terminal" })).toBeVisible();
  await expect(page.getByRole("textbox", { name: /terminal input/i })).toBeAttached();
});

test("screen_reader = true puts the terminal rows in the accessibility tree", async ({ page }) => {
  writeFileSync(join(home, "config.toml"), "screen_reader = true\n");
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  expect(await option(page, "screenReaderMode")).toBe(true);
  await page.keyboard.type("hello screen reader");
  await expect.poll(() => page.locator("#terminal").ariaSnapshot()).toContain("hello screen reader");
});

test("screen_reader off (the default) keeps the rows out of the accessibility tree", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  expect(await option(page, "screenReaderMode")).toBe(false);
  await page.keyboard.type("hello silent");
  await expect.poll(() => page.evaluate(`(${inputLine})()`)).toContain("hello silent");
  expect(await page.locator("#terminal").ariaSnapshot()).not.toContain("hello silent");
});

test("the status badge is a live region that announces a disconnect", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  const status = page.locator("#status");
  await expect(status).toHaveAttribute("role", "status");
  await expect(status).toHaveAttribute("aria-live", "polite");
  await expect(status).toHaveText("");

  // Record every text change of the live region, as a screen reader would hear it.
  await page.evaluate(() => {
    window.announced = [];
    new MutationObserver(() => window.announced.push(document.getElementById("status").textContent)).observe(
      document.getElementById("status"),
      { childList: true, characterData: true, subtree: true },
    );
  });
  await dream.stop();
  await expect(page.getByRole("status")).toHaveText("Disconnected. Reconnecting…");
  expect(await page.evaluate(() => window.announced)).toContain("Disconnected. Reconnecting…");
});

for (const [scheme, name] of [["dark", "tokyo-night-dark"], ["light", "tokyo-night-light"]]) {
  test(`the cursor is a blinking bar in the accent color in ${name}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme, reducedMotion: "no-preference" });
    await openTerminal(page, dream.url);
    expect(await option(page, "cursorStyle")).toBe("bar");
    expect(await option(page, "cursorBlink")).toBe(true);
    expect((await page.evaluate(() => window.dreamTerminal.options.theme.cursor))).toBe(THEMES[name].tokens.accent);
  });
}

test("prefers-reduced-motion turns off the blink and all animation, live", async ({ page }) => {
  dream = await startDream({ home });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openTerminal(page, dream.url);
  expect(await option(page, "cursorBlink")).toBe(false);
  const animations = () =>
    page.evaluate(() =>
      [...document.querySelectorAll("*")].flatMap((el) => getComputedStyle(el).animationName).filter((n) => n !== "none"),
    );
  expect(await animations()).toEqual([]);

  await page.emulateMedia({ reducedMotion: "no-preference" });
  await expect.poll(() => option(page, "cursorBlink")).toBe(true);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect.poll(() => option(page, "cursorBlink")).toBe(false);
});

for (const scheme of ["dark", "light"]) {
  test(`axe finds no serious or critical violations in Tokyo Night ${scheme}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);
    await page.keyboard.type("hello");
    await expect.poll(() => page.evaluate(`(${inputLine})()`)).toContain("hello");
    const { violations } = await new AxeBuilder({ page }).analyze();
    const bad = violations.filter((v) => v.impact === "serious" || v.impact === "critical");
    expect(bad.map((v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target).join(", ")})`)).toEqual([]);
  });
}

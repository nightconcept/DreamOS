// F2-01: a drsh session in a real browser: the greeting, a line that works, a
// line that fails, and the prompt after it.

import { writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");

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

/** The xterm buffer, one string per line, trailing spaces trimmed. */
function screen(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const lines = [];
    for (let y = 0; y < buffer.length; y++) lines.push(buffer.getLine(y).translateToString(true));
    return lines.join("\n").replace(/\n+$/, "");
  });
}

/** The foreground of the cell that holds `text`'s first char, as a palette index. */
function colorOf(page, text) {
  return page.evaluate((want) => {
    const buffer = window.dreamTerminal.buffer.active;
    for (let y = buffer.length - 1; y >= 0; y--) {
      const line = buffer.getLine(y);
      const x = line.translateToString(false).indexOf(want);
      if (x >= 0) return line.getCell(x).getFgColor();
    }
    return null;
  }, text);
}

/** The `❯` of the prompt the cursor is on, and its palette index. */
function promptSymbolColor(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const cell = buffer.getLine(buffer.baseY + buffer.cursorY).getCell(0);
    return [cell.getChars(), cell.getFgColor()];
  });
}

/** The fg color of the `❯` on the scrollback line whose text is `❯ <text>`. */
async function symbolColorOfLine(page, text) {
  return page.evaluate((text) => {
    const buffer = window.dreamTerminal.buffer.active;
    for (let y = buffer.length - 1; y >= 0; y--) {
      const line = buffer.getLine(y);
      if (line.translateToString(true) === `❯ ${text}`) return line.getCell(0).getFgColor();
    }
    return null;
  }, text);
}

for (const scheme of ["dark", "light"]) {
  test(`a new session shows the greeting and the two-line prompt in Tokyo Night ${scheme}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    // The first session shows only the greeting's first line; the reload is a later session.
    await openTerminal(page, dream.url);
    await expect.poll(() => screen(page)).toMatch(/^\S  DreamOS 0\.1\.0( \(\d{4}-\d\d-\d\d [0-9a-f]{7}\))?\n\n/u);
    expect(await screen(page)).not.toContain("Last login");
    await openTerminal(page, dream.url);
    await expect.poll(() => screen(page)).toMatch(/Last login: \w{3} \w{3} \d{1,2} \d\d:\d\d from browser/);
    expect(await screen(page)).toMatch(/^\S  DreamOS 0\.1\.0( \(\d{4}-\d\d-\d\d [0-9a-f]{7}\))?\n/u);
    expect(await promptSymbolColor(page)).toEqual(["❯", 2]);

    await page.keyboard.type('echo "hello from drsh"');
    await page.keyboard.press("Enter");
    await expect.poll(() => screen(page)).toMatch(/\nhello from drsh\n/);
    await expect.poll(() => promptSymbolColor(page)).toEqual(["❯", 2]);

    await page.keyboard.type("hello");
    await page.keyboard.press("Enter");
    await expect.poll(() => screen(page)).toContain("Error: drsh::parser::unknown_command\n  × unknown command `hello`");
    await expect.poll(() => promptSymbolColor(page)).toEqual(["❯", 1]);
    expect(await colorOf(page, "Error:")).toBe(1);

    // Scrollback `❯`: green on the successful line, red on the failed one.
    expect(await symbolColorOfLine(page, 'echo "hello from drsh"')).toBe(2);
    expect(await symbolColorOfLine(page, "hello")).toBe(1);

    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    await page.screenshot({ path: join(SCREENSHOTS, `shell-start-${scheme}.png`) });
    writeFileSync(join(SCREENSHOTS, `shell-start-${scheme}.txt`), (await screen(page)) + "\n");
  });
}

/** The info line: the row above the cursor. */
function infoLine(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    return buffer.getLine(buffer.baseY + buffer.cursorY - 1).translateToString(true);
  });
}

test("the server gets the page's terminal size: a narrow window drops took", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  await expect.poll(() => infoLine(page)).toMatch(/^\S  \d\d:\d\d  \S  ~$/);
  await page.keyboard.type("sleep 2100ms");
  await page.keyboard.press("Enter");
  await expect.poll(() => infoLine(page)).toMatch(/^\S  \d\d:\d\d  \S  ~  \S  took 2\.\ds$/);

  // "<clock>  20:14  <folder>  ~  <hourglass>  took 2.1s" is 28 cells.
  await page.setViewportSize({ width: 240, height: 600 });
  await expect.poll(() => page.evaluate(() => window.dreamTerminal.cols)).toBeLessThan(29);
  await page.keyboard.type("sleep 2100ms");
  await page.keyboard.press("Enter");
  await expect.poll(() => infoLine(page), { timeout: 10_000 }).toMatch(/^\S  \d\d:\d\d  \S  ~$/);
});

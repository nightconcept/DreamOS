// F3-02: the computer persists. Two tabs attach to the same computer and see
// the same files, and a tab that reconnects after a restart goes on with its
// history and its current folder.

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
  await expectScreen(page, "❯");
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

/** Type a line and Enter. */
async function run(page, line) {
  await page.keyboard.type(line);
  await page.keyboard.press("Enter");
}

test("a second tab attaches to the same computer and sees the same files", async ({ context }) => {
  dream = await startDream({ home });
  const first = await context.newPage();
  await openTerminal(first, dream.url);
  await run(first, '"written in the first tab" | save shared.txt');
  await run(first, "echo saved");
  await expectScreen(first, "saved");

  const second = await context.newPage();
  await openTerminal(second, dream.url);
  await run(second, "cat shared.txt");
  await expectScreen(second, "written in the first tab");
  // And back: the first tab sees what the second one makes.
  await run(second, "mkdir from-second");
  await run(second, "echo made");
  await expectScreen(second, "made");
  await run(first, "[(ls).name] | to text");
  await expectScreen(first, '["from-second", "shared.txt"]');
  // Each tab is its own session, with its own key.
  const keys = await Promise.all(
    [first, second].map((p) => p.evaluate(() => sessionStorage.getItem("dream-session"))),
  );
  expect(keys[0]).toMatch(/^[0-9a-f]{32}$/);
  expect(keys[1]).toMatch(/^[0-9a-f]{32}$/);
  expect(keys[0]).not.toBe(keys[1]);
  await second.screenshot({ path: join(SCREENSHOTS, "persistence-second-tab.png") });
});

test("a tab that reconnects after a restart keeps its files, history and folder", async ({ page }) => {
  dream = await startDream({ home });
  const port = Number(new URL(dream.url).port);
  await openTerminal(page, `http://localhost:${port}`);
  await page.evaluate(() => (window.notReloaded = true));
  await run(page, "mkdir notes");
  await run(page, '"kept" | save notes/a.txt');
  await run(page, "cd notes");
  await expectScreen(page, "~/notes");

  await dream.stop();
  await expect(page.locator("#status")).toHaveText("Disconnected. Reconnecting…");
  dream = await startDream({ home, port });
  await expect(page.locator("#status")).toBeHidden({ timeout: 15_000 });
  expect(await page.evaluate(() => window.notReloaded)).toBe(true);

  // The same session: its folder, its files and its history are back.
  await run(page, "pwd");
  await expectScreen(page, "/home/notes");
  await run(page, "cat a.txt");
  await expectScreen(page, "kept");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  // The input line (where the cursor is) holds the recalled line.
  await expect
    .poll(() =>
      page.evaluate(() => {
        const buffer = window.dreamTerminal.buffer.active;
        return buffer.getLine(buffer.baseY + buffer.cursorY).translateToString(true);
      }),
    )
    .toBe("❯ cd notes");
  await page.screenshot({ path: join(SCREENSHOTS, "persistence-after-restart.png") });
});

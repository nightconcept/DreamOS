import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { removeHome, startBridge, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");
const LINE = '"hi from chat" | save note.txt; ls | get name';

let home;
let dream;
let bridge;

test.beforeEach(() => {
  home = tempHome();
});

test.afterEach(async () => {
  if (bridge) await bridge.stop();
  bridge = undefined;
  if (dream) await dream.stop();
  dream = undefined;
  removeHome(home);
});

async function openTerminal(page, url) {
  await page.goto(url);
  await page.waitForFunction(() => window.dreamTerminal !== undefined && window.dreamChat !== undefined);
  await expect.poll(() => page.evaluate(() => window.dreamTerminal.buffer.active.getLine(0)?.translateToString(true) ?? "")).not.toBe("");
  await page.locator("#terminal .xterm").click();
}

function terminalText(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const rows = [];
    for (let i = 0; i < buffer.length; i++) rows.push(buffer.getLine(i).translateToString(true));
    return rows.join("\n");
  });
}

function focusIn(page) {
  return page.evaluate(() => {
    const active = document.activeElement;
    if (active?.id === "chat-text") return "chat";
    if (active?.classList.contains("xterm-helper-textarea")) return "terminal";
    return active?.tagName ?? "none";
  });
}

test("the chat box is collapsed by default; Ctrl+` opens it with the focus, and Ctrl+` or Escape gives the focus back to the terminal", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  const chat = page.locator("#chat");
  await expect(chat).toBeHidden();
  expect(await page.locator("#screen").evaluate((el) => el.getBoundingClientRect().width)).toBe(1280);
  const colsClosed = await page.evaluate(() => window.dreamTerminal.cols);

  await page.keyboard.press("Control+Backquote");
  await expect(chat).toBeVisible();
  expect(await focusIn(page)).toBe("chat");
  const chatBox = await chat.boundingBox();
  expect(chatBox.x + chatBox.width).toBe(1280);
  expect(await page.locator("#screen").evaluate((el) => el.getBoundingClientRect().right)).toBe(chatBox.x);
  await expect.poll(() => page.evaluate(() => window.dreamTerminal.cols)).toBeLessThan(colsClosed);

  await page.keyboard.press("Escape");
  await expect(chat).toBeHidden();
  expect(await focusIn(page)).toBe("terminal");
  await expect.poll(() => page.evaluate(() => window.dreamTerminal.cols)).toBe(colsClosed);

  await page.keyboard.press("Control+Backquote");
  await expect(chat).toBeVisible();
  await page.keyboard.press("Control+Backquote");
  await expect(chat).toBeHidden();
  expect(await focusIn(page)).toBe("terminal");

  await page.keyboard.type("echo still-a-terminal\n");
  await expect.poll(() => terminalText(page)).toMatch(/^still-a-terminal$/m);
});

test("with no session attached, the box says how to start one", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  await page.keyboard.press("Control+Backquote");
  await expect(page.locator("#chat-status")).toHaveText("no session · run dream chat on the host");
  await page.keyboard.type("hello?\n");
  await expect(page.locator("#chat-log .chat-error")).toHaveText(
    "No Claude Code session is attached. Run `dream chat` on the host to start one.",
  );
});

for (const scheme of ["dark", "light"]) {
  test(`a message asks for a change: the dream_run call, its result and the reply show in the box, and the change is in Dream (${scheme})`, async ({ page }) => {
    dream = await startDream({ home });
    bridge = await startBridge({ home });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);

    await page.keyboard.press("Control+Backquote");
    await expect(page.locator("#chat-status")).toHaveText("ready · stand-in");
    await page.keyboard.type(`run ${LINE}`);
    await page.keyboard.press("Enter");
    await expect(page.locator("#chat-text")).toHaveValue("");

    const log = page.locator("#chat-log");
    await expect(log.locator(".chat-user .chat-said")).toHaveText(`run ${LINE}`);
    await expect(log.locator(".chat-tool .chat-tool-name")).toHaveText("dream_run");
    await expect(log.locator(".chat-tool .chat-tool-input")).toHaveText(LINE);
    await expect(log.locator(".chat-tool .chat-result")).toContainText("note.txt");
    await expect(log.locator(".chat-text")).toHaveText(`Done: I ran \`${LINE}\` in Dream.`);
    await expect(page.locator("#chat-status")).toHaveText("ready · stand-in");
    await page.screenshot({ path: join(SCREENSHOTS, `chat-open-${scheme}.png`) });

    const { violations } = await new AxeBuilder({ page }).analyze();
    const bad = violations.filter((v) => v.impact === "serious" || v.impact === "critical");
    expect(bad.map((v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target).join(", ")})`)).toEqual([]);

    await page.keyboard.press("Control+Backquote");
    await expect(page.locator("#chat")).toBeHidden();
    await page.keyboard.type("cat note.txt\n");
    await expect.poll(() => terminalText(page)).toMatch(/^hi from chat$/m);
  });
}

test("a phone: the open chat box covers the terminal, and closing it gives the terminal back", async ({ page }) => {
  dream = await startDream({ home });
  bridge = await startBridge({ home });
  await page.setViewportSize({ width: 390, height: 844 });
  await openTerminal(page, dream.url);
  await page.keyboard.press("Control+Backquote");
  const box = await page.locator("#chat").boundingBox();
  expect([box.x, box.width]).toEqual([0, 390]);
  await page.keyboard.type("hello from a phone\n");
  await expect(page.locator("#chat-log .chat-text")).toHaveText("You said: hello from a phone");
  await page.screenshot({ path: join(SCREENSHOTS, "chat-open-phone.png") });
  await page.getByRole("button", { name: "Close the chat box (Ctrl+`)" }).click();
  await expect(page.locator("#chat")).toBeHidden();
  expect(await focusIn(page)).toBe("terminal");
});

for (const scheme of ["dark", "light"]) {
  for (const [device, width, height] of [["desktop", 1280, 800], ["phone", 390, 844]]) {
    test(`the corner button opens the box on a ${device} in ${scheme}, and is gone while it is open`, async ({ page }) => {
      dream = await startDream({ home });
      bridge = await startBridge({ home });
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme: scheme });
      await openTerminal(page, dream.url);
      const button = page.getByRole("button", { name: "Open the chat box (Ctrl+`)" });
      await expect(button).toBeVisible();
      const corner = await button.boundingBox();
      expect([width - (corner.x + corner.width), height - (corner.y + corner.height)]).toEqual([12, 12]);
      expect(await page.locator("#chat").isHidden()).toBe(true);
      if (device === "desktop") {
        await page.screenshot({ path: join(SCREENSHOTS, `chat-closed-${scheme}.png`) });
      } else {
        await page.screenshot({ path: join(SCREENSHOTS, `chat-closed-phone-${scheme}.png`) });
      }
      let { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.filter((v) => v.impact === "serious" || v.impact === "critical").map((v) => v.id)).toEqual([]);

      await button.focus();
      await page.keyboard.press("Enter");
      await expect(page.locator("#chat")).toBeVisible();
      await expect(button).toBeHidden();
      expect(await focusIn(page)).toBe("chat");
      await page.keyboard.type("hello from the button\n");
      await expect(page.locator("#chat-log .chat-text")).toHaveText("You said: hello from the button");
      ({ violations } = await new AxeBuilder({ page }).analyze());
      expect(violations.filter((v) => v.impact === "serious" || v.impact === "critical").map((v) => v.id)).toEqual([]);

      await page.keyboard.press("Escape");
      await expect(button).toBeVisible();
      expect(await focusIn(page)).toBe("terminal");
      await button.click();
      await expect(page.locator("#chat")).toBeVisible();
    });
  }
}

for (const scheme of ["dark", "light"]) {
  for (const [device, width, height] of [["desktop", 1280, 800], ["phone", 390, 844]]) {
    test(`repo mode: the box and the corner button mark the session and name its checkout, on a ${device} in ${scheme}`, async ({ page }) => {
      const repo = realpathSync.native(mkdtempSync(join(tmpdir(), "dream-repo-")));
      try {
        dream = await startDream({ home });
        bridge = await startBridge({ home, args: ["--repo", repo] });
        await page.setViewportSize({ width, height });
        await page.emulateMedia({ colorScheme: scheme });
        await openTerminal(page, dream.url);

        const button = page.getByRole("button", { name: `Open the chat box (Ctrl+\`), in repo mode on ${repo}` });
        await expect(button).toBeVisible();
        await expect(button).toHaveAttribute("data-repo", repo);
        await page.screenshot({ path: join(SCREENSHOTS, `chat-repo-closed-${device}-${scheme}.png`) });

        await button.click();
        const marker = page.locator("#chat-repo");
        await expect(marker).toBeVisible();
        await expect(marker).toHaveText(`repo mode${repo}`);
        await expect(page.locator("#chat-log .chat-note").first()).toHaveText(`Claude Code joined, in repo mode on ${repo}.`);
        for (let i = 0; i < 30; i++) await page.keyboard.type(`message ${i}\n`);
        await expect(page.locator("#chat-log .chat-text").last()).toHaveText("You said: message 29");
        await expect(marker).toBeInViewport();
        await page.screenshot({ path: join(SCREENSHOTS, `chat-repo-open-${device}-${scheme}.png`) });
        const { violations } = await new AxeBuilder({ page }).analyze();
        expect(violations.filter((v) => v.impact === "serious" || v.impact === "critical").map((v) => v.id)).toEqual([]);

        await bridge.stop();
        bridge = undefined;
        await expect(marker).toBeHidden();
        await expect(page.locator("#chat-status")).toHaveText("no session · run dream chat on the host");
      } finally {
        rmSync(repo, { recursive: true, force: true });
      }
    });
  }
}

test("a Dream-only session shows no repo marker", async ({ page }) => {
  dream = await startDream({ home });
  bridge = await startBridge({ home });
  await openTerminal(page, dream.url);
  const button = page.getByRole("button", { name: "Open the chat box (Ctrl+`)", exact: true });
  await expect(button).toBeVisible();
  expect(await button.getAttribute("data-repo")).toBeNull();
  await button.click();
  await expect(page.locator("#chat-status")).toHaveText("ready · stand-in");
  await expect(page.locator("#chat-repo")).toBeHidden();
});

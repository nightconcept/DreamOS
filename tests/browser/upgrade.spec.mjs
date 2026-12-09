import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { expect, test } from "@playwright/test";
import { dreamBin, removeHome, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");
const run = promisify(execFile);

let home;
let dream;
let supervisor;

test.beforeEach(() => {
  home = tempHome();
});

test.afterEach(async () => {
  if (dream) await dream.stop();
  dream = undefined;
  if (supervisor) await expect.poll(() => alive(supervisor), { timeout: 15_000 }).toBe(false);
  supervisor = undefined;
  await expect
    .poll(
      () => {
        try {
          removeHome(home);
          return true;
        } catch {
          return false;
        }
      },
      { timeout: 30_000 },
    )
    .toBe(true);
});

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

async function supervisorPid(url) {
  const reply = await fetch(`${url}/rpc`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${readFileSync(join(home, "token"), "utf8").trim()}`,
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "supervisor.status", params: {} }),
  }).then((r) => r.json());
  return reply.result.value.pid;
}

function screen(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const lines = [];
    for (let y = 0; y < buffer.length; y++) lines.push(buffer.getLine(y).translateToString(true));
    return lines.join("\n");
  });
}

function release() {
  const binary = join(home, process.platform === "win32" ? "dream-next.exe" : "dream-next");
  copyFileSync(dreamBin(), binary);
  const sha256 = createHash("sha256").update(readFileSync(binary)).digest("hex");
  const receipt = {
    format: "dream-receipt/1",
    module: "supervisor",
    sha256,
    suite: { result: "pass", passed: 1, failed: 0 },
  };
  writeFileSync(`${binary}.receipt.json`, JSON.stringify(receipt));
  return binary;
}

test("after an upgrade the tab and the chat box reconnect on their own, and the session goes on", async ({ page }) => {
  dream = await startDream({ home });
  await page.goto(dream.url);
  await page.waitForFunction(() => window.dreamTerminal !== undefined && window.dreamChat !== undefined);
  await page.evaluate(() => {
    window.chatEvents = [];
    window.dreamChat.channel.subscribe((event) => window.chatEvents.push(event.type));
  });
  await page.locator("#terminal .xterm").click();
  await expect.poll(() => screen(page)).toContain("❯");
  await page.keyboard.type("let before = 'set before the upgrade'\n");
  await page.keyboard.type("mkdir kept; cd kept\n");
  await expect.poll(() => screen(page)).toContain("kept");
  await page.evaluate(() => {
    const status = document.getElementById("status");
    new MutationObserver(() => {
      if (status.textContent.startsWith("Disconnected") && !window.typedAway) {
        window.typedAway = true;
        window.dreamTerminal.input("let away = 'typed while the tab was away'\r");
      }
    }).observe(status, { childList: true, characterData: true, subtree: true });
  });

  const { stdout } = await run(dreamBin(), ["upgrade", release()], {
    env: { ...process.env, DREAM_HOME: home, NO_COLOR: "1" },
  });
  expect(stdout).toContain("upgraded: the supervisor is now");
  supervisor = await supervisorPid(dream.url);

  await expect.poll(() => page.evaluate(() => window.chatEvents)).toContain("offline");
  await expect
    .poll(() => page.evaluate(() => window.chatEvents.slice(window.chatEvents.indexOf("offline"))))
    .toContain("reset");
  await page.keyboard.type("$before\n");
  await expect.poll(() => screen(page)).toMatch(/^set before the upgrade$/m);
  await expect.poll(() => page.evaluate(() => window.typedAway === true)).toBe(true);
  await page.keyboard.type("$away\n");
  await expect.poll(() => screen(page)).toMatch(/^typed while the tab was away$/m);
  await page.keyboard.type("pwd\n");
  await expect.poll(() => screen(page)).toMatch(/^\/\S*\/kept$/m);
  await page.screenshot({ path: join(SCREENSHOTS, "upgrade-reconnected.png") });

  await page.keyboard.press("Control+Backquote");
  await expect(page.locator("#chat-status")).toHaveText("no session · run dream chat on the host");
  await page.keyboard.type("still here?\n");
  await expect(page.locator("#chat-log .chat-error")).toHaveText(
    "No Claude Code session is attached. Run `dream chat` on the host to start one.",
  );
});

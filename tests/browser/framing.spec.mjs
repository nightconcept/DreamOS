import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

let home;
let dream;
let attacker;

test.beforeEach(() => {
  home = tempHome();
});

test.afterEach(async () => {
  if (dream) await dream.stop();
  dream = undefined;
  if (attacker) await new Promise((done) => attacker.close(done));
  attacker = undefined;
  removeHome(home);
});

test("a page on another origin cannot frame Dream or open a terminal", async ({ page }) => {
  dream = await startDream({ home });
  const sockets = [];
  page.on("websocket", (ws) => sockets.push(ws.url()));
  attacker = createServer((_, res) => {
    res.setHeader("content-type", "text/html");
    res.end(`<iframe id="f" src="${dream.url}/" width="800" height="400"></iframe>`);
  });
  await new Promise((ready) => attacker.listen(0, "localhost", ready));
  const origin = `http://localhost:${attacker.address().port}/`;
  expect(origin.split(":")[2]).not.toBe(dream.url.split(":")[2]);

  await page.goto(origin);
  await page.waitForLoadState("load");
  await page.keyboard.type("save /home/framed.txt");
  await page.keyboard.press("Enter");
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => done())));

  const frame = page.frames().find((f) => f !== page.mainFrame());
  expect(frame === undefined || !(await frame.locator(".xterm").count().catch(() => 0))).toBe(true);
  expect(sockets.filter((u) => u.includes("/ws/terminal"))).toEqual([]);

  const listed = await fetch(`${dream.url}/rpc`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${readFileSync(`${home}/token`, "utf8").trim()}`,
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "fs.list", params: { path: "/home" } }),
  }).then((r) => r.json());
  expect(listed.result.value).toEqual([]);
});

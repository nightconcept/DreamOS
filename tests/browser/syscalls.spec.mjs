import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");

const QUERIES = [
  "\\x1b[6n",
  "\\x1b[?6n",
  "\\x1b[5n",
  "\\x1b[c",
  "\\x1b[>c",
  "\\x1b[=c",
  "\\x1b[>0q",
  "\\x1b[14t",
  "\\x1b[16t",
  "\\x1b[18t",
  "\\x1b[21t",
  "\\x1b[?2004$p",
  "\\x1b[4$p",
  "\\x1bP$qm\\x1b\\\\",
  "\\x1bP$qr\\x1b\\\\",
  "\\x1bP+q544e\\x1b\\\\",
  "\\x1b]4;1;?\\x07",
  "\\x1b]10;?\\x07",
  "\\x1b]11;?\\x1b\\\\",
  "\\x1b]12;?\\x07",
  "\\x1b]52;c;?\\x07",
  "\\x1b[?u",
  "\\x1bZ",
  "\\u009b6n",
];

const ASKTERM = `export default command({
  name: "askterm",
  description: "asks the terminal every question it could answer, then reads a key and computes forever",
  abi: "1.1",
  caps: ["term"],
  run() {
    sys.term.write("${QUERIES.join("")}asked\\r\\n");
    const got = sys.term.read();
    sys.term.write("got " + JSON.stringify(got) + "\\r\\n");
    let x = 0;
    for (;;) x = (x * 31 + 7) % 1000003;
  },
});
`;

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

async function rpc(method, params) {
  const answer = await fetch(`${dream.url}/rpc`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${readFileSync(`${home}/token`, "utf8").trim()}`,
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  }).then((r) => r.json());
  expect(answer.error).toBeUndefined();
  return answer.result;
}

function screen(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const lines = [];
    for (let y = 0; y < buffer.length; y++) lines.push(buffer.getLine(y).translateToString(true));
    return lines.join("\n").replace(/\n+$/, "");
  });
}

async function after(page, line) {
  const text = await screen(page);
  return text.slice(text.lastIndexOf(`❯ ${line}`));
}

test("an app cannot make the terminal type for it: term.read gets only the keys the user typed, so the limits hold", async ({ page }) => {
  dream = await startDream({ home });
  await rpc("shell.run", { line: "mkdir /apps/askterm" });
  await rpc("fs.write", { path: "/apps/askterm/main.ts", text: ASKTERM });
  await page.goto(dream.url);
  await page.waitForFunction(() => window.dreamTerminal !== undefined);
  await page.locator("#terminal .xterm").click();
  await expect.poll(() => screen(page)).toContain("❯");

  await page.keyboard.type("askterm");
  await page.keyboard.press("Enter");
  await expect.poll(() => after(page, "askterm")).toContain("asked");
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await page.keyboard.type("x");
  await expect.poll(() => screen(page)).toMatch(/^got .*$/m);
  expect((await screen(page)).match(/^got (.*)$/m)[1]).toBe('"x"');

  await expect.poll(() => after(page, "askterm"), { timeout: 20_000 }).toContain("Error: drsh::app::time_limit");
  expect(await screen(page)).toMatch(/^asked\ngot "x"$/m);
  await page.keyboard.type("1 + 1");
  await page.keyboard.press("Enter");
  await expect.poll(() => after(page, "1 + 1")).toMatch(/^❯ 1 \+ 1\n2\n/);
  const run = (await screen(page)).split("❯ askterm\nasked")[1].split("❯ 1 + 1")[0];
  expect(run.match(/Error: /g)).toHaveLength(1);

  await page.screenshot({ path: join(SCREENSHOTS, "syscalls-askterm.png") });
  writeFileSync(join(SCREENSHOTS, "syscalls-askterm.txt"), (await screen(page)) + "\n");
});

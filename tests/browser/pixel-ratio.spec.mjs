// F3-03d: the terminal on a high-density screen (device pixel ratio 2 and 3),
// desktop and phone. It must fit the viewport and keep its columns: the
// F2-03 review saw headless Chromium draw it about twice as large and cut
// off on the right.

import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

const SCREENSHOTS = join(resolve(dirname(fileURLToPath(import.meta.url)), "..", ".."), "target", "browser", "screenshots");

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

const SIZES = [
  { name: "desktop", width: 1280, height: 800 },
  { name: "phone", width: 390, height: 844 },
];

for (const ratio of [2, 3]) {
  for (const { name, width, height } of SIZES) {
    test.describe(`device pixel ratio ${ratio}, ${name}`, () => {
      test.use({ viewport: { width, height }, deviceScaleFactor: ratio });

      for (const renderer of ["default", "dom"]) test(`the terminal fits the viewport and draws every column (${renderer} renderer)`, async ({ page }) => {
        if (renderer === "dom") {
          await page.addInitScript(() => {
            const getContext = HTMLCanvasElement.prototype.getContext;
            HTMLCanvasElement.prototype.getContext = function (type, ...rest) {
              return type === "webgl2" ? null : getContext.call(this, type, ...rest);
            };
          });
        }
        dream = await startDream({ home });
        await page.goto(dream.url);
        await page.waitForFunction(() => window.dreamTerminal !== undefined);
        await page.locator("#terminal .xterm").click();
        await page.keyboard.type("echo fits");
        await page.keyboard.press("Enter");
        // The command has run when its output line `fits` is on screen with a
        // fresh prompt under it. A bare prompt is not enough: the first prompt
        // is already there before the shell has echoed what was typed, and the
        // echo and the new prompt would then land on the screen after the
        // blocks below are drawn.
        await expect
          .poll(() =>
            page.evaluate(() => {
              const b = window.dreamTerminal.buffer.active;
              const lines = [];
              for (let y = 0; y <= b.baseY + b.cursorY; y++) lines.push(b.getLine(y).translateToString(true).trimEnd());
              const out = lines.lastIndexOf("fits");
              return out >= 0 && lines[lines.length - 1] === "❯";
            }),
          )
          .toBe(true);
        const m = await page.evaluate(() => {
          const t = window.dreamTerminal;
          const screen = document.querySelector(".xterm-screen").getBoundingClientRect();
          const canvases = [...document.querySelectorAll(".xterm-screen canvas")].map((c) => {
            const r = c.getBoundingClientRect();
            return { right: r.right, bottom: r.bottom, width: r.width, backing: c.width };
          });
          const root = document.documentElement;
          return {
            ratio: window.devicePixelRatio,
            innerWidth: window.innerWidth,
            innerHeight: window.innerHeight,
            cols: t.cols,
            screenRight: screen.right,
            screenTop: screen.top,
            screenBottom: screen.bottom,
            screenWidth: screen.width,
            canvases,
            scrolls: root.scrollWidth > root.clientWidth,
            renderer: document.body.dataset.renderer,
          };
        });
        expect(m.ratio).toBe(ratio);
        // The columns the terminal reports are the ones that fit the window
        // (padding: 28 px a side on a desktop, 12 or 14 on a phone).
        expect(m.screenRight).toBeLessThanOrEqual(m.innerWidth);
        expect(m.screenBottom).toBeLessThanOrEqual(m.innerHeight);
        expect(m.scrolls).toBe(false);
        expect(m.cols).toBeGreaterThan(width < 600 ? 30 : 100);
        // Every column is on screen: the text area is wider than the columns
        // use up by less than one cell.
        const cell = m.screenWidth / m.cols;
        expect(m.screenWidth).toBeGreaterThan(m.innerWidth * 0.8);
        expect(cell).toBeGreaterThan(5);
        expect(cell).toBeLessThan(12);
        // Each canvas is as wide as the screen in CSS pixels, with
        // `ratio` device pixels to each (not drawn at twice the size).
        // The WebGL canvas has `ratio` device pixels to each CSS pixel; the
        // other canvases (links) are as wide as the screen too.
        for (const c of m.canvases) {
          expect(c.right).toBeLessThanOrEqual(m.innerWidth + 1);
          expect(Math.abs(c.width - m.screenWidth)).toBeLessThanOrEqual(1);
        }
        if (m.renderer === "webgl") {
          const widest = Math.max(...m.canvases.map((c) => c.backing));
          expect(Math.abs(widest - Math.round(m.screenWidth * ratio))).toBeLessThanOrEqual(ratio);
        }
        // Every column is drawn: fill row 0 with blocks, and read the first
        // and the last cell from a screenshot (`ratio` pixels per CSS pixel).
        // Only with the DOM renderer: headless Chromium (SwiftShader) shows
        // a blank WebGL canvas in a screenshot at a ratio above 1, so the
        // WebGL canvas gets the geometry checks above only.
        if (m.renderer !== "dom") return;
        await page.evaluate(
          () => new Promise((done) => window.dreamTerminal.write(`\x1b[2J\x1b[H${"█".repeat(window.dreamTerminal.cols)}`, done)),
        );
        // `write` calls back when the text is parsed, not when it is drawn: the
        // DOM renderer paints the rows in a later animation frame. Wait until
        // the first row in the page holds all the blocks, then for one more
        // frame so the browser has painted them.
        await page.waitForFunction(
          (cols) => document.querySelector(".xterm-rows > div")?.textContent === "█".repeat(cols),
          m.cols,
        );
        await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
        const png = await page.screenshot({ path: join(SCREENSHOTS, `pixel-ratio-${ratio}-${name}.png`) });
        const probe = await page.evaluate(
          async ({ shot, ratio, cell, left, top }) => {
            const img = new Image();
            img.src = `data:image/png;base64,${shot}`;
            await img.decode();
            const canvas = document.createElement("canvas");
            canvas.width = img.width;
            canvas.height = img.height;
            const ctx = canvas.getContext("2d");
            ctx.drawImage(img, 0, 0);
            const at = (x, y) => Array.from(ctx.getImageData(Math.round(x * ratio), Math.round(y * ratio), 1, 1).data);
            const cols = window.dreamTerminal.cols;
            return {
              background: at(1, img.height / ratio - 2),
              first: at(left + cell * 0.5, top + 11),
              last: at(left + cell * (cols - 0.5), top + 11),
              size: [img.width, img.height],
            };
          },
          { shot: png.toString("base64"), ratio, cell, left: m.screenRight - m.screenWidth, top: m.screenTop },
        );
        expect(probe.size).toEqual([width * ratio, height * ratio]);
        expect(probe.first).not.toEqual(probe.background);
        expect(probe.last).toEqual(probe.first);
      });
    });
  }
}

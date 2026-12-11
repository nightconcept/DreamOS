// Playwright browser tests for the Dream page. Every output goes under target/browser/.
import { defineConfig, devices } from "@playwright/test";

// Software WebGL (SwiftShader), so the WebGL renderer also runs on CI machines
// with no GPU (Linux and Windows).
export const GL_ARGS = ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"];

export default defineConfig({
  testDir: ".",
  testMatch: "*.spec.mjs",
  outputDir: "../../target/browser/test-results",
  reporter: [["list"]],
  timeout: 60_000,
  expect: { timeout: 10_000 },
  use: {
    ...devices["Desktop Chrome"],
    viewport: { width: 1280, height: 800 },
    launchOptions: { args: GL_ARGS },
  },
  projects: [
    { name: "chromium", testIgnore: /(web\.(spec|setup)|pages\.spec)\.mjs$/ },
    { name: "web-build", testMatch: /web\.setup\.mjs$/, timeout: 30 * 60_000 },
    { name: "web-chromium", testMatch: /web\.spec\.mjs$/, dependencies: ["web-build"] },
    {
      name: "web-firefox",
      testMatch: /web\.spec\.mjs$/,
      dependencies: ["web-build"],
      use: { ...devices["Desktop Firefox"], viewport: { width: 1280, height: 800 }, launchOptions: {} },
    },
    ...(process.env.DREAM_PAGES_URL ? [{ name: "pages", testMatch: /pages\.spec\.mjs$/ }] : []),
  ],
});

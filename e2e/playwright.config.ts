import { defineConfig } from "@playwright/test";

export default defineConfig({
  timeout: 60_000,
  workers: 1,
  reporter: "list",
  outputDir: "test-results",
  projects: [
    { name: "web", testDir: "tests/web", use: { browserName: "chromium" } },
    { name: "desktop", testDir: "tests/desktop" },
    { name: "installer", testDir: "tests/installer" },
    { name: "skill", testDir: "tests/skill" },
  ],
});

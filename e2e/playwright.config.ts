import { defineConfig } from "@playwright/test";

export default defineConfig({
  timeout: 60_000,
  workers: 1,
  reporter: "list",
  outputDir: "test-results",
  projects: [
    { name: "build", testDir: "fixtures", testMatch: "build.setup.ts" },
    {
      name: "web",
      testDir: "tests/web",
      outputDir: "test-results/web",
      dependencies: ["build"],
      use: {
        browserName: "chromium",
        trace: "retain-on-failure",
        viewport: { width: 1440, height: 900 },
      },
    },
    {
      name: "desktop",
      testDir: "tests/desktop",
      outputDir: "test-results/desktop",
    },
    {
      name: "installer",
      testDir: "tests/installer",
      outputDir: "test-results/installer",
    },
    {
      name: "skill",
      testDir: "tests/skill",
      outputDir: "test-results/skill",
      dependencies: ["build"],
    },
  ],
});

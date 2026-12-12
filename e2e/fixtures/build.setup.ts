import { spawnSync } from "node:child_process";
import { join } from "node:path";

import { expect, test as setup } from "@playwright/test";

import { fakeTargetDir, repoRoot } from "./app";

const builds = [
  ["build", "--locked", "-p", "orq-server", "-p", "orq-cli"],
  [
    "build",
    "--locked",
    "--manifest-path",
    join("e2e", "fake-cli", "Cargo.toml"),
    "--target-dir",
    fakeTargetDir,
  ],
];

setup("builds the server, orq and the fake CLI", () => {
  setup.setTimeout(900_000);
  for (const args of builds) {
    const result = spawnSync("cargo", args, {
      cwd: repoRoot,
      stdio: "inherit",
    });
    expect(result.status, `cargo ${args.join(" ")}`).toBe(0);
  }
});

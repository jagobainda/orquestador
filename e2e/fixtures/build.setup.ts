import { spawnSync } from "node:child_process";
import { join } from "node:path";

import { expect, test as setup } from "@playwright/test";

import { fakeTargetDir, repoRoot } from "./app";

const fakeManifests = [
  join("e2e", "fake-cli", "Cargo.toml"),
  join("e2e", "fixtures", "fake-host", "Cargo.toml"),
];

const builds = [
  ["build", "--locked", "-p", "orq-server", "-p", "orq-cli"],
  ...fakeManifests.map((manifest) => [
    "build",
    "--locked",
    "--manifest-path",
    manifest,
    "--target-dir",
    fakeTargetDir,
  ]),
];

setup("builds the server, orq and the fake CLIs", () => {
  setup.setTimeout(900_000);
  for (const args of builds) {
    const result = spawnSync("cargo", args, {
      cwd: repoRoot,
      stdio: "inherit",
    });
    expect(result.status, `cargo ${args.join(" ")}`).toBe(0);
  }
});

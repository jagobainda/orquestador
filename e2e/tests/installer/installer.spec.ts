import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { existsSync, realpathSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";

import { chromium, expect, test, type Browser } from "@playwright/test";

import {
  expectLinkedShell,
  freePort,
  repoRoot,
  stopProcessTree,
  temporaryDirectory,
} from "../../fixtures/app";
import { createSandbox } from "../../fixtures/hosted";
import {
  autostartValue,
  closeMainWindow,
  commandsFromRegistryPath,
  entryNames,
  keyExists,
  pathEntries,
  readRegistration,
  readUserPath,
  removeKey,
  sameDirectory,
  tree,
  uninstallKeys,
  userUninstallKey,
  writeUserPath,
  type RegistryValue,
} from "./windows";

const VERSION = "0.1.0";
const releases = join(repoRoot, "releases");
const setupExecutable = join(
  releases,
  `OrquestadorDesktop-Setup-${VERSION}.exe`,
);
const localAppData = process.env.LOCALAPPDATA ?? "";
const defaultInstallDir = join(localAppData, "Programs", "OrquestadorDesktop");
const startMenuShortcut = join(
  process.env.APPDATA ?? "",
  "Microsoft",
  "Windows",
  "Start Menu",
  "Programs",
  "Orquestador Desktop.lnk",
);
const installedExecutables = [
  "OrquestadorDesktop.exe",
  "orq.exe",
  "orq-server.exe",
];
const commandNames = ["orq", "orq-server"];
const vendorHomes = [".claude", ".codex", ".kimi-code", ".gemini"].map((name) =>
  join(homedir(), name),
);
const skillRoots = [".claude", ".agents"].map((name) =>
  join(homedir(), name, "skills"),
);
const claudeSyncedSkills = /^synced[\\ ]/;
const appDataRoots = ["OrquestadorDesktop", "com.orquestador.desktop"].map(
  (name) => join(localAppData, name),
);
const appRoot = /^http:\/\/127\.0\.0\.1:\d+\/$/;
const silent = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];

let savedPath: RegistryValue | null | undefined;
let installDir: string | undefined;
let workspace: ReturnType<typeof temporaryDirectory> | undefined;

test.skip(process.platform !== "win32", "El instalador solo existe en Windows");

function existingInstallation(): string[] {
  return [
    ...uninstallKeys.filter(keyExists),
    ...[defaultInstallDir, startMenuShortcut].filter(existsSync),
  ];
}

function protectedState() {
  return {
    vendors: vendorHomes.map(entryNames),
    skills: skillRoots.map((root) =>
      tree(root)?.filter((entry) => !claudeSyncedSkills.test(entry)),
    ),
    appData: appDataRoots.map(tree),
  };
}

function isInstalled(directory: string): boolean {
  return existsSync(directory) || keyExists(userUninstallKey);
}

function uninstall(directory: string, log: string): number | null {
  return spawnSync(join(directory, "unins000.exe"), [...silent, `/LOG=${log}`])
    .status;
}

async function waitUntilUninstalled(directory: string): Promise<boolean> {
  const deadline = Date.now() + 60_000;
  while (isInstalled(directory)) {
    if (Date.now() > deadline) {
      return false;
    }
    await delay(500);
  }
  return true;
}

async function responds(endpoint: string): Promise<boolean> {
  try {
    return (await fetch(`${endpoint}/json/version`)).ok;
  } catch {
    return false;
  }
}

function appPage(browser: Browser) {
  return browser
    .contexts()
    .flatMap((context) => context.pages())
    .find((page) => appRoot.test(page.url()));
}

async function launchUrl(server: ChildProcess): Promise<string> {
  const lines = createInterface({ input: server.stdout! });
  return new Promise<string>((done, fail) => {
    server.once("exit", (code) =>
      fail(new Error(`orq-server terminó con código ${code}`)),
    );
    lines.once("line", done);
  });
}

test.afterAll(async () => {
  if (installDir && isInstalled(installDir)) {
    console.warn(
      `Orquestador Desktop seguía instalado en ${installDir}: se desinstala en afterAll.`,
    );
    if (existsSync(join(installDir, "unins000.exe"))) {
      uninstall(
        installDir,
        join(dirname(installDir), "uninstall-afterall.log"),
      );
    }
    if (!(await waitUntilUninstalled(installDir))) {
      console.warn(
        "El desinstalador no borró su clave: se eliminan la clave y el acceso creados por la prueba.",
      );
      removeKey(userUninstallKey);
      rmSync(startMenuShortcut, { force: true });
    }
  }
  if (
    savedPath !== undefined &&
    !isDeepStrictEqual(readUserPath(), savedPath)
  ) {
    console.warn("El Path de usuario difiere del guardado: se restaura.");
    writeUserPath(savedPath);
  }
  workspace?.remove();
});

test("silent per-user setup installs, runs and uninstalls without leaving traces", async () => {
  test.setTimeout(2_400_000);

  const found = existingInstallation();
  expect(
    found,
    `Ya existe una instalación de Orquestador Desktop (${found.join(", ")}). La prueba se detiene sin tocar nada: pide indicaciones antes de desinstalarla.`,
  ).toEqual([]);

  savedPath = readUserPath();
  const before = protectedState();
  workspace = temporaryDirectory("orq-installer-");
  const directory = join(
    realpathSync.native(workspace.path),
    "Programs",
    "OrquestadorDesktop",
  );

  await test.step("builds the unsigned setup and portables", () => {
    const result = spawnSync(
      "powershell",
      [
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        join(repoRoot, "scripts", "build-release.ps1"),
        "-Version",
        VERSION,
        "-Installer",
      ],
      { cwd: repoRoot, stdio: "inherit" },
    );
    expect(result.status, "build-release.ps1").toBe(0);
    expect(
      existsSync(join(releases, `OrquestadorDesktop-${VERSION}.exe`)),
    ).toBe(true);
    for (const name of commandNames) {
      const portable = spawnSync(
        join(releases, `${name}-${VERSION}.exe`),
        ["--version"],
        { encoding: "utf8" },
      );
      expect(portable.status, portable.stderr).toBe(0);
      expect(portable.stdout).toContain(VERSION);
    }
  });

  await test.step("installs silently into a temporary directory", () => {
    installDir = directory;
    const result = spawnSync(setupExecutable, [
      ...silent,
      `/DIR=${directory}`,
      "/TASKS=startmenuicon",
      `/LOG=${test.info().outputPath("setup.log")}`,
    ]);
    expect(result.status, "setup").toBe(0);
    for (const name of installedExecutables) {
      expect(existsSync(join(directory, name)), name).toBe(true);
    }
    const registration = readRegistration();
    expect(registration).toMatchObject({
      DisplayName: "Orquestador Desktop",
      DisplayVersion: VERSION,
    });
    expect(sameDirectory(registration!.InstallLocation, directory)).toBe(true);
    expect(
      sameDirectory(registration!["Inno Setup CodeFile: PathEntry"], directory),
    ).toBe(true);
    expect(existsSync(startMenuShortcut)).toBe(true);
    expect(autostartValue()).toBeNull();
  });

  await test.step("adds the install directory to the user Path once, keeping its type", () => {
    const separator =
      !savedPath || savedPath.value === "" || savedPath.value.endsWith(";")
        ? ""
        : ";";
    expect(readUserPath()).toEqual({
      kind: savedPath?.kind ?? "ExpandString",
      value: `${savedPath?.value ?? ""}${separator}${directory}`,
    });
    expect(
      pathEntries(readUserPath()).filter((entry) =>
        sameDirectory(entry, directory),
      ),
    ).toHaveLength(1);
    const commands = commandsFromRegistryPath(commandNames);
    for (const name of commandNames) {
      expect(sameDirectory(dirname(commands[name].path), directory)).toBe(true);
      expect(commands[name].version).toContain(VERSION);
    }
  });

  const sandbox = createSandbox();
  try {
    await test.step("opens the installed desktop app with isolated data and closes it", async () => {
      const debugPort = await freePort();
      const endpoint = `http://127.0.0.1:${debugPort}`;
      const app = spawn(join(directory, "OrquestadorDesktop.exe"), [], {
        env: {
          ...sandbox.environment,
          WEBVIEW2_USER_DATA_FOLDER: join(dirname(sandbox.dataDir), "webview2"),
          WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${debugPort}`,
        },
        stdio: "ignore",
      });
      try {
        await expect
          .poll(() => app.exitCode === null && responds(endpoint), {
            timeout: 30_000,
          })
          .toBe(true);
        const browser = await chromium.connectOverCDP(endpoint);
        try {
          await expect.poll(() => Boolean(appPage(browser))).toBe(true);
          const page = appPage(browser)!;
          await expectLinkedShell(page);
          expect(
            await page.evaluate(
              async () => (await fetch("/api/v1/capabilities")).status,
            ),
          ).toBe(200);
        } finally {
          await browser.close();
        }
        expect(closeMainWindow(app.pid!)).toBe(true);
        await expect.poll(() => app.exitCode, { timeout: 15_000 }).toBe(0);
      } finally {
        stopProcessTree(app);
      }
      expect(existsSync(join(sandbox.dataDir, "proveedores.json"))).toBe(true);
    });

    await test.step("starts the installed orq-server with isolated data", async () => {
      const server = spawn(join(directory, "orq-server.exe"), ["--port", "0"], {
        env: sandbox.environment,
        stdio: ["ignore", "pipe", "pipe"],
      });
      try {
        const line = await launchUrl(server);
        expect(line).toMatch(
          /^URL: http:\/\/127\.0\.0\.1:\d+\/auth\?token=[0-9a-f]{32}$/,
        );
        const origin = new URL(line.replace(/^URL: /, "")).origin;
        expect((await fetch(`${origin}/api/v1/capabilities`)).status).toBe(401);
      } finally {
        stopProcessTree(server);
      }
    });

    const data = tree(sandbox.dataDir);

    await test.step("uninstalls silently and removes only what setup installed", async () => {
      expect(
        uninstall(directory, test.info().outputPath("uninstall.log")),
      ).toBe(0);
      expect(await waitUntilUninstalled(directory)).toBe(true);
      expect(existsSync(startMenuShortcut)).toBe(false);
      expect(readUserPath()).toEqual(savedPath);
      expect(commandsFromRegistryPath(commandNames)).toEqual({});
      expect(tree(sandbox.dataDir)).toEqual(data);
      const after = protectedState();
      expect(after.skills).toEqual(before.skills);
      expect(after.appData).toEqual(before.appData);
      before.vendors.forEach((names, index) => {
        expect(after.vendors[index], vendorHomes[index]).toEqual(
          names === null ? null : expect.arrayContaining(names),
        );
      });
    });
  } finally {
    sandbox.remove();
  }
});

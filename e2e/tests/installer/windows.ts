import { spawnSync } from "node:child_process";
import { existsSync, lstatSync, readdirSync } from "node:fs";
import { join } from "node:path";

const APP_GUID = "5F1ACB34-7DAA-4D4B-8687-B555705C4324";
const UNINSTALL_SUBKEY = `Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{${APP_GUID}}_is1`;
const WOW_UNINSTALL_SUBKEY = UNINSTALL_SUBKEY.replace(
  "Software\\",
  "Software\\WOW6432Node\\",
);

export const userUninstallKey = `HKCU:\\${UNINSTALL_SUBKEY}`;
export const uninstallKeys = [
  userUninstallKey,
  `HKLM:\\${UNINSTALL_SUBKEY}`,
  `HKLM:\\${WOW_UNINSTALL_SUBKEY}`,
];

export interface RegistryValue {
  kind: string;
  value: string;
}

export interface Registration {
  DisplayName: string;
  DisplayVersion: string;
  InstallLocation: string;
  "Inno Setup CodeFile: PathEntry": string;
}

export function powershell(
  command: string,
  environment: NodeJS.ProcessEnv = process.env,
): string {
  const result = spawnSync(
    "powershell",
    [
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      `[Console]::OutputEncoding = [Text.Encoding]::UTF8; ${command}`,
    ],
    { encoding: "utf8", env: environment },
  );
  if (result.status !== 0) {
    throw new Error(`PowerShell falló (${result.status}): ${result.stderr}`);
  }
  return result.stdout.trim();
}

function quoted(text: string): string {
  return `'${text.replaceAll("'", "''")}'`;
}

export function readUserPath(): RegistryValue | null {
  return JSON.parse(
    powershell(
      "$key = Get-Item HKCU:\\Environment; if ($key.GetValueNames() -contains 'Path') { [ordered]@{ kind = $key.GetValueKind('Path').ToString(); value = $key.GetValue('Path', $null, 'DoNotExpandEnvironmentNames') } | ConvertTo-Json -Compress } else { 'null' }",
    ),
  );
}

export function writeUserPath(saved: RegistryValue | null): void {
  const update = saved
    ? "$key.SetValue('Path', $env:SAVED_PATH_VALUE, [Microsoft.Win32.RegistryValueKind]$env:SAVED_PATH_KIND)"
    : "$key.DeleteValue('Path', $false)";
  powershell(
    `$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true); ${update}; $key.Close(); Add-Type -Namespace Win32 -Name Environment -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr window, uint message, UIntPtr wParam, string lParam, uint flags, uint timeout, out UIntPtr result);'; $result = [UIntPtr]::Zero; [void][Win32.Environment]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$result)`,
    {
      ...process.env,
      SAVED_PATH_VALUE: saved?.value ?? "",
      SAVED_PATH_KIND: saved?.kind ?? "",
    },
  );
}

export function pathEntries(path: RegistryValue | null): string[] {
  return (path?.value ?? "").split(";");
}

export function sameDirectory(left: string, right: string): boolean {
  const normalize = (path: string) =>
    path.trim().replace(/\\+$/, "").toLowerCase();
  return normalize(left) === normalize(right);
}

export function keyExists(key: string): boolean {
  return powershell(`Test-Path -LiteralPath ${quoted(key)}`) === "True";
}

export function readRegistration(): Registration | null {
  return JSON.parse(
    powershell(
      `$key = ${quoted(userUninstallKey)}; if (Test-Path -LiteralPath $key) { Get-ItemProperty -LiteralPath $key | Select-Object DisplayName, DisplayVersion, InstallLocation, 'Inno Setup CodeFile: PathEntry' | ConvertTo-Json -Compress } else { 'null' }`,
    ),
  );
}

export function autostartValue(): string | null {
  return JSON.parse(
    powershell(
      "(Get-ItemProperty -LiteralPath 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name OrquestadorDesktop -ErrorAction SilentlyContinue).OrquestadorDesktop | ConvertTo-Json -Compress",
    ) || "null",
  );
}

export function removeKey(key: string): void {
  powershell(
    `Remove-Item -LiteralPath ${quoted(key)} -Recurse -Force -ErrorAction SilentlyContinue`,
  );
}

export interface ResolvedCommand {
  path: string;
  version: string;
}

export function commandsFromRegistryPath(
  names: string[],
): Record<string, ResolvedCommand> {
  const list = names.map(quoted).join(", ");
  return JSON.parse(
    powershell(
      `$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User'); $found = [ordered]@{}; foreach ($name in @(${list})) { $command = Get-Command "$name.exe" -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1; if ($command) { $found[$name] = [ordered]@{ path = $command.Source; version = (& $command.Source --version | Out-String).Trim() } } }; ConvertTo-Json $found -Compress`,
    ),
  );
}

export function closeMainWindow(pid: number): boolean {
  return powershell(`(Get-Process -Id ${pid}).CloseMainWindow()`) === "True";
}

export function entryNames(root: string): string[] | null {
  return existsSync(root) ? readdirSync(root).sort() : null;
}

export function tree(root: string): string[] | null {
  if (!existsSync(root)) {
    return null;
  }
  return readdirSync(root, { recursive: true, encoding: "utf8" })
    .sort()
    .map((relative) => {
      const stats = lstatSync(join(root, relative));
      return `${relative} ${stats.isDirectory() ? "dir" : stats.size} ${stats.mtimeMs}`;
    });
}

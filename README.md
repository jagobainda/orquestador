<div align="center">

<img src="src-tauri/icons/icon.png" alt="Orquestador Desktop" width="64" height="64">

# Orquestador Desktop

A Windows desktop app and local web app that host Claude **orquestador**
sessions, plus the `orq` CLI that runs their deterministic tools.

Pick a project, choose an enabled Claude model and write a prompt. Follow
subagents and console actions in the live tree, and answer questions or
permission requests in the «Orquestador» dialog.

</div>

## What it includes

| Component | Description |
| --- | --- |
| **Orquestador Desktop** | Windows app that opens the shared UI in a WebView2 window and stays in the tray while a run is active. |
| **`orq-server`** | The same UI served in your browser at `http://127.0.0.1`. |
| **`orq`** | Spanish CLI for configuration, quotas, model selection, supervised launches and history, with parity with the former Python `orq.py`. It works without the app or a Python runtime. |
| **`orquestador` skill** | [skill/orquestador](skill/orquestador/SKILL.md) contains only Markdown and calls `orq` for every deterministic step. |

The CLI and both app modes share one data folder, `%LOCALAPPDATA%\OrquestadorDesktop`,
or the absolute path in `ORQ_DATA_DIR`. It holds `proveedores.json`,
`politica.json`, the `historico.sqlite3` history and the app's run records.

## Requirements

- Windows 10 or 11.
- [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/),
  included in current Windows installations. Setup stops and links to it when
  it is missing.
- [Claude Code](https://docs.anthropic.com/en/docs/claude-code/overview)
  2.1.334 or newer, signed in and available in `PATH`, with the `orquestador`
  skill installed. The app hosts the orchestrator through it.
- Optional: the CLIs of the worker providers you enable in `proveedores.json`,
  such as Codex CLI, Kimi Code or Google Antigravity CLI, each signed in.

## Install

1. Build `releases\OrquestadorDesktop-Setup-<version>.exe` as described in
   [Build from source](#build-from-source).
2. Run it and follow the wizard. It installs for the current user only, with no
   administrator rights.
3. Keep **Create a Start menu shortcut** selected and enable **Start
   Orquestador Desktop with Windows** if you want it.

Setup always installs to `%LOCALAPPDATA%\Programs\OrquestadorDesktop`:
`OrquestadorDesktop.exe`, `orq.exe` and `orq-server.exe`. It adds that folder
to your user `PATH`, so open a new terminal before running `orq` or
`orq-server`.

During the user-confirmed cutover, the runtime skill is copied manually from
[skill/orquestador](skill/orquestador/) to the ordinary directories
`%USERPROFILE%\.claude\skills\orquestador` and
`%USERPROFILE%\.agents\skills\orquestador`. Setup packages only the three
executables. Both installed skill directories also hold the `evals/` fixtures
described in [ADR 0020](.agents/decisions/0020-runtime-skill-and-evals.md).

To uninstall, open **Windows Settings → Apps → Installed apps**, find
**Orquestador Desktop** and select **Uninstall**. The uninstaller removes the
executables, the shortcut, the autostart value and only the `PATH` entry it
added. It does not touch:

- the data folder `%LOCALAPPDATA%\OrquestadorDesktop`;
- `~/.claude`, `~/.codex`, `~/.kimi-code` or `~/.gemini`;
- installed skills;
- the WebView2 Runtime.

The release script also writes portable executables to `releases\`:
`OrquestadorDesktop-<version>.exe`, `orq-<version>.exe` and
`orq-server-<version>.exe`.

## Migrate from the Python skill

`orq` does not create configuration on its own. On an empty data folder, either
open the app, which installs a starting configuration, or import your existing
setup:

```powershell
orq migrar --desde "$HOME\.claude\skills\orquestador"
```

`orq migrar` copies `proveedores.json` and `politica.json` from `--desde` and
the real history, taken from `--historico`, then `ORQUESTADOR_HISTORICO`, then
`%LOCALAPPDATA%\orquestador\historico.sqlite3`. It applies schema migrations to
a staged copy and never modifies the source. It prints `{ok, cambiado, avisos}`
and is idempotent: logically equal data changes nothing.

Migration stops with exit code 1 when the two installed skill copies
(`~/.claude/skills/orquestador` and `~/.agents/skills/orquestador`) have
different configuration, when the source history is in use, or when the data
folder already holds different data. In that last case `--sobrescribir`
replaces it after saving a backup in `backups\` inside the data folder.
`historico.sqlite3` copies inside the skill are ignored and reported in
`avisos`.

## Start the app

### Desktop mode

Open **Orquestador Desktop** from the Start menu. Closing the window while any
project has an active run hides it in the tray. The tray offers only showing
the window and quitting. Quitting with active runs asks for confirmation.

### Web mode

```powershell
orq-server
```

With no `--port` or `ORQ_PORT`, the server tries `127.0.0.1:4317` and uses a
free loopback port if `4317` is occupied. It prints a single launch line with
the port it bound.

```text
URL: http://127.0.0.1:4317/auth?token=...
```

Open the printed URL in your browser. Each launch URL works once. If the page
asks for it again, restart `orq-server` and open the new URL. An occupied port
explicitly selected through `--port <port>` or `ORQ_PORT` causes startup to fail.
Pass `--port 0` to request any free port. Stop the server with `Ctrl+C`. Closing
a browser tab leaves runs active.

In both modes, one instance can run several projects at once, with one active
orchestrator per project. Starting a second server on the same data folder fails.

## Use `orq`

Global options precede the command: `orq [--config PATH] [--politica PATH]
[--db PATH] <command>`. Run `orq --help` or `orq <command> --help` for every
flag. JSON arguments accept an inline object, a file path or `-` for stdin.

| Command | Example |
| --- | --- |
| `validar` | `orq validar` |
| `comprobar` | `orq comprobar --orquestador claude --catalogo --capacidad <scratch>\capacidad.json` |
| `capacidad` | `orq capacidad --orquestador claude/<model> --capacidad <scratch>\capacidad.json` |
| `cuota` | `orq cuota --proveedor codex --capacidad <scratch>\capacidad.json` |
| `modelos` | `orq modelos --proveedor codex` |
| `comando` | `orq comando --proveedor codex --modelo <model> --rol revision --repo .` |
| `lanzar` | `orq lanzar --proveedor codex --modelo <model> --rol implementacion --repo . --brief <scratch>\T1.md --meta <scratch>\T1\meta.json` |
| `cancelar` | `orq cancelar --meta <scratch>\T1\meta.json` |
| `seleccionar` | `orq seleccionar --tarea <scratch>\tareas\T1.json --capacidad <scratch>\capacidad.json --ejecucion E1 --registrar` |
| `registrar` | `orq registrar evaluacion --datos <scratch>\evaluacion.json` |
| `stats` | `orq stats --proveedor codex --categoria implementacion` |
| `historial` | `orq historial --ultimos 10` |
| `validar-plan` | `orq validar-plan <scratch>\plan.json` |
| `modelo` | `orq modelo pendientes --criticidad alta` |
| `proveedor` | `orq proveedor desactivar kimi` |
| `migrar` | `orq migrar --desde <skill folder> --sobrescribir` |

Exit code `0` means success, `1` a runtime failure and `2` a usage or validation
error. The full surface is in the [CLI contract](.agents/contracts/orq-cli.md).

## Export and import

The **Datos** panel exports a portable ZIP with `proveedores.json`,
`politica.json`, `historico.sqlite3` and a manifest. Transcripts, credentials,
logs and app run records stay on the machine.

To import, choose a ZIP exported by the app. The app validates it and shows a
preview before changing anything. Select **Confirmar importación** to replace
the current configuration and history; a backup of the current data is saved
first. The preview expires after 10 minutes. Confirm the import once all
projects' active runs have ended.

## How it is tested

Tests never spend provider quota: they use synthetic fixtures and fake provider
CLIs. Run these from the repository root:

| Check | Command |
| --- | --- |
| Rust format, lint and tests | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` |
| Web format, lint, types and tests | `npm --prefix web run format:check`, `npm --prefix web run lint`, `npm --prefix web run typecheck`, `npm --prefix web test` |
| Python parity | `cargo test --locked -p orq-cli --test parity -- --include-ignored` |
| Web end-to-end | `npm --prefix e2e test` |
| Desktop smoke | `npm --prefix e2e run test:desktop` |
| Installer smoke | `npm --prefix e2e run test:installer` |
| Skill smoke | `npm --prefix e2e run test:skill` |

The parity suite compares `orq` with the Python `orq.py`. It needs Python and
`ORQ_PYTHON_SKILL_DIR` pointing to a read-only copy of the original skill.

> [!WARNING]
>
> `test:installer` runs the real setup from `releases\` silently, then
> uninstalls it from this machine and checks that `PATH`, the data folder,
> provider folders and skills are left as they were.

The complete list is in [AGENTS.md](AGENTS.md).

## Build from source

On Windows, install the Rust stable toolchain (1.95 or newer) with the MSVC
target, the Visual Studio C++ Build Tools and a Windows SDK, Node.js with npm
and Inno Setup 6 (`winget install JRSoftware.InnoSetup`). Run the following
commands from the repository root:

```powershell
npm --prefix web ci
npm --prefix e2e ci
npm --prefix web run build
cargo build --workspace --locked
.\scripts\build-release.ps1 -Version 0.9.5 -Installer
```

Build the web assets before the workspace, since the server embeds them. In a
checkout, start the web mode with `cargo run --locked -p orq-server` and the
desktop app with `cargo run --locked -p orquestador-desktop`.

The release script writes the portable executables and
`releases\OrquestadorDesktop-Setup-0.9.5.exe`. Omit `-Installer` for portables
only. Pass `-Sign -CertThumbprint <thumbprint>` and, if needed, `-KeyInfoFile`
to sign with Certum.

## Documentation

- [Architecture](.agents/architecture.md)
- [Design](DESIGN.md)
- [Adding a provider](.agents/adding-a-provider.md)
- [Architecture decisions](.agents/decisions/README.md)
- [HTTP/WebSocket contract](.agents/contracts/http-ws-api.md) and
  [data contract](.agents/contracts/data.md)

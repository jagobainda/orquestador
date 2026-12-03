# Windows release packaging

## Context

The user wants the widgets' release and per-user Inno conventions while preserving application state and PATH. Installed machines have no Cargo, so the web mode needs its own installed server.

## Decision

Build Vite, then invoke the npm-installed Tauri CLI with tauri build --no-bundle and build orq and orq-server with locked Cargo on MSVC. Use AppName `OrquestadorDesktop`, `installer/OrquestadorDesktop.iss`, output `releases\OrquestadorDesktop-Setup-<version>.exe`, and install to `{localappdata}\Programs\OrquestadorDesktop`. Assign the stable new AppId 5F1ACB34-7DAA-4D4B-8687-B555705C4324. Install `OrquestadorDesktop.exe`, `orq.exe` and `orq-server.exe` together in `{app}`, which is the directory setup adds to the user PATH. Use a single original multi-size ICO.

## Consequences

Replicate widget setup options and optional Certum signing without running it during development. On an installed machine `orq-server` from a new terminal starts the web mode. For PATH, preserve value type, ordering and unrelated entries, track an install-owned addition, and only remove that addition. Use Restart Manager CloseApplications and controlled shutdown; never terminate by image name. Uninstall removes only own artifacts and leaves data and skill clones. The WebView2 check is in [ADR 0016](0016-webview2-prerequisite.md).

## Setup and release contract

Use Inno Setup 6, `PrivilegesRequired=lowest`, `CloseApplications=yes`, `ChangesEnvironment=yes`, `#define AppVersion`, `lzma2/ultra64`, `WizardStyle=modern`, English and Spanish messages, and 16/32/48/64/128/256 px icon sizes. Start-menu icon is selected by default and launch with Windows is unselected. The installer uses only the app's uninstall registration and optional autostart value. Setup may launch the app interactively and skips it in silent mode.

`scripts/build-release.ps1` accepts `-Version`, `-Installer` and optional `-Sign -CertThumbprint -KeyInfoFile`. Search for ISCC.exe under Program Files (x86), Program Files and the user's LocalAppData Programs directory at the documented Inno Setup 6 path, and print `winget install JRSoftware.InnoSetup` if missing. It builds the desktop app from the Cargo package `orquestador-desktop`, `orq` and `orq-server` and copies them as the portables `releases\OrquestadorDesktop-<version>.exe`, `releases\orq-<version>.exe` and `releases\orq-server-<version>.exe`. The setup installs the fixed names above and writes only its owned PATH change. With opt-in user signing, sign and verify the three portable inputs, `orq-server` included, before building setup, then sign and verify setup, using Certum and SHA-256 with the widget convention. Worker verification uses the unsigned path.

## Addendum: PATH ownership

Setup reads the previous ownership before Inno recreates the uninstall key. In `RegisterPreviousData`, it retains ownership of a matching entry recorded by an earlier install or records ownership after adding and reading back the entry. `SetPreviousData('PathEntry')` stores it as `Inno Setup CodeFile: PathEntry` under the app's `Uninstall\{AppId}_is1` key. The uninstaller reads it through `HKA` in `usUninstall` and removes only the owned entry. An emptied PATH value is deleted. Setup and the uninstaller log PATH failures in Spanish. A removal failure stops uninstallation so the user can retry with the ownership record intact.

## Addendum on the fixed installation directory

Setup hides the directory page, ignores previously selected destinations and rejects overrides that resolve to any location other than `{localappdata}\Programs\OrquestadorDesktop`. Keeping the binaries in the per-user Programs directory uses the Windows profile's access controls for the binaries exposed through PATH and autostart. A previous installation registered at a different location must be uninstalled before setup can register a new one.

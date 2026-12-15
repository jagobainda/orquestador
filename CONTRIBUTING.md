# Contributing

Read [AGENTS.md](AGENTS.md) first. It holds the project rules, including the ban
on code comments, and the complete list of checks.

## How it fits together

| Component | Description |
| --- | --- |
| `orq` | Spanish CLI for configuration, quotas, model selection, supervised launches and history. The skill calls it for every deterministic step. |
| Orquestador Desktop | Windows app that opens the Providers page in a WebView2 window. |
| `orq-server` | The same page served in a browser over loopback. |
| [skill/orquestador](skill/orquestador/SKILL.md) | The Markdown-only skill that the orchestrator follows. |
| [claude-plugin/orquestador](claude-plugin/orquestador/) | Claude Code plugin with the agent types `orquestador:codex`, `orquestador:antigravity` and `orquestador:kimi`, each of which runs `orq lanzar`. |

## Build from source

On Windows, install:

- the Rust stable toolchain (1.95 or newer) with the MSVC target;
- the Visual Studio C++ Build Tools and a Windows SDK;
- Node.js with npm;
- Inno Setup 6 (`winget install JRSoftware.InnoSetup`).

Then run from the repository root:

```powershell
npm --prefix web ci
npm --prefix e2e ci
npm --prefix web run build
cargo build --workspace --locked
.\scripts\build-release.ps1 -Version 0.9.11 -Installer
```

Build the web assets before the workspace, since the server embeds them. In a
checkout, start the web mode with `cargo run --locked -p orq-server` and the
desktop app with `cargo run --locked -p orquestador-desktop`.

The release script writes portable executables and
`releases\OrquestadorDesktop-Setup-0.9.11.exe`. Omit `-Installer` to build the
portable executables only. Pass `-Sign -CertThumbprint <thumbprint>` and, if
needed, `-KeyInfoFile` to sign with Certum.

## Tests

Tests never spend provider quota: they use synthetic fixtures and fake provider
CLIs. The commands are in the
[AGENTS.md command table](AGENTS.md#commands-after-scaffolding).

> [!WARNING]
>
> `npm --prefix e2e run test:installer` installs the real setup silently on this
> machine and then uninstalls it. It stops without changing anything if
> Orquestador Desktop is already installed.

## Documentation

- [Architecture](.agents/architecture.md)
- [Design](DESIGN.md)
- [Adding a provider](.agents/adding-a-provider.md)
- [Architecture decisions](.agents/decisions/README.md)
- [CLI contract](.agents/contracts/orq-cli.md),
  [HTTP contract](.agents/contracts/http-api.md),
  [data contract](.agents/contracts/data.md) and
  [Claude Code plugin contract](.agents/contracts/claude-code-plugin.md)

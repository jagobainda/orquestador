# Installation

## Requirements

- Windows 10 or 11.
- [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/),
  included in current Windows installations. Setup stops and links to it when
  it is missing.
- [Claude Code](https://docs.anthropic.com/en/docs/claude-code/overview) in the
  terminal, VS Code or the desktop app, signed in. The plugin was tested with
  Claude Code 2.1.345.
- Optional: the CLIs of the worker providers you want to use, such as Codex CLI,
  Kimi Code or Google Antigravity CLI, each signed in.

## 1. Install the app

1. Download `OrquestadorDesktop-Setup-<version>.exe` from
   [Releases](https://github.com/jagobainda/orquestador/releases/latest). The
   setup is not signed, so Windows SmartScreen may ask you to confirm.
2. Run it and follow the wizard. It installs for the current user only, with no
   administrator rights.

Setup installs `OrquestadorDesktop.exe`, `orq.exe` and `orq-server.exe` in
`%LOCALAPPDATA%\Programs\OrquestadorDesktop` and adds that folder to your user
`PATH`. Open a new terminal before running `orq`.

Open **Orquestador Desktop** from the Start menu. On first start it writes a
starting configuration to the data folder, `%LOCALAPPDATA%\OrquestadorDesktop`,
or to the absolute path in `ORQ_DATA_DIR`. Turn on the providers you use there.

## 2. Install the skill and the plugin

Clone this repository, then run the following from its root in PowerShell:

```powershell
Copy-Item -Recurse -Force skill\orquestador "$HOME\.claude\skills\"
Copy-Item -Recurse -Force skill\orquestador "$HOME\.agents\skills\"
claude plugin marketplace add "$PWD\claude-plugin"
claude plugin install orquestador@orquestador-desktop
```

The first two lines install the `orquestador` skill for Claude Code and for the
other agents that read `~/.agents/skills`. The last two install the Claude Code
plugin, which shows Codex, Antigravity and Kimi workers as native subagents. It
loads in the terminal, in VS Code and in the Code tab of the desktop app.

In the desktop app you can also click **+** next to the prompt box, then
**Plugins → Add marketplace**, enter the path of the `claude-plugin` folder and
add `orquestador`.

The plugin runs `orq` from `PATH`. If `orq` is somewhere else, set the plugin's
`orqPath` option to its absolute path, for example with
`--config orqPath=<path>\orq.exe` on `claude plugin install`.

## 3. Use it

In Claude Code, type `/orquestador` followed by the task. Run `orq --help` to
see the CLI that the skill uses.

To open the Providers page in a browser instead of the app, run `orq-server` and
open the URL it prints. Each URL works once.

## Move your data

To move your setup to another machine, close the app and every `orq` process.
Then copy `proveedores.json`, `politica.json` and `historico.sqlite3`, plus
`historico.sqlite3-wal` if it exists, from the data folder into the data folder
of the other machine while nothing there uses it.

## Uninstall

Open **Windows Settings → Apps → Installed apps**, find **Orquestador Desktop**
and select **Uninstall**. It removes the executables, the shortcut, the
autostart entry and the `PATH` entry it added. It keeps the data folder, the
installed skills and the provider folders such as `~/.claude` or `~/.codex`.

Remove the plugin with `claude plugin uninstall orquestador@orquestador-desktop`.

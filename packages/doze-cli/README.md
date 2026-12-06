# @iyowei/doze-cli

> Zero-dependency cross-OS remote sleep CLI over SSH (Windows / Linux / macOS) with detached dispatch, offline confirmation, and read-only sleep blocker diagnostics.

[中文文档](https://github.com/iyowei/clis/blob/main/packages/doze-cli/README.zh-CN.md) · [Programmable API (`@iyowei/doze`)](https://github.com/iyowei/clis/tree/main/packages/doze) · [CLI Contract](https://github.com/iyowei/clis/blob/main/packages/doze-cli/docs/designs/cli-surface.md)

## Installation

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm release). Run from a repository clone or install from a local tarball built via `npm pack`:

```shell
# From a clone of iyowei/clis
bun install
bun run build
./packages/doze-cli/bin/doze --help
```

## Quick Start

Zero config needed — reuse any host from `~/.ssh/config` or `user@host` directly:

```shell
# Sleep a Windows / Linux / macOS host and confirm it goes offline
doze win

# Enter S4 hibernation (Windows / Linux; rejected on macOS)
doze win --hibernate

# Sleep after a 5-second detached delay
doze linux-box --delay 5

# Preview planned remote action without executing
doze mac --dry-run

# Read-only diagnostics (SSH, sleep privilege, powercfg / systemd-inhibit / pmset blockers)
doze doctor win
```

## Optional Config (`doze init` / `doze list`)

Save a default target or per-host preferences (`~/.config/doze/config.json` or `%APPDATA%\doze\config.json`):

```shell
doze init --name win --os windows --default
doze list
doze
```

## Why Dedicated Windows OpenSSH Handling

- Invokes Win32 1-byte `BOOLEAN` `PowrProf.dll::SetSuspendState(0, 0, 0)` (or `(1, 0, 0)` with `--hibernate`) via `powershell.exe -NoProfile -NonInteractive -EncodedCommand` after enabling `SeShutdownPrivilege` — prevents `rundll32` from accidentally triggering S4 hibernation (breaking WoL) and works regardless of whether Windows OpenSSH defaults to `cmd.exe`, `powershell.exe`, `pwsh`, or Git Bash.
- Verifies privileges synchronously first, spawns a detached background child out-of-band via WMI/CIM `Win32_Process::Create` (escaping Win32-OpenSSH's Job Object, with `Start-Process` fallback) that waits `--delay` before calling `SetSuspendState`, writes raw UTF-8 `DOZE_JSON` directly to stdout (avoiding both CP936/GBK corruption and PowerShell 5.1 headless `ERROR_INVALID_HANDLE`), and closes SSH cleanly with exit code `0`.
- Confirms the target actually goes offline via TCP (or SSH under `ProxyJump`); if it times out still online, `doze doctor <target>` surfaces active wake locks (`powercfg /requests`, `systemd-inhibit`, `pmset -g assertions`).

## Subcommands & Options

- `doze [<target>]`: Sleep SSH host, `user@host`, or saved alias (uses `defaultTarget` or sole saved target if omitted; pass `-- <target>` to disambiguate a host named like a subcommand).
- `doze doctor [<target>]`: Strictly read-only diagnostics (never sleeps the host).
- `doze init` / `doze list`: Manage optional saved targets (`--name <alias>`, `--ssh <target>`, `--default`, `-y`/`--yes`).
- `doze lang [system|en|zh]` / `doze update` / `doze uninstall`: Shared language preference, self-update, and self-uninstall commands (`uninstall` also accepts `-y`/`--yes`, `--dry-run`, `--keep-config`).
- Options: `-c, --config <path>`, `-o, --os <auto|windows|linux|macos>` (aliases: `win`/`win32`/`mac`/`darwin`/`osx`), `--hibernate`, `-d, --delay <sec>`, `-t, --timeout <sec>`, `--ssh-timeout <sec>`, `-H, --host <host>`, `-p, --port <port>`, `--no-wait`, `--dry-run`, `--force`, `--name <alias>`, `--ssh <target>`, `--default`, `-y, --yes`, `--json`, `--lang <system|en|zh>`, `-V, --version`, `-h, --help`.
- Environment variables: `DOZE_CONFIG`, `DOZE_LANG` / `CLIS_LANG`, `XDG_CONFIG_HOME`, `NO_COLOR`, `TERM=dumb`, `DOZE_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`.

## Exit Codes

- `0`: Asleep / already offline / dry-run / dispatched (`--no-wait` or unresolved probe host) / read-only diagnostics, help/version, and management commands (`list`, `init`, `lang`, `update`, `uninstall`, including `Ctrl+C` in interactive `init` or `uninstall`).
- `1`: Invalid arguments, SSH or privilege failure, unsupported mode, or host stayed online until timeout.
- `130`: Cancelled via `Ctrl+C` (`SIGINT`) at any stage of `doze` execution or `doze doctor`.

## License

MIT © iTonyYo

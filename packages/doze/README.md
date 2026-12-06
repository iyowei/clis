# @iyowei/doze

> Zero-dependency dual-runtime remote sleep API over SSH for Windows, Linux, and macOS with sleep blocker diagnostics.

[中文文档](https://github.com/iyowei/clis/blob/main/packages/doze/README.zh-CN.md) · [CLI (`@iyowei/doze-cli`)](https://github.com/iyowei/clis/tree/main/packages/doze-cli) · [API Design](https://github.com/iyowei/clis/blob/main/packages/doze/docs/designs/doze-api.md)

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm release). Use from a repository clone or workspace dependency.

## Features

- **Zero-config first**: Pass any `~/.ssh/config` alias (e.g. `win`) or `user@host` directly, with optional `config.json` defaults (`~/.config/doze/config.json` / `%APPDATA%\doze\config.json`).
- **Windows first-class sleep & hibernation**: Invokes 1-byte Win32 `BOOLEAN` `PowrProf.dll::SetSuspendState(0, 0, 0)` (or `(1, 0, 0)` when `hibernate: true` for S4 hibernation) via UTF-16LE `-EncodedCommand` PowerShell P/Invoke after explicitly enabling `SeShutdownPrivilege` — avoids `rundll32` accidentally triggering S4 hibernation and preserves Wake-on-LAN readiness.
- **Cross-OS support**: Auto-detects or explicitly targets `windows`, `linux` (`systemctl` / `loginctl` with root, least-privilege `sudo -n -l`, or logind/Polkit checks), and `macos` (`pmset sleepnow`, rejecting `hibernate: true`).
- **Detached dispatch + offline confirmation**: Verifies prerequisites synchronously before detaching a background child that waits `delayMs` (default `1_500` ms) so SSH exits cleanly with code `0`, then polls TCP (or SSH under `ProxyJump` / `ProxyCommand`) until the host goes offline.
- **Read-only sleep blocker diagnostics**: `diagnoseDoze()` inspects local `ssh`, connectivity, sleep permissions, and active wake locks (`powercfg /requests`, `systemd-inhibit` `block` entries, `pmset -g assertions`) without sleeping the host.
- **Dual runtime & zero deps**: Works identically on Bun and Node.js (`>= 22.18.0`), with native bilingual (`'zh' | 'en'`) messages and `AbortSignal` cancellation.

## Usage

```ts
import { diagnoseDoze, dozeTarget } from '@iyowei/doze';

const report = await dozeTarget({
  target: 'win',
  os: 'auto',
  wait: true,
  locale: 'en',
});

console.log(report.status, report.os, report.elapsedMs);

const diag = await diagnoseDoze({ target: 'win', locale: 'en' });
console.log(diag.canSleep, diag.blockers);
```

## License

MIT © iTonyYo

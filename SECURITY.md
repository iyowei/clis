# Security Policy

## Supported versions

Security fixes are released as new versions; only the latest published release of each published package is supported:

- `create-clis`: the monorepo collection scaffold CLI;
- `@iyowei/sweep-cli` / `@iyowei/sweep`: the `sweep` general multi-toolchain workspace cleaner CLI and programmable API;
- `@iyowei/codd-cli` / `@iyowei/codd`: the MongoDB 9.0 provisioning CLI and programmable API.
- `@iyowei/redd-cli` / `@iyowei/redd`: the Redis 8 provisioning CLI and programmable API.
- `@iyowei/fan-cli` / `@iyowei/fan`: the macOS AppleSMC fan control CLI and programmable API.
- `@iyowei/wake-cli` / `@iyowei/wake`: the subnet-aware Wake-on-LAN and SSH relay CLI and programmable API.
- `@iyowei/rim-cli` / `@iyowei/rim`: the all-in-one black-box website audit and release gate CLI and programmable API.

Older releases do not receive fixes.

## Reporting a vulnerability

Please report suspected vulnerabilities privately, through GitHub's private reporting form: open the repository's Security tab, go to Advisories, and click Report a vulnerability. Do not open a public issue for a security problem. If the private form is unavailable, open a short issue mentioning @iyowei to ask for a private channel, and leave out the details until one is arranged.

A useful report includes:

- what the issue is, and how it could be exploited;
- the affected package and version, or the commit hash when running from a clone;
- the runtime and its version (bun or node), and the operating system;
- the exact command or API call used, and any active configuration;
- a minimal reproduction, if possible.

The report stays private between the reporter and the maintainers until a fix is released. To be credited when the fix ships, say so in the report.

## What to expect

The project is maintained by one person; responses are best effort, and security reports are handled through the advisory thread. Please allow time for a fix before disclosing anything publicly.

## Scope

Runtime dependency and network posture varies by package:

- `@iyowei/sweep`, `@iyowei/sweep-cli`, `@iyowei/codd`, `@iyowei/codd-cli`, `@iyowei/redd`, `@iyowei/redd-cli`, `@iyowei/fan`, `@iyowei/fan-cli`, `@iyowei/wake`, `@iyowei/wake-cli`, `@iyowei/doze`, and `@iyowei/doze-cli` carry no third-party runtime dependencies. On normal execution paths, `sweep`, `codd`, `redd`, and `fan` make no network calls (external network access occurs only when a user explicitly invokes `<cli> update` to check or upgrade via the configured registry / package manager). By design, `wake` (`@iyowei/wake` / `@iyowei/wake-cli`) performs network operations on its core run path: sending UDP Wake-on-LAN magic packets, running TCP readiness probes, and invoking non-interactive `BatchMode=yes` SSH relays (in addition to explicit `wake update`), and `doze` (`@iyowei/doze` / `@iyowei/doze-cli`) invokes non-interactive `BatchMode=yes` SSH sessions and TCP offline-confirmation probes on its core run path (in addition to explicit `doze update`);
- `create-clis` makes no network calls during template rendering and carries `prettier` plus `@trivago/prettier-plugin-sort-imports` as runtime dependencies solely to format newly generated scaffold files (external network access occurs only when dependency installation hooks run at the end unless `--no-install` is passed, or during explicit `create-clis update`);
- `@iyowei/rim` and `@iyowei/rim-cli` carry pinned `lighthouse` and `axe-core` (zero install scripts) so performance and WCAG audits work out of the box without separate global installs; by design, `rim` makes network and local browser requests against the user-specified target URL or local bridge during audits (in addition to explicit `rim update`).

Reports we treat as security issues include, for example:

- **`sweep` (`sweep` / `@iyowei/sweep` / `@iyowei/sweep-cli`)**: removal of anything outside the configured roots, bypassing path validation / preset anchor / symlink / suspected install tree / cross-device guards, silently falling back from failed `trash` to permanent deletion, or forging CLI output so it differs from disk state (trashing or deleting listed and confirmed matched targets is the tool's intended purpose; full safety guarantees and known residual risks are documented in [safety-guardrails.md](packages/sweep/docs/designs/safety-guardrails.md), in Chinese);
- **`codd` (`codd` / `@iyowei/codd`)**: template/shell/YAML/XML injection through manifest inputs, path traversal in generated bundle paths, weakening default loopback binding or generated keyfile/credential permissions, or unsafe Helm upgrade secret clobbering;
- **`redd` (`redd` / `@iyowei/redd` / `@iyowei/redd-cli`)**: template/shell/PowerShell/YAML/XML injection through manifest inputs, path traversal or symlink escape in generated bundle or state paths, leaking plaintext credentials into `.env` / `<stem>.lock.json` / secondary updates, weakening default loopback binding or Redis 8 ACL v2 / `0600` `.env.secrets` permissions, or unsafe Helm upgrade secret clobbering;
- **`fan` (`fan` / `@iyowei/fan` / `@iyowei/fan-cli`)**: privilege escalation or unauthorized control via the root `LaunchDaemon` (`com.iyowei.fan`) or local Unix domain socket (`/Library/Application Support/iyowei-fan/fan.sock`, protocol `v=1`), bypassing mutual `getpeereid` / `root:admin` peer and socket checks, arbitrary SMC key writes or command/path injection outside the strict `ping` / bounded `mutate` allowlist, symlink attacks or unvalidated reads/writes on `/Library/Application Support/iyowei-fan/state.json`, or writing to `AppleSMC` outside verified per-fan min/max speed bounds (full IPC and state security guarantees are documented in [daemon-ipc-and-state-security.md](packages/fan/docs/designs/daemon-ipc-and-state-security.md), in Chinese);
- **`wake` (`wake` / `@iyowei/wake` / `@iyowei/wake-cli`)**: command or SSH option injection across `ssh` (`BatchMode=yes`) relay invocations (such as bypassing parameter allowlists or `shell: false` / `--` argument separation), symlink traversal or unsafe file permissions on `~/.config/wake/config.json` (`0600`), or unintended network mutations / magic-packet transmission during strictly read-only `wake doctor` probes (architecture and security boundaries are documented in [0025-wake-architecture-and-network-boundary.md](packages/wake/docs/adrs/0025-wake-architecture-and-network-boundary.md), in Chinese);
- **`doze` (`doze` / `@iyowei/doze` / `@iyowei/doze-cli`)**: command or SSH option injection across `ssh` (`BatchMode=yes`, `ControlMaster=no`, `ControlPath=none`, `shell: false`, `--`) remote sleep invocations (such as bypassing `validateSafeSshTarget` or static `-EncodedCommand` / closed-enum POSIX payloads), symlink traversal or unsafe file permissions on `~/.config/doze/config.json` (`0600`), or unintended host sleep / state mutation during strictly read-only `doze doctor` or `--dry-run` invocations (architecture and security boundaries are documented in [0037-doze-cross-os-sleep-and-ssh-boundary.md](packages/doze/docs/adrs/0037-doze-cross-os-sleep-and-ssh-boundary.md), in Chinese);
- **`rim` (`rim` / `@iyowei/rim` / `@iyowei/rim-cli`)**: bypassing SSRF DNS IP pinning or manual redirect validation to reach loopback, private, or cloud metadata addresses from a public target, running load probes against non-loopback hosts without explicit `--allow-load` or beyond hardcoded concurrency/duration/request caps, command or environment injection across local bridges or optional external tool adapters, symlink traversal in `~/.cache/rim/`, XSS in `--html` reports, or ANSI/C1 terminal escape injection from untrusted remote responses (architecture and security guardrails are documented in [rim-architecture.md](packages/rim/docs/designs/rim-architecture.md) and [0035-five-probe-unified-model-and-ssrf-pinning.md](packages/rim/docs/adrs/0035-five-probe-unified-model-and-ssrf-pinning.md), in Chinese);
- **`create-clis`**: overwriting existing non-empty directories without refusal, path traversal during template rendering, or leaking host secrets/files into generated repositories;
- **Distribution & release chain**: launcher PATH / cwd config (`bunfig.toml` / `.env`) hijacking, published artifacts that fail or bypass SHA-256 self-verification, or compromise of the release chain.

# `@iyowei/db-state`

Internal zero-dependency shared library (`private: true`, `clisRole: "shared-lib"`) providing the non-sensitive state and credential safety foundation shared by `@iyowei/codd`, `@iyowei/codd-cli`, `@iyowei/redd`, and `@iyowei/redd-cli`.

## Modules

- `fs-guard`: Ancestor symlink guard, uncollapsed cross-platform path joining, atomic LF file writes (`0644` / `0600`), exclusive hard-link file locks with stale `.reclaim` recovery, and bounded manifest file reads.
- `sensitive-guard`: Physical red-line assertion (`assertNoSensitiveKeys`) blocking any secret key or credential literal from landing in lock or index files, plus `detectManifestPlaintextSecrets` for manifest security warnings.
- `lock-file`: Schema v2 non-sensitive companion lock (`<stem>.lock.json`) and `--global-only` lock persistence, canonical JSON formatting, and application diff calculation.
- `global-index`: XDG / Windows state directory resolution, exclusive `index.json` read/upsert, `ls` status inspection, and cross-instance + cross-tool host/port conflict detection.
- `naming`: Service-first default manifest naming (`mongodb-<name>.json` / `redis-<name>.json`) with prefix deduplication, zero-arg manifest discovery, and 4-tier conflict filename derivation.
- `ephemeral-creds`: One-time terminal credential card formatting and `--json` `ephemeralCredentials` payload builders.
- `ssh-config`: Offline `~/.ssh/config` `Host`/`Include` user lookup and target-host default `backupDir` derivation (`resolveSshConfigUser`, `resolveTargetRemoteUser`, `formatDefaultBackupDir`).
- `dist-secrets`: Safe preservation of existing regular `.env.secrets` / `create-secret.sh` files across pure non-sensitive secondary updates and actionable warning builders (`resolvePreserveDistSecretFiles`, `preserveRegularDistSecrets`, `detectLeftoverDistSecrets`).

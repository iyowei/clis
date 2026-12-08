/**
 * `codd migrate --to <manifest.json>` 运行期只读凭据加载器 (内部模块, 绝不落盘):
 * 支持纯文本解析 `.env.secrets`、本机/SSH 只读 `.env.secrets` 及 `kubectl get secret`。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

import { resolveAbsoluteBinary, resolveSshBinary } from './migrate-exec.ts';
import type { DbMapping, ResolvedCoddTargetApp } from './migrate-types.ts';
import type { DeployManifest, ParsedSshTarget } from './types.ts';

export interface RuntimeSecretBag {
  rootPassword?: string;
  primaryAppPassword?: string;
  extraAppPasswords: Record<string, string>;
}

export const parseExtraAppsString = (raw: string): Record<string, string> => {
  const map: Record<string, string> = {};
  for (const item of raw.split(',')) {
    const trimmed = item.trim();
    if (!trimmed) continue;
    const parts = trimmed.split(':');
    if (parts.length !== 3) continue;
    const [db, , pwd] = parts as [string, string, string];
    if (db && pwd) map[db] = pwd;
  }
  return map;
};

/** 纯文本解析 `.env.secrets` (零 shell 执行), 提取 root / 主库 / 附加库密码 */
export const parseEnvSecretsText = (raw: string): RuntimeSecretBag => {
  const kv: Record<string, string> = {};
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const eq = trimmed.indexOf('=');
    if (eq <= 0) continue;
    const key = trimmed.slice(0, eq).trim();
    let val = trimmed.slice(eq + 1).trim();
    if (
      (val.startsWith('"') && val.endsWith('"')) ||
      (val.startsWith("'") && val.endsWith("'"))
    ) {
      val = val.slice(1, -1);
    }
    kv[key] = val;
  }
  return {
    ...(kv.MONGO_INITDB_ROOT_PASSWORD
      ? { rootPassword: kv.MONGO_INITDB_ROOT_PASSWORD }
      : {}),
    ...(kv.MONGO_APP_PASSWORD
      ? { primaryAppPassword: kv.MONGO_APP_PASSWORD }
      : {}),
    extraAppPasswords: kv.MONGO_EXTRA_APPS
      ? parseExtraAppsString(kv.MONGO_EXTRA_APPS)
      : {},
  };
};

const expandLocalTilde = (p: string): string => {
  if (!p.startsWith('~/')) return p;
  const home =
    process.env.HOME?.trim() || process.env.USERPROFILE?.trim() || homedir();
  return join(home, p.slice(2));
};

export const readLocalPodmanSecrets = (stackDir: string): string | null => {
  try {
    const absSecrets = join(expandLocalTilde(stackDir), '.env.secrets');
    if (!existsSync(absSecrets)) return null;
    return readFileSync(absSecrets, 'utf8');
  } catch {
    return null;
  }
};

export const readRemotePodmanSecretsViaSsh = (
  sshTarget: ParsedSshTarget,
  stackDir: string,
): string | null => {
  const sshBin = resolveSshBinary();
  if (!sshBin) return null;
  const args: string[] = ['-o', 'BatchMode=yes', '-o', 'ConnectTimeout=8'];
  if (sshTarget.port && sshTarget.port !== 22) {
    args.push('-p', String(sshTarget.port));
  }
  if (sshTarget.identityFile) {
    args.push('-i', sshTarget.identityFile);
  }
  const cleanDir = stackDir.replace(/\/+$/, '');
  const remoteFile = cleanDir.startsWith('~/')
    ? `~/'${cleanDir.slice(2).replaceAll("'", "'\\''")}/.env.secrets'`
    : `'${cleanDir.replaceAll("'", "'\\''")}/.env.secrets'`;
  args.push(sshTarget.target, `cat ${remoteFile}`);
  const res = spawnSync(sshBin, args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 15_000,
  });
  return res.status === 0 && res.stdout ? res.stdout : null;
};

export const readK8sSecretViaKubectl = (
  namespace: string,
  secretName: string,
): Record<string, string> | null => {
  const kubectlBin = resolveAbsoluteBinary('kubectl', [
    '/opt/homebrew/bin/kubectl',
    '/usr/local/bin/kubectl',
    '/usr/bin/kubectl',
  ]);
  if (!kubectlBin) return null;
  const res = spawnSync(
    kubectlBin,
    ['-n', namespace, 'get', 'secret', secretName, '-o', 'json'],
    {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 15_000,
    },
  );
  if (res.status !== 0 || !res.stdout) return null;
  try {
    const parsed = JSON.parse(res.stdout) as { data?: Record<string, string> };
    if (!parsed.data || typeof parsed.data !== 'object') return null;
    const decoded: Record<string, string> = {};
    for (const [k, v] of Object.entries(parsed.data)) {
      if (typeof v === 'string') {
        decoded[k] = Buffer.from(v, 'base64').toString('utf8');
      }
    }
    return decoded;
  } catch {
    return null;
  }
};

export const mergeRuntimeAppPasswords = (opts: {
  manifest: DeployManifest;
  primaryAppDb: string;
  mappings: readonly DbMapping[];
  bag: RuntimeSecretBag;
  explicitAppPasswords?: Readonly<Record<string, string>>;
  envAppPassword?: string;
}): Record<string, ResolvedCoddTargetApp> => {
  const {
    manifest,
    primaryAppDb,
    mappings,
    bag,
    explicitAppPasswords,
    envAppPassword,
  } = opts;
  const singleTargetDb = mappings.length === 1 ? mappings[0]!.toDb : undefined;
  const apps: Record<string, ResolvedCoddTargetApp> = {};
  for (const app of manifest.apps) {
    const fromExplicit = explicitAppPasswords?.[app.db];
    const fromEnvSingle =
      envAppPassword && singleTargetDb === app.db ? envAppPassword : undefined;
    const fromSecrets =
      app.db === primaryAppDb
        ? bag.primaryAppPassword
        : bag.extraAppPasswords[app.db];
    const password =
      fromExplicit || fromEnvSingle || fromSecrets || app.password || undefined;
    apps[app.db] = {
      db: app.db,
      user: app.user,
      ...(password ? { password } : {}),
    };
  }
  return apps;
};

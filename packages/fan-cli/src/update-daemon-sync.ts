/**
 * `fan update` 完成后自动同步已安装的 macOS `LaunchDaemon` (`com.iyowei.fan`):
 * - 仅在 macOS、升级非只读 (`--check`/`-h`/`--help`) 且系统已安装守护时触发;
 * - 优先拉起刚安装完成的新版本 `fan persist sync --json`, 经 `ensurePersistDaemon()` 按原生辅助程序 `fan-helper` 与 plist 摘要比对:
 *   未变化时零 `sudo` 静默跳过, 守护资产有更新时自动重载并输出单行确认; 同步异常时不破坏已成功的 `fan update` 退出码。
 */
import { spawnSync } from 'node:child_process';
import { accessSync, constants, existsSync, statSync } from 'node:fs';
import { basename, delimiter, dirname, isAbsolute, join } from 'node:path';

import { type Locale, t } from '@iyowei/cli-i18n';
import {
  type SelfUninstallRunOptions,
  type SelfUpdateRunOptions,
  type UninstallKeepFlagSpec,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
import type { PersistDaemonStatus, PersistDaemonSyncResult } from '@iyowei/fan';

import { getPersistTitle } from './cli-helpers.ts';
import { GITHUB_URL } from './help-catalog.ts';
import { hintNoteLine, okNoteLine, warnNoteLine } from './render-primitives.ts';
import { renderPersistStatus } from './render.ts';

export interface PostUpdateDaemonSyncOutcome {
  attempted: boolean;
  ok: boolean;
  action?: PersistDaemonSyncResult['action'];
  warning?: string;
}

export interface PostUpdateDaemonSyncInput {
  exitCode: number;
  updateArgs: readonly string[];
  jsonMode: boolean;
  hostPlatform: NodeJS.Platform;
  env: Record<string, string | undefined>;
  stdoutColor: boolean;
  locale: Locale;
  out: (line: string) => void;
  getStatus: () => PersistDaemonStatus;
  ensureInProcess: () => PersistDaemonSyncResult;
  preferInProcess: boolean;
  customSync?: () => PersistDaemonSyncResult;
  spawnSyncFn?: typeof spawnSync;
  stdinIsTTY?: boolean;
}

export function isReadOnlyUpdateArgs(args: readonly string[]): boolean {
  for (const arg of args) {
    if (arg === '--') break;
    if (arg === '--check' || arg === '-h' || arg === '--help') return true;
  }
  return false;
}

function isLocalNodeModulesBin(dir: string): boolean {
  return /(?:^|[\\/])node_modules[\\/]\.bin$/i.test(dir.replace(/[\\/]+$/, ''));
}

function isUsableFanBin(candidate: string): boolean {
  if (!isAbsolute(candidate) || isLocalNodeModulesBin(dirname(candidate))) {
    return false;
  }
  try {
    if (!existsSync(candidate) || !statSync(candidate).isFile()) return false;
    if (process.platform !== 'win32') accessSync(candidate, constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

export function resolveInstalledFanBin(
  env: Record<string, string | undefined>,
  entryHint?: string,
): string | null {
  const hint = entryHint?.trim();
  if (hint !== undefined && hint !== '' && isAbsolute(hint)) {
    const base = basename(hint);
    if (base === 'fan' && isUsableFanBin(hint)) return hint;
    if (base === 'fan.mjs') {
      const sibling = join(dirname(hint), 'fan');
      if (isUsableFanBin(sibling)) return sibling;
    }
    const cellarMatch = hint.match(
      /^(.+)\/Cellar\/[^/]+\/[^/]+\/libexec\/bin\/fan\.mjs$/,
    );
    const brewBin =
      cellarMatch !== null ? join(cellarMatch[1]!, 'bin', 'fan') : '';
    if (brewBin !== '' && isUsableFanBin(brewBin)) return brewBin;
  }
  const pathVal = env.PATH ?? '';
  for (const rawDir of pathVal.split(delimiter)) {
    const dir = rawDir.trim();
    if (dir === '' || !isAbsolute(dir) || isLocalNodeModulesBin(dir)) continue;
    const candidate = join(dir, 'fan');
    if (isUsableFanBin(candidate)) return candidate;
  }
  return null;
}

function invokeFreshBinarySync(
  env: Record<string, string | undefined>,
  entryHint?: string,
  options: { nonInteractive?: boolean; spawnSyncFn?: typeof spawnSync } = {},
): { ok: true; action: PersistDaemonSyncResult['action'] } | { ok: false } {
  const fanBin = resolveInstalledFanBin(env, entryHint);
  if (fanBin === null) return { ok: false };
  const runner = options.spawnSyncFn ?? spawnSync;
  // 仅当交互式 `fan update` 触发同步时显式透传提权豁免, 保持其余 `--json` 路径严格 `sudo -n`
  const childEnv: Record<string, string | undefined> = { ...env };
  if (options.nonInteractive) {
    delete childEnv.FAN_ALLOW_INTERACTIVE_ELEVATION;
  } else {
    childEnv.FAN_ALLOW_INTERACTIVE_ELEVATION = '1';
  }
  const res = runner(fanBin, ['persist', 'sync', '--json'], {
    encoding: 'utf8',
    stdio: [options.nonInteractive ? 'ignore' : 'inherit', 'pipe', 'pipe'],
    timeout: 60_000,
    env: childEnv as NodeJS.ProcessEnv,
  });
  if (res.error !== undefined || res.status !== 0) return { ok: false };
  try {
    const parsed = JSON.parse((res.stdout ?? '').trim()) as {
      action?: unknown;
    };
    if (
      parsed.action === 'installed' ||
      parsed.action === 'updated' ||
      parsed.action === 'unchanged'
    ) {
      return { ok: true, action: parsed.action };
    }
  } catch {
    // ignore malformed output
  }
  return { ok: false };
}

/** 升级成功后按需自动同步后台守护进程 (零噪声、非致命、永不覆盖已成功的升级退出码) */
export function syncInstalledDaemonAfterUpdate(
  input: PostUpdateDaemonSyncInput,
): PostUpdateDaemonSyncOutcome {
  if (
    input.exitCode !== 0 ||
    input.hostPlatform !== 'darwin' ||
    isReadOnlyUpdateArgs(input.updateArgs)
  ) {
    return { attempted: false, ok: true };
  }

  let installed = false;
  try {
    installed = input.getStatus().installed;
  } catch {
    return { attempted: false, ok: true };
  }
  if (!installed) return { attempted: false, ok: true };

  let outcome:
    { ok: true; action: PersistDaemonSyncResult['action'] } | { ok: false };
  try {
    if (input.customSync !== undefined) {
      outcome = { ok: true, action: input.customSync().action };
    } else if (input.preferInProcess) {
      outcome = { ok: true, action: input.ensureInProcess().action };
    } else {
      // 绝不盲信外层继承的 env.CLIS_ENTRY_ARGV1 执行二进制, 仅使用内核传入的 process.argv[1] 与安全 PATH
      const entryHint = process.argv[1];
      const stdinIsTTY = input.stdinIsTTY ?? Boolean(process.stdin.isTTY);
      outcome = invokeFreshBinarySync(input.env, entryHint, {
        nonInteractive: input.jsonMode || !stdinIsTTY,
        spawnSyncFn: input.spawnSyncFn,
      });
    }
  } catch {
    outcome = { ok: false };
  }

  const syncFailedWarning = t(
    input.locale,
    '已安装后台守护 (com.iyowei.fan) 暂未完成同步, 请运行 fan persist sync 对齐',
    "Installed background daemon (com.iyowei.fan) could not sync non-interactively; run 'fan persist sync' to align",
  );

  if (input.jsonMode) {
    return outcome.ok
      ? { attempted: true, ok: true, action: outcome.action }
      : { attempted: true, ok: false, warning: syncFailedWarning };
  }

  if (!outcome.ok) {
    input.out(
      [
        warnNoteLine(
          t(
            input.locale,
            '已安装后台守护 (com.iyowei.fan) 暂未完成同步',
            'Installed background daemon (com.iyowei.fan) could not sync now',
          ),
          input.stdoutColor,
        ),
        hintNoteLine(
          t(
            input.locale,
            '下次调速写入或运行 fan persist sync 将自动对齐',
            "Next write or 'fan persist sync' will align it automatically",
          ),
          input.stdoutColor,
        ),
      ].join('\n'),
    );
    return { attempted: true, ok: false, warning: syncFailedWarning };
  }

  if (outcome.action === 'updated' || outcome.action === 'installed') {
    input.out(
      okNoteLine(
        t(
          input.locale,
          '已自动同步后台守护进程 (com.iyowei.fan)',
          'Synced background daemon (com.iyowei.fan)',
        ),
        input.stdoutColor,
      ),
    );
  }
  return { attempted: true, ok: true, action: outcome.action };
}

function mergeDaemonSyncIntoJson(
  capturedLines: readonly string[],
  syncOutcome: PostUpdateDaemonSyncOutcome,
): string[] {
  if (!syncOutcome.attempted || capturedLines.length === 0) {
    return [...capturedLines];
  }
  const joined = capturedLines.join('\n').trim();
  try {
    const parsed: unknown = JSON.parse(joined);
    if (
      parsed !== null &&
      typeof parsed === 'object' &&
      !Array.isArray(parsed)
    ) {
      const merged: Record<string, unknown> = {
        ...(parsed as Record<string, unknown>),
        daemonSync: {
          attempted: syncOutcome.attempted,
          ok: syncOutcome.ok,
          ...(syncOutcome.action !== undefined
            ? { action: syncOutcome.action }
            : {}),
          ...(syncOutcome.warning !== undefined
            ? { warning: syncOutcome.warning }
            : {}),
        },
      };
      return [JSON.stringify(merged, null, 2)];
    }
  } catch {
    // 非单个 JSON 对象时保持原样输出
  }
  return [...capturedLines];
}

/** 统一编排 `fan update` 与升级后的后台守护按需同步 */
export async function handleUpdateSubcommand(input: {
  updateArgs: readonly string[];
  jsonMode: boolean;
  entryMetaUrl: string;
  hostPlatform: NodeJS.Platform;
  env: Record<string, string | undefined>;
  homedir?: string;
  stdoutColor: boolean;
  stderrColor: boolean;
  locale: Locale;
  hasCustomIo: boolean;
  out: (line: string) => void;
  err: (line: string) => void;
  runSelfUpdateFn?: (options: SelfUpdateRunOptions) => Promise<number>;
  getStatus: () => PersistDaemonStatus;
  ensureInProcess: () => PersistDaemonSyncResult;
  preferInProcess: boolean;
  customSync?: () => PersistDaemonSyncResult;
  spawnSyncFn?: typeof spawnSync;
  stdinIsTTY?: boolean;
}): Promise<number> {
  const selfUpdater = input.runSelfUpdateFn ?? runSelfUpdate;
  const capturedOut: string[] = [];
  const shouldCaptureJson = input.jsonMode;
  let updaterIo:
    { out: (line: string) => void; err: (line: string) => void } | undefined;
  if (shouldCaptureJson) {
    updaterIo = {
      out: (line: string) => capturedOut.push(line),
      err: input.hasCustomIo
        ? input.err
        : (line: string) => {
            process.stderr.write(`${line}\n`);
          },
    };
  } else if (input.hasCustomIo) {
    updaterIo = { out: input.out, err: input.err };
  }

  const code = await selfUpdater({
    binName: 'fan',
    toolName: 'fan',
    docsUrl: GITHUB_URL,
    locale: input.locale,
    entryMetaUrl: input.entryMetaUrl,
    argv: input.updateArgs,
    json: input.jsonMode,
    ...(updaterIo !== undefined ? { io: updaterIo } : {}),
    color: { stdout: input.stdoutColor, stderr: input.stderrColor },
    deps: {
      env: input.env as NodeJS.ProcessEnv,
      homeDir: input.homedir,
      platform: input.hostPlatform,
    },
  });
  const syncOutcome = syncInstalledDaemonAfterUpdate({
    exitCode: code,
    updateArgs: input.updateArgs,
    jsonMode: input.jsonMode,
    hostPlatform: input.hostPlatform,
    env: input.env,
    stdoutColor: input.stdoutColor,
    locale: input.locale,
    out: input.out,
    getStatus: input.getStatus,
    ensureInProcess: input.ensureInProcess,
    preferInProcess: input.preferInProcess,
    customSync: input.customSync,
    spawnSyncFn: input.spawnSyncFn,
    stdinIsTTY: input.stdinIsTTY,
  });
  if (shouldCaptureJson) {
    for (const line of mergeDaemonSyncIntoJson(capturedOut, syncOutcome)) {
      input.out(line);
    }
  }
  return code;
}

const FAN_KEEP_DAEMON_FLAG: UninstallKeepFlagSpec = {
  key: 'daemon',
  flag: '--keep-daemon',
  descZh: '保留后台守护与状态 (换装渠道免 sudo)',
  descEn: 'Keep background daemon and state',
};

/** 统一编排 `fan uninstall` (默认彻底卸载本体 + 后台守护/状态 + 配置目录, 支持 --keep-daemon / --keep-config) */
export async function handleUninstallSubcommand(input: {
  uninstallArgs: readonly string[];
  jsonMode: boolean;
  entryMetaUrl: string;
  hostPlatform: NodeJS.Platform;
  env: Record<string, string | undefined>;
  homedir?: string;
  stdoutColor: boolean;
  stderrColor: boolean;
  locale: Locale;
  hasCustomIo: boolean;
  out: (line: string) => void;
  err: (line: string) => void;
  runSelfUninstallFn?: (options: SelfUninstallRunOptions) => Promise<number>;
  getStatus: () => PersistDaemonStatus;
  uninstallDaemon: (p: boolean, l?: Locale) => PersistDaemonStatus;
}): Promise<number> {
  const selfUninstaller = input.runSelfUninstallFn ?? runSelfUninstall;
  return await selfUninstaller({
    binName: 'fan',
    toolName: 'fan',
    docsUrl: GITHUB_URL,
    locale: input.locale,
    entryMetaUrl: input.entryMetaUrl,
    argv: input.uninstallArgs,
    json: input.jsonMode,
    ...(input.hasCustomIo ? { io: { out: input.out, err: input.err } } : {}),
    color: { stdout: input.stdoutColor, stderr: input.stderrColor },
    hooks: {
      keepFlags: [FAN_KEEP_DAEMON_FLAG],
      defaultSummaryZh: '默认卸载本体、后台守护与持久化状态及配置目录',
      defaultSummaryEn: 'Removes CLI, LaunchDaemon, state, and tool config dir',
      inspect: ({ keptFlags, keepConfig, locale }) => {
        if (input.hostPlatform !== 'darwin' || keptFlags.has('daemon')) {
          return [];
        }
        const status = input.getStatus();
        if (!status.installed && !status.running) return [];
        const paths = keepConfig
          ? [status.plistPath, status.daemonScriptPath]
          : [status.plistPath, status.daemonScriptPath, status.statePath];
        const label = keepConfig
          ? t(
              locale,
              '后台守护 (com.iyowei.fan, 停止并恢复系统自动风扇)',
              'LaunchDaemon (com.iyowei.fan, unload & restore auto fan)',
            )
          : t(
              locale,
              '后台守护与持久化状态 (com.iyowei.fan, 恢复系统自动风扇)',
              'LaunchDaemon & saved state (com.iyowei.fan, restore auto fan)',
            );
        return [{ id: 'launch-daemon', label, paths, requiresElevation: true }];
      },
      cleanup: ({ keptFlags, keepConfig, locale }) => {
        if (input.hostPlatform !== 'darwin' || keptFlags.has('daemon')) {
          return { removed: [] };
        }
        const status = input.getStatus();
        if (!status.installed && !status.running) return { removed: [] };
        input.uninstallDaemon(!keepConfig, locale);
        return {
          removed: [
            keepConfig
              ? t(
                  locale,
                  '已卸载后台守护 (com.iyowei.fan) 并恢复系统自动风扇',
                  'Unloaded LaunchDaemon (com.iyowei.fan) and restored auto fan',
                )
              : t(
                  locale,
                  '已彻底卸载后台守护、清理状态文件并恢复系统自动风扇',
                  'Removed LaunchDaemon, state files, and restored auto fan',
                ),
          ],
        };
      },
    },
    deps: {
      env: input.env as NodeJS.ProcessEnv,
      homeDir: input.homedir,
      platform: input.hostPlatform,
    },
  });
}

/** 统一编排 `fan persist [status|install|sync|uninstall]` 动作 */
export function handlePersistSubcommand(ctx: {
  action: 'status' | 'install' | 'sync' | 'uninstall';
  getStatus: () => PersistDaemonStatus;
  install: () => PersistDaemonStatus;
  uninstall: () => PersistDaemonStatus;
  ensure: () => PersistDaemonSyncResult;
  json: boolean;
  stdoutColor: boolean;
  locale: Locale;
  out: (line: string) => void;
}): number {
  const { action, json, stdoutColor, locale, out } = ctx;
  if (action === 'sync') {
    const synced = ctx.ensure();
    out(
      json
        ? JSON.stringify({ ...synced.status, action: synced.action }, null, 2)
        : renderPersistStatus(synced.status, {
            color: stdoutColor,
            json: false,
            title: getPersistTitle('sync', locale),
            locale,
          }),
    );
    return 0;
  }
  let daemonStatus: PersistDaemonStatus;
  if (action === 'install') daemonStatus = ctx.install();
  else if (action === 'uninstall') daemonStatus = ctx.uninstall();
  else daemonStatus = ctx.getStatus();
  out(
    renderPersistStatus(daemonStatus, {
      color: stdoutColor,
      json,
      title: getPersistTitle(action, locale),
      locale,
    }),
  );
  return 0;
}

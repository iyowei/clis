/**
 * `@iyowei/wake-cli` 配置向导 (`wake init`):
 * 支持两种等价路径:
 * 1. 非交互参数模式 (`--name <alias> --mac <mac> [...]`): 确定性写入 `config.json`, 便于脚本自动化与测试;
 * 2. 交互式 TTY 向导: 自动探测本机 ARP 邻接表给出可选主机/MAC, 经统一 `?` 提示与覆盖确认后原子落盘,
 *    Ctrl+C / Ctrl+D 平滑收敛取消 (零异常栈外泄)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import {
  type ArpNeighborEntry,
  type WakeTargetConfig,
  discoverArpNeighbors,
  normalizeMacList,
  resolveWakeConfigPath,
  tryLoadWakeConfig,
  upsertWakeTarget,
  validateSafeHost,
  validateSafeRelay,
  validateTargetName,
} from '@iyowei/wake';

import type { CliOptions } from './args.ts';
import { type WakeInitIO, createWakeReadlineIO } from './init-io.ts';
import {
  neutralLine,
  paint,
  renderHeader,
  sanitizeOutputLine,
  statusErrorLine,
  statusWarnLine,
} from './render-primitives.ts';
import { localizeWakeError } from './render.ts';

export { type WakeInitIO, createWakeReadlineIO } from './init-io.ts';

function splitCsv(raw: string): string[] {
  return raw
    .split(',')
    .map((s) => s.trim())
    .filter((s) => s !== '');
}

type PromptOutcome =
  | {
      kind: 'collected';
      targetName: string;
      target: WakeTargetConfig;
      setDefault: boolean;
      overwrite: boolean;
    }
  | { kind: 'cancelled' }
  | { kind: 'declined' };

async function prefillFromArp(options: {
  io: WakeInitIO;
  cli: CliOptions;
  locale: Locale;
  neighbors: readonly ArpNeighborEntry[];
}): Promise<boolean> {
  const { io, cli, locale, neighbors } = options;
  if (neighbors.length === 0) return true;

  io.print(
    neutralLine(
      t(
        locale,
        '发现近期局域网 ARP 主机 (可直接输入编号自动带入)',
        'Discovered local ARP neighbors (enter index to prefill)',
      ),
      io.color,
    ),
  );
  const preview = neighbors.slice(0, 8);
  for (let i = 0; i < preview.length; i += 1) {
    const n = preview[i]!;
    io.print(
      `    [${String(i + 1)}] ${n.ip}  ${n.mac}${n.iface ? ` (${sanitizeOutputLine(n.iface)})` : ''}`,
    );
  }
  io.print('');
  const pick = await io.ask(
    t(locale, '选择编号', 'Pick neighbor number'),
    t(locale, '回车跳过', 'Enter to skip'),
  );
  if (pick === null) return false;
  const idx = Number(pick.trim());
  if (Number.isInteger(idx) && idx >= 1 && idx <= preview.length) {
    const chosen = preview[idx - 1]!;
    if (cli.macs.length === 0) cli.macs.push(chosen.mac);
    if (cli.host === undefined) cli.host = chosen.ip;
  }
  return true;
}

async function promptValidTargetName(
  io: WakeInitIO,
  cli: CliOptions,
  locale: Locale,
): Promise<string | null> {
  const seeded = cli.name ?? cli.target;
  if (seeded !== undefined) return validateTargetName(seeded, locale);

  for (;;) {
    const raw = await io.ask(
      t(locale, '目标别名', 'Target alias'),
      t(locale, '默认: workstation', 'default: workstation'),
    );
    if (raw === null) return null;
    try {
      return validateTargetName(raw.trim() || 'workstation', locale);
    } catch (error) {
      io.print(statusErrorLine(localizeWakeError(error, locale), io.color));
    }
  }
}

async function promptValidMacs(
  io: WakeInitIO,
  cli: CliOptions,
  locale: Locale,
): Promise<string[] | null> {
  const macDefault = cli.macs.join(', ');
  const hint =
    macDefault !== ''
      ? `${t(locale, '默认: ', 'default: ')}${macDefault}`
      : t(locale, '支持多块网卡, 逗号分隔', 'comma-separated');

  for (;;) {
    const answer = await io.ask(t(locale, 'MAC 地址', 'MAC address(es)'), hint);
    if (answer === null) return null;
    const rawList = answer.trim() !== '' ? splitCsv(answer) : cli.macs;
    if (rawList.length === 0) {
      io.print(
        statusErrorLine(
          t(
            locale,
            'MAC 地址必填, 请输入至少一个有效 MAC',
            'MAC address is required; enter at least one valid MAC',
          ),
          io.color,
        ),
      );
      continue;
    }
    try {
      return normalizeMacList(rawList, locale);
    } catch (error) {
      io.print(statusErrorLine(localizeWakeError(error, locale), io.color));
    }
  }
}

async function promptOptionalHost(
  io: WakeInitIO,
  cli: CliOptions,
  locale: Locale,
): Promise<string | undefined | null> {
  const hostDefault = cli.host ?? '';
  const hint =
    hostDefault !== ''
      ? `${t(locale, '默认: ', 'default: ')}${hostDefault}`
      : t(locale, '可选, 用于就绪检测', 'optional, for readiness check');

  for (;;) {
    const answer = await io.ask(
      t(locale, '目标主机 IP/域名', 'Target host IP/hostname'),
      hint,
    );
    if (answer === null) return null;
    const candidate = answer.trim() !== '' ? answer.trim() : cli.host;
    if (candidate === undefined || candidate === '') return undefined;
    try {
      return validateSafeHost(candidate, locale);
    } catch (error) {
      io.print(statusErrorLine(localizeWakeError(error, locale), io.color));
    }
  }
}

async function promptOptionalRelays(
  io: WakeInitIO,
  cli: CliOptions,
  locale: Locale,
): Promise<string[] | null> {
  const seeded = cli.relays.join(', ');
  const hint =
    seeded !== ''
      ? `${t(locale, '默认: ', 'default: ')}${seeded}`
      : t(locale, '逗号分隔, 可留空', 'comma-separated, optional');

  for (;;) {
    const answer = await io.ask(
      t(locale, 'SSH 跳板机列表', 'SSH jump hosts in order'),
      hint,
    );
    if (answer === null) return null;
    const rawRelays = answer.trim() !== '' ? splitCsv(answer) : [...cli.relays];
    try {
      return rawRelays.map((relay) => validateSafeRelay(relay, locale));
    } catch (error) {
      io.print(statusErrorLine(localizeWakeError(error, locale), io.color));
    }
  }
}

async function promptInteractiveInit(options: {
  io: WakeInitIO;
  cli: CliOptions;
  configPath: string;
  locale: Locale;
  neighbors: readonly ArpNeighborEntry[];
}): Promise<PromptOutcome> {
  const { io, cli, configPath, locale, neighbors } = options;

  io.print(renderHeader(t(locale, '配置向导', 'Setup Wizard'), io.color));
  io.print('');

  if (!(await prefillFromArp({ io, cli, locale, neighbors }))) {
    return { kind: 'cancelled' };
  }

  const targetName = await promptValidTargetName(io, cli, locale);
  if (targetName === null) return { kind: 'cancelled' };

  const allowOverwrite = cli.force || cli.yes;
  if (!allowOverwrite) {
    const existing = tryLoadWakeConfig(configPath, locale);
    if (
      existing.exists &&
      Object.hasOwn(existing.loaded.config.targets, targetName)
    ) {
      io.print('');
      const confirmed = await io.confirm(
        t(
          locale,
          `目标「${sanitizeOutputLine(targetName)}」已存在, 是否覆盖?`,
          `Target "${sanitizeOutputLine(targetName)}" already exists. Overwrite?`,
        ),
        false,
      );
      if (confirmed === null) return { kind: 'cancelled' };
      if (!confirmed) return { kind: 'declined' };
    }
  }

  const macs = await promptValidMacs(io, cli, locale);
  if (macs === null) return { kind: 'cancelled' };

  const host = await promptOptionalHost(io, cli, locale);
  if (host === null) return { kind: 'cancelled' };

  const relays = await promptOptionalRelays(io, cli, locale);
  if (relays === null) return { kind: 'cancelled' };

  let setDefault = cli.setDefault;
  if (!setDefault) {
    const confirmedDefault = await io.confirm(
      t(locale, '设为默认唤醒目标?', 'Set as defaultTarget?'),
      true,
    );
    if (confirmedDefault === null) return { kind: 'cancelled' };
    setDefault = confirmedDefault;
  }

  return {
    kind: 'collected',
    targetName,
    target: {
      macs,
      ...(host !== undefined ? { host } : {}),
      port: cli.port ?? 22,
      ...(cli.broadcast.length > 0 ? { broadcast: cli.broadcast } : {}),
      ...(relays.length > 0 ? { relays } : {}),
    },
    setDefault,
    overwrite: true,
  };
}

/** 执行 `wake init` 配置新增/更新 */
export async function runInitCommand(options: {
  cli: CliOptions;
  locale: Locale;
  color: boolean;
  stderrColor?: boolean;
  interactive: boolean;
  out: (line: string) => void;
  err: (line: string) => void;
  discoverNeighbors?: () => Promise<ArpNeighborEntry[]>;
  io?: WakeInitIO;
}): Promise<number> {
  const { cli, locale, color, interactive, out, err } = options;
  const promptColor = options.stderrColor ?? color;
  const configPath = resolveWakeConfigPath({ configPath: cli.configPath });

  const resolvedName = cli.name ?? cli.target;
  const nonInteractiveReady = resolvedName !== undefined && cli.macs.length > 0;

  let targetName: string;
  let targetEntry: WakeTargetConfig;
  let setDefault = cli.setDefault;
  let overwrite = cli.force || cli.yes;
  let bannerPrinted = false;

  if (nonInteractiveReady) {
    targetName = validateTargetName(resolvedName, locale);
    targetEntry = {
      macs: normalizeMacList(cli.macs, locale),
      ...(cli.host !== undefined ? { host: cli.host } : {}),
      port: cli.port ?? 22,
      ...(cli.broadcast.length > 0 ? { broadcast: cli.broadcast } : {}),
      ...(cli.relays.length > 0 ? { relays: cli.relays } : {}),
      ...(cli.waitTimeoutMs !== undefined
        ? { waitTimeoutMs: cli.waitTimeoutMs }
        : {}),
    };
  } else if (!interactive || cli.json) {
    const msg = t(
      locale,
      '非交互或 --json 模式下执行 wake init 必须同时提供 --name <target> 与 --mac <mac>',
      'Non-interactive or --json wake init requires --name <target> and --mac <mac>',
    );
    err(
      cli.json
        ? JSON.stringify({
            ok: false,
            error: { code: 'INVALID_ARGUMENT', message: msg },
          })
        : msg,
    );
    return 1;
  } else {
    const neighbors = await (
      options.discoverNeighbors ?? (() => discoverArpNeighbors())
    )();
    const io = options.io ?? createWakeReadlineIO(promptColor, err);
    bannerPrinted = true;
    let outcome: PromptOutcome;
    try {
      outcome = await promptInteractiveInit({
        io,
        cli: { ...cli },
        configPath,
        locale,
        neighbors,
      });
    } finally {
      io.close();
    }
    if (outcome.kind === 'cancelled') {
      io.print('');
      io.print(
        statusWarnLine(
          t(
            locale,
            '已取消, 未保存配置',
            'Cancelled; configuration was not saved',
          ),
          io.color,
        ),
      );
      return 0;
    }
    if (outcome.kind === 'declined') {
      io.print('');
      io.print(
        neutralLine(
          t(locale, '配置未变更', 'Configuration unchanged'),
          io.color,
        ),
      );
      return 0;
    }
    targetName = outcome.targetName;
    targetEntry = outcome.target;
    setDefault = outcome.setDefault;
    overwrite = outcome.overwrite;
  }

  const saved = upsertWakeTarget(configPath, targetName, targetEntry, {
    setDefault,
    overwrite,
    locale,
  });

  if (cli.json) {
    out(
      JSON.stringify(
        {
          configPath,
          savedTarget: targetName,
          defaultTarget: saved.defaultTarget ?? null,
          target: saved.targets[targetName],
        },
        null,
        2,
      ),
    );
    return 0;
  }

  const safeTarget = sanitizeOutputLine(targetName);
  if (bannerPrinted) {
    out('');
    out(
      `  ${paint('✓', '1;32', color)} ${paint(
        t(locale, `已保存目标 ${safeTarget}`, `Saved target ${safeTarget}`),
        '1',
        color,
      )}`,
    );
  } else {
    out(
      renderHeader(
        t(locale, `已保存目标 ${safeTarget}`, `Saved target ${safeTarget}`),
        color,
      ),
    );
  }
  out(
    `  ${paint(t(locale, '配置路径:', 'Config path:'), '2', color)} ${sanitizeOutputLine(configPath)}`,
  );
  out(`  ${paint('MAC:', '2', color)} ${targetEntry.macs.join(', ')}`);
  if (targetEntry.host !== undefined) {
    out(
      `  ${paint(t(locale, '探测端点:', 'Endpoint:'), '2', color)} ${sanitizeOutputLine(targetEntry.host)}:${String(targetEntry.port ?? 22)}`,
    );
  }
  return 0;
}

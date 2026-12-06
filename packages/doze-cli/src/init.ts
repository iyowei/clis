/**
 * `@iyowei/doze-cli` 可选配置向导 (`doze init`):
 * 支持两种等价路径:
 * 1. 非交互参数模式 (`--name <alias> [--ssh <target>] [--os <os>] [...]`): 确定性写入 `config.json`;
 * 2. 交互式 TTY 向导: 经统一 `?` 提示与覆盖确认后原子落盘, Ctrl+C / Ctrl+D 平滑取消零栈外泄。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import {
  type DozeOsPreference,
  type DozeTargetConfig,
  resolveDozeConfigPath,
  tryLoadDozeConfig,
  upsertDozeTarget,
  validateOsPreference,
  validateSafeSshTarget,
  validateTargetName,
} from '@iyowei/doze';

import type { CliOptions } from './args.ts';
import { type DozeInitIO, createDozeReadlineIO } from './init-io.ts';
import { localizeDozeError } from './localize.ts';
import {
  neutralLine,
  paint,
  renderHeader,
  sanitizeOutputLine,
  statusErrorLine,
  statusWarnLine,
} from './render-primitives.ts';

export { type DozeInitIO, createDozeReadlineIO } from './init-io.ts';

type PromptOutcome =
  | {
      kind: 'collected';
      targetName: string;
      target: DozeTargetConfig;
      setDefault: boolean;
      overwrite: boolean;
    }
  | { kind: 'cancelled' }
  | { kind: 'declined' };

async function promptValidTargetName(
  io: DozeInitIO,
  locale: Locale,
): Promise<string | null> {
  for (;;) {
    const raw = await io.ask(
      t(locale, '主机别名', 'Target alias'),
      t(locale, '默认: win', 'default: win'),
    );
    if (raw === null) return null;
    try {
      return validateTargetName(raw.trim() || 'win', locale);
    } catch (error) {
      io.print(statusErrorLine(localizeDozeError(error, locale), io.color));
    }
  }
}

async function promptValidSshTarget(
  io: DozeInitIO,
  cli: CliOptions,
  defaultSsh: string,
  locale: Locale,
): Promise<string | null> {
  const seeded = cli.ssh ?? defaultSsh;
  for (;;) {
    const answer = await io.ask(
      t(
        locale,
        'SSH 目标 (别名或 user@host)',
        'SSH target (alias or user@host)',
      ),
      `${t(locale, '默认: ', 'default: ')}${seeded}`,
    );
    if (answer === null) return null;
    const candidate = answer.trim() !== '' ? answer.trim() : seeded;
    try {
      return validateSafeSshTarget(candidate, locale);
    } catch (error) {
      io.print(statusErrorLine(localizeDozeError(error, locale), io.color));
    }
  }
}

async function promptValidOs(
  io: DozeInitIO,
  cli: CliOptions,
  locale: Locale,
): Promise<DozeOsPreference | null> {
  const seeded = cli.os ?? 'auto';
  for (;;) {
    const answer = await io.ask(
      t(
        locale,
        '远端系统 (auto / windows / linux / macos)',
        'Remote OS (auto / windows / linux / macos)',
      ),
      `${t(locale, '默认: ', 'default: ')}${seeded}`,
    );
    if (answer === null) return null;
    const candidate = answer.trim() !== '' ? answer.trim() : seeded;
    try {
      return validateOsPreference(candidate, locale);
    } catch (error) {
      io.print(statusErrorLine(localizeDozeError(error, locale), io.color));
    }
  }
}

async function promptInteractiveInit(options: {
  io: DozeInitIO;
  cli: CliOptions;
  configPath: string;
  locale: Locale;
}): Promise<PromptOutcome> {
  const { io, cli, configPath, locale } = options;

  io.print(
    renderHeader(t(locale, '可选配置向导', 'Optional Setup Wizard'), io.color),
  );
  io.print('');

  const targetName = await promptValidTargetName(io, locale);
  if (targetName === null) return { kind: 'cancelled' };

  const allowOverwrite = cli.force || cli.yes;
  if (!allowOverwrite) {
    const existing = tryLoadDozeConfig(configPath, locale);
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

  const ssh = await promptValidSshTarget(io, cli, targetName, locale);
  if (ssh === null) return { kind: 'cancelled' };

  const os = await promptValidOs(io, cli, locale);
  if (os === null) return { kind: 'cancelled' };

  let setDefault = cli.setDefault;
  if (!setDefault) {
    const confirmedDefault = await io.confirm(
      t(locale, '设为默认休眠目标?', 'Set as defaultTarget?'),
      true,
    );
    if (confirmedDefault === null) return { kind: 'cancelled' };
    setDefault = confirmedDefault;
  }

  return {
    kind: 'collected',
    targetName,
    target: {
      ssh,
      ...(os !== 'auto' ? { os } : {}),
      ...(cli.host !== undefined ? { host: cli.host } : {}),
      ...(cli.port !== undefined ? { port: cli.port } : {}),
      ...(cli.hibernate ? { hibernate: true } : {}),
      ...(cli.delayMs !== undefined ? { delayMs: cli.delayMs } : {}),
      ...(cli.waitTimeoutMs !== undefined
        ? { waitTimeoutMs: cli.waitTimeoutMs }
        : {}),
      ...(cli.sshTimeoutMs !== undefined
        ? { sshTimeoutMs: cli.sshTimeoutMs }
        : {}),
    },
    setDefault,
    overwrite: true,
  };
}

/** 执行 `doze init` 可选配置新增/更新 */
export async function runInitCommand(options: {
  cli: CliOptions;
  locale: Locale;
  color: boolean;
  stderrColor?: boolean;
  interactive: boolean;
  out: (line: string) => void;
  err: (line: string) => void;
  io?: DozeInitIO;
}): Promise<number> {
  const { cli, locale, color, interactive, out, err } = options;
  const promptColor = options.stderrColor ?? color;
  const configPath = resolveDozeConfigPath({ configPath: cli.configPath });

  const resolvedName = cli.name ?? cli.target;
  const nonInteractiveReady = resolvedName !== undefined;

  let targetName: string;
  let targetEntry: DozeTargetConfig;
  let setDefault = cli.setDefault;
  let overwrite = cli.force || cli.yes;
  let bannerPrinted = false;

  if (nonInteractiveReady) {
    targetName = validateTargetName(resolvedName, locale);
    const ssh = validateSafeSshTarget(cli.ssh ?? targetName, locale);
    targetEntry = {
      ssh,
      ...(cli.os !== undefined && cli.os !== 'auto' ? { os: cli.os } : {}),
      ...(cli.host !== undefined ? { host: cli.host } : {}),
      ...(cli.port !== undefined ? { port: cli.port } : {}),
      ...(cli.hibernate ? { hibernate: true } : {}),
      ...(cli.delayMs !== undefined ? { delayMs: cli.delayMs } : {}),
      ...(cli.waitTimeoutMs !== undefined
        ? { waitTimeoutMs: cli.waitTimeoutMs }
        : {}),
      ...(cli.sshTimeoutMs !== undefined
        ? { sshTimeoutMs: cli.sshTimeoutMs }
        : {}),
    };
  } else if (!interactive || cli.json) {
    const msg = t(
      locale,
      '非交互或 --json 模式下执行 doze init 必须提供 --name <alias>',
      'Non-interactive or --json doze init requires --name <alias>',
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
    const io = options.io ?? createDozeReadlineIO(promptColor, err);
    bannerPrinted = true;
    let outcome: PromptOutcome;
    try {
      outcome = await promptInteractiveInit({
        io,
        cli: { ...cli },
        configPath,
        locale,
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

  const saved = upsertDozeTarget(configPath, targetName, targetEntry, {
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
  out(`  ${paint('SSH:', '2', color)} ${sanitizeOutputLine(targetEntry.ssh)}`);
  if (targetEntry.os !== undefined) {
    out(
      `  ${paint(t(locale, '系统类型:', 'Remote OS:'), '2', color)} ${targetEntry.os}`,
    );
  }
  return 0;
}

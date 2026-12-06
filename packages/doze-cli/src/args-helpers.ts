/**
 * `@iyowei/doze-cli` 控制面子命令早期剥离与子命令标志互斥校验辅助。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';

import type { CliOptions, ParseResult } from './args.ts';

/** 有状态预扫描选项终止符 `--` 之前是否声明 `--json` (与 `stripLangArgs` 值槽语义严格对齐) */
export function detectPreDashJson(
  argv: readonly string[],
  valueFlags: ReadonlySet<string>,
): boolean {
  let expectValue = false;
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
    if (expectValue) {
      expectValue = false;
      if (tok === '--json') return true;
      if (tok === '--' || !tok.startsWith('-')) continue;
    }
    if (tok === '--') break;
    if (tok === '--json') return true;
    if (valueFlags.has(tok)) expectValue = true;
  }
  return false;
}

function peelSubJsonArgs(
  rest: readonly string[],
  leadingJson: boolean,
  valueFlags: ReadonlySet<string>,
): { json: boolean; clean: string[] } {
  let json = leadingJson;
  let afterDash = false;
  let expectValue = false;
  const clean: string[] = [];
  for (let i = 0; i < rest.length; i += 1) {
    const tok = rest[i]!;
    if (afterDash) {
      clean.push(tok);
      continue;
    }
    if (expectValue) {
      expectValue = false;
      if (tok === '--json') {
        json = true;
        clean.push(tok);
        continue;
      }
      if (tok === '--' || !tok.startsWith('-')) {
        clean.push(tok);
        continue;
      }
    }
    if (tok === '--') {
      afterDash = true;
      clean.push(tok);
      continue;
    }
    if (tok === '--json') {
      json = true;
      continue;
    }
    if (valueFlags.has(tok)) expectValue = true;
    clean.push(tok);
  }
  return { json, clean };
}

export function parseEarlyPassthrough(
  argv: readonly string[],
): ParseResult | null {
  let start = 0;
  let leadingJson = false;
  while (start < argv.length && argv[start] === '--json') {
    leadingJson = true;
    start += 1;
  }
  const head = argv[start];
  if (head !== 'update' && head !== 'uninstall' && head !== 'lang') return null;
  const rest = argv.slice(start + 1);
  let valueFlags: ReadonlySet<string>;
  if (head === 'update') {
    valueFlags = new Set([...UPDATE_VALUE_FLAGS, '--lang']);
  } else if (head === 'uninstall') {
    valueFlags = new Set([...UNINSTALL_VALUE_FLAGS, '--lang']);
  } else {
    valueFlags = new Set(['--lang']);
  }
  const { json: hasJson, clean: cleanRest } = peelSubJsonArgs(
    rest,
    leadingJson,
    valueFlags,
  );
  let subArgs: Partial<CliOptions>;
  if (head === 'update') subArgs = { updateArgs: cleanRest };
  else if (head === 'uninstall') subArgs = { uninstallArgs: cleanRest };
  else subArgs = { langArgs: cleanRest };
  return {
    ok: true,
    options: {
      command: head,
      hibernate: false,
      wait: true,
      dryRun: false,
      force: false,
      json: hasJson,
      setDefault: false,
      yes: false,
      help: false,
      version: false,
      ...subArgs,
    },
  };
}

export function validateCommandFlags(
  options: CliOptions,
  locale: Locale,
): string | null {
  if (options.command === 'list') {
    const forbidden =
      options.target !== undefined ||
      options.os !== undefined ||
      options.ssh !== undefined ||
      options.host !== undefined ||
      options.port !== undefined ||
      options.hibernate ||
      options.delayMs !== undefined ||
      !options.wait ||
      options.waitTimeoutMs !== undefined ||
      options.sshTimeoutMs !== undefined ||
      options.dryRun ||
      options.force ||
      options.name !== undefined ||
      options.setDefault ||
      options.yes;
    if (forbidden) {
      return t(
        locale,
        'list 子命令仅接受 --config / --json',
        "'list' only accepts --config and --json",
      );
    }
  }
  if (options.command === 'doctor') {
    const forbidden =
      options.ssh !== undefined ||
      options.hibernate ||
      options.delayMs !== undefined ||
      !options.wait ||
      options.waitTimeoutMs !== undefined ||
      options.dryRun ||
      options.force ||
      options.name !== undefined ||
      options.setDefault ||
      options.yes;
    if (forbidden) {
      return t(
        locale,
        'doctor 子命令仅接受 [target] / --os / --host / --port / --ssh-timeout / --config / --json',
        "'doctor' only accepts [target], --os, --host, --port, --ssh-timeout, --config, and --json",
      );
    }
  }
  if (options.command === 'doze') {
    const initOnly =
      options.name !== undefined ||
      options.ssh !== undefined ||
      options.setDefault ||
      options.yes;
    if (initOnly) {
      return t(
        locale,
        '--name / --ssh / --default 仅用于 doze init, -y / --yes 仅用于 doze init 或 doze uninstall',
        '--name, --ssh, and --default are only valid with `doze init`; -y/--yes only with `doze init` or `doze uninstall`',
      );
    }
  }
  if (options.command === 'init') {
    if (options.dryRun || !options.wait) {
      return t(
        locale,
        'init 子命令不接受 --dry-run 或 --no-wait',
        "'init' does not accept --dry-run or --no-wait",
      );
    }
  }
  return null;
}

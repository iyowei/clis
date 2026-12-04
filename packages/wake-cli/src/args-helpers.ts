/**
 * `@iyowei/wake-cli` 控制面子命令早期剥离与子命令标志互斥校验辅助。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';

import type { CliOptions, ParseResult } from './args.ts';

function peelSubJsonArgs(
  rest: readonly string[],
  leadingJson: boolean,
  valueFlags: ReadonlySet<string>,
): { json: boolean; clean: string[] } {
  const dashIdx = rest.indexOf('--');
  const preDash = dashIdx === -1 ? rest : rest.slice(0, dashIdx);
  const postDash = dashIdx === -1 ? [] : rest.slice(dashIdx);
  let json = leadingJson;
  const cleanPre: string[] = [];
  for (let i = 0; i < preDash.length; i += 1) {
    const tok = preDash[i]!;
    if (tok === '--json') {
      json = true;
      const prevExpectsValue = i > 0 && valueFlags.has(preDash[i - 1]!);
      if (prevExpectsValue) cleanPre.push(tok);
      continue;
    }
    cleanPre.push(tok);
  }
  return { json, clean: [...cleanPre, ...postDash] };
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
      macs: [],
      broadcast: [],
      relays: [],
      wait: true,
      localOnly: false,
      noLocalFallback: false,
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
  if (options.localOnly && options.noLocalFallback) {
    return t(
      locale,
      '--local-only 与 --no-local-fallback 不能同时使用',
      '--local-only cannot be combined with --no-local-fallback',
    );
  }
  if (options.command === 'list') {
    const forbidden =
      options.target !== undefined ||
      options.macs.length > 0 ||
      options.host !== undefined ||
      options.port !== undefined ||
      options.broadcast.length > 0 ||
      options.relays.length > 0 ||
      !options.wait ||
      options.waitTimeoutMs !== undefined ||
      options.localOnly ||
      options.noLocalFallback ||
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
      options.macs.length > 0 ||
      options.host !== undefined ||
      options.port !== undefined ||
      options.broadcast.length > 0 ||
      options.relays.length > 0 ||
      !options.wait ||
      options.waitTimeoutMs !== undefined ||
      options.localOnly ||
      options.noLocalFallback ||
      options.force ||
      options.name !== undefined ||
      options.setDefault ||
      options.yes;
    if (forbidden) {
      return t(
        locale,
        'doctor 子命令仅诊断已保存配置与中继环境, 仅接受 [target] / --config / --json',
        "'doctor' inspects saved config and relays and only accepts [target], --config, and --json",
      );
    }
  }
  return null;
}

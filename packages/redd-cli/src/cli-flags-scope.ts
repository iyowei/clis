/**
 * `redd` 子命令带值旗标作用域解析 (`top` / `update` / `uninstall` / `lang` / 根命令)。
 */
import { scopeValueFlagsForSubcommand } from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';

export const TOP_VALUE_FLAGS: readonly string[] = [
  '-n',
  '--interval',
  '--ssh',
  '--node',
  '--uri',
  '--tab',
  '--lang',
];

export const resolveReddValueFlags = (
  argv: readonly string[],
): ReadonlySet<string> => {
  let i = 0;
  while (i < argv.length) {
    const tok = argv[i]!;
    if (tok === '--json') {
      i += 1;
      continue;
    }
    if (tok === '--lang') {
      const next = argv[i + 1];
      i += next !== undefined && !next.startsWith('-') ? 2 : 1;
      continue;
    }
    if (tok.startsWith('--lang=')) {
      i += 1;
      continue;
    }
    break;
  }
  if (argv[i] === 'top') return new Set(TOP_VALUE_FLAGS);
  return scopeValueFlagsForSubcommand(argv, {
    rootFlags: ['-c', '--config', '-o', '--out'],
    updateFlags: [...UPDATE_VALUE_FLAGS],
    uninstallFlags: [...UNINSTALL_VALUE_FLAGS],
  });
};

export const peelJsonFromSubArgs = (
  args: string[],
  leadingJson: boolean,
  valueFlags: ReadonlySet<string>,
): { json: boolean; clean: string[] } => {
  let json = leadingJson;
  let afterDash = false;
  let expectValue = false;
  const clean: string[] = [];
  for (let i = 0; i < args.length; i += 1) {
    const tok = args[i]!;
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
      if (!tok.startsWith('-')) {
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
};

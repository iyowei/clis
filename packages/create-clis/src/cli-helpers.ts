/**
 * `create-clis` CLI 辅助原语: 前置 `--lang`/`--json` 剥离、`lang`/`update`/`uninstall` 子命令路由、错误本地化与收尾下一步指引。
 */
import {
  type LangPreference,
  type Locale,
  parseLangPreference,
  resolveCliLocale,
  runLangCommand,
  sanitizeCliText,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import {
  UNINSTALL_VALUE_FLAGS,
  UPDATE_VALUE_FLAGS,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';

import { type Tier } from './tier.ts';

export function nextSteps(
  targetDir: string,
  installed: boolean,
  _tier: Tier,
  _projectName: string,
  locale: Locale,
): string {
  const safeDir = sanitizeCliText(targetDir);
  if (locale === 'en') {
    const lines = ['', 'Next steps:', `  cd ${safeDir}`];
    if (!installed) lines.push('  bun install         # install dependencies');
    lines.push('  bun run ci          # verify all checks pass');
    lines.push(
      '  Start reading from docs/README.md to customize your repository.',
    );
    return lines.join('\n');
  }

  const lines = ['', '下一步:', `  cd ${safeDir}`];
  if (!installed) lines.push('  bun install         # 安装依赖');
  lines.push('  bun run ci          # 验证全绿');
  lines.push('  然后从 docs/README.md (文档总索引) 读起, 开始改造。');
  return lines.join('\n');
}

export function localizeGenerateError(
  error: unknown,
  _locale?: Locale,
): string {
  return error instanceof Error ? error.message : String(error);
}

function stripLeadingFlags(
  argv: readonly string[],
  fallbackLocale: Locale,
): { rest: string[]; lang?: LangPreference; json: boolean; error?: string } {
  let i = 0;
  let lang: LangPreference | undefined;
  let json = false;
  const errLocale = (): Locale =>
    lang === 'en' || lang === 'zh' ? lang : fallbackLocale;
  while (i < argv.length) {
    const arg = argv[i]!;
    if (arg === '--json') {
      json = true;
      i += 1;
      continue;
    }
    if (arg === '--lang') {
      const next = argv[i + 1];
      const loc = errLocale();
      if (next === undefined || next.trim() === '' || next.startsWith('-')) {
        return {
          rest: argv.slice(i),
          ...(lang !== undefined ? { lang } : {}),
          json,
          error: t(
            loc,
            '参数 --lang 缺少取值 (可选值: system | en | zh)',
            'Option --lang requires a value (expected: system | en | zh)',
          ),
        };
      }
      const parsed = parseLangPreference(next);
      if (parsed === null) {
        return {
          rest: argv.slice(i),
          ...(lang !== undefined ? { lang } : {}),
          json,
          error: t(
            loc,
            `参数 --lang 不支持 "${next}" (可选值: system | en | zh)`,
            `Invalid --lang value "${next}" (expected: system | en | zh)`,
          ),
        };
      }
      lang = parsed;
      i += 2;
      continue;
    }
    if (arg.startsWith('--lang=')) {
      const raw = arg.slice('--lang='.length);
      const parsed = parseLangPreference(raw);
      if (parsed === null) {
        return {
          rest: argv.slice(i),
          ...(lang !== undefined ? { lang } : {}),
          json,
          error: t(
            errLocale(),
            `参数 --lang 不支持 "${raw}" (可选值: system | en | zh)`,
            `Invalid --lang value "${raw}" (expected: system | en | zh)`,
          ),
        };
      }
      lang = parsed;
      i += 1;
      continue;
    }
    break;
  }
  return { rest: argv.slice(i), json, ...(lang !== undefined ? { lang } : {}) };
}

function peelSubJson(
  args: readonly string[],
  leadingJson: boolean,
  valueFlags: ReadonlySet<string>,
): { json: boolean; clean: string[] } {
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

const CREATE_CLIS_DOCS_URL =
  'https://github.com/iyowei/clis/tree/main/packages/create-clis';

/** 若命中 `lang`、`update` 或 `uninstall` 子命令则执行并返回退出码; 未命中返回 `null` */
export async function tryHandleSubcommand(ctx: {
  argv: readonly string[];
  baseLocale: Locale;
  systemLocale?: Locale;
  entryMetaUrl: string;
  emitErr: (msg: string, code: string, json: boolean) => void;
}): Promise<number | null> {
  const { argv, baseLocale, systemLocale, entryMetaUrl, emitErr } = ctx;
  const leading = stripLeadingFlags(argv, baseLocale);
  if (leading.error !== undefined) return null;

  if (leading.rest[0] === 'lang') {
    const peeled = peelSubJson(
      leading.rest.slice(1),
      leading.json,
      new Set(['--lang']),
    );
    const leadingLocale =
      leading.lang !== undefined
        ? resolveCliLocale({ toolName: 'create-clis', flag: leading.lang })
            .locale
        : baseLocale;
    const stripped = stripLangArgs(peeled.clean, {
      fallbackLocale: leadingLocale,
      systemLocale,
    });
    if (stripped.error !== undefined) {
      emitErr(stripped.error, 'INVALID_ARGUMENT', peeled.json);
      return 1;
    }
    return runLangCommand({
      toolName: 'create-clis',
      binName: 'create-clis',
      docsUrl: CREATE_CLIS_DOCS_URL,
      argv: stripped.argv,
      flag: stripped.lang ?? leading.lang,
      supportsJson: true,
      json: peeled.json,
    });
  }

  if (leading.rest[0] === 'update') {
    const peeled = peelSubJson(
      leading.rest.slice(1),
      leading.json,
      new Set([...UPDATE_VALUE_FLAGS, '--lang']),
    );
    const leadingLocale =
      leading.lang !== undefined
        ? resolveCliLocale({ toolName: 'create-clis', flag: leading.lang })
            .locale
        : undefined;
    try {
      return await runSelfUpdate({
        binName: 'create-clis',
        toolName: 'create-clis',
        docsUrl: CREATE_CLIS_DOCS_URL,
        entryMetaUrl,
        argv: peeled.clean,
        json: peeled.json,
        ...(leadingLocale !== undefined ? { locale: leadingLocale } : {}),
      });
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      emitErr(
        t(
          leadingLocale ?? baseLocale,
          `更新失败: ${message}`,
          `Update failed: ${message}`,
        ),
        'UPDATE_FAILED',
        peeled.json,
      );
      return 1;
    }
  }

  if (leading.rest[0] === 'uninstall') {
    const peeled = peelSubJson(
      leading.rest.slice(1),
      leading.json,
      new Set([...UNINSTALL_VALUE_FLAGS, '--lang']),
    );
    const leadingLocale =
      leading.lang !== undefined
        ? resolveCliLocale({ toolName: 'create-clis', flag: leading.lang })
            .locale
        : undefined;
    try {
      return await runSelfUninstall({
        binName: 'create-clis',
        toolName: 'create-clis',
        docsUrl: CREATE_CLIS_DOCS_URL,
        entryMetaUrl,
        argv: peeled.clean,
        json: peeled.json,
        ...(leadingLocale !== undefined ? { locale: leadingLocale } : {}),
      });
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      emitErr(
        t(
          leadingLocale ?? baseLocale,
          `卸载失败: ${message}`,
          `Uninstall failed: ${message}`,
        ),
        'UNINSTALL_FAILED',
        peeled.json,
      );
      return 1;
    }
  }

  return null;
}

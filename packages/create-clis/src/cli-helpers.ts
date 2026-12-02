/**
 * `create-clis` CLI 辅助原语: 前置 `--lang`/`--json` 剥离、`lang`/`update` 子命令路由、错误本地化与收尾下一步指引。
 */
import {
  type LangPreference,
  type Locale,
  parseLangPreference,
  resolveCliLocale,
  runLangCommand,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { runSelfUninstall, runSelfUpdate } from '@iyowei/cli-updater';

import { TargetRejectedError } from './generate.ts';
import { type Tier } from './tier.ts';

export function nextSteps(
  targetDir: string,
  installed: boolean,
  tier: Tier,
  projectName: string,
  locale: Locale,
): string {
  if (locale === 'en') {
    const lines = ['', 'Next steps:', `  cd ${targetDir}`];
    if (!installed) lines.push('  bun install         # install dependencies');
    lines.push('  bun run ci          # verify all checks pass');
    if (tier === 'full') {
      lines.push(
        "  # 'full' tier includes a minimal greet protocol & corpus (bun run ci & fuzz:diff green);",
      );
      lines.push(
        `  # update packages/${projectName}/docs/protocol/ when replacing sample code`,
      );
    }
    lines.push(
      '  Start reading from docs/README.md to customize your repository.',
    );
    return lines.join('\n');
  }

  const lines = ['', '下一步:', `  cd ${targetDir}`];
  if (!installed) lines.push('  bun install         # 安装依赖');
  lines.push('  bun run ci          # 验证全绿');
  if (tier === 'full') {
    lines.push(
      '  # full 档已内置最小 greet 协议与语料, 开箱 bun run ci 与 bun run fuzz:diff 全绿;',
    );
    lines.push(
      `  # 替换业务代码时同步更新 packages/${projectName}/docs/protocol/ 即可`,
    );
  }
  lines.push('  然后从 docs/README.md (文档总索引) 读起, 开始改造。');
  return lines.join('\n');
}

export function localizeGenerateError(error: unknown, locale: Locale): string {
  const msg = error instanceof Error ? error.message : String(error);
  if (locale === 'zh') return msg;
  if (error instanceof TargetRejectedError) {
    return msg
      .replace(
        /^目标目录已存在且非空:\s*/,
        'Target directory already exists and is not empty: ',
      )
      .replace(
        /\(不覆盖已有目录;\s*请换一个目录或先清空\)$/,
        '(existing directories are never overwritten; choose another path or empty it first)',
      )
      .replace(
        /^目标路径已存在且不是目录:\s*/,
        'Target path already exists and is not a directory: ',
      );
  }
  return msg;
}

function stripLeadingFlags(
  argv: readonly string[],
  fallbackLocale: Locale,
): { rest: string[]; lang?: LangPreference; json: boolean; error?: string } {
  let i = 0;
  let lang: LangPreference | undefined;
  let json = false;
  while (i < argv.length) {
    const arg = argv[i]!;
    if (arg === '--json') {
      json = true;
      i += 1;
      continue;
    }
    if (arg === '--lang') {
      const next = argv[i + 1];
      if (next === undefined || next.trim() === '' || next.startsWith('-')) {
        return {
          rest: argv.slice(i),
          json,
          error: t(
            fallbackLocale,
            '参数 --lang 缺少取值 (可选值: system | en | zh)',
            'Option --lang requires a value (expected: system | en | zh)',
          ),
        };
      }
      const parsed = parseLangPreference(next);
      if (parsed === null) {
        return {
          rest: argv.slice(i),
          json,
          error: t(
            fallbackLocale,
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
          json,
          error: t(
            fallbackLocale,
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
): { json: boolean; clean: string[] } {
  const dashIdx = args.indexOf('--');
  const preDash = dashIdx === -1 ? args : args.slice(0, dashIdx);
  const postDash = dashIdx === -1 ? [] : args.slice(dashIdx);
  const json = leadingJson || preDash.includes('--json');
  return {
    json,
    clean: json
      ? [...preDash.filter((tok) => tok !== '--json'), ...postDash]
      : [...args],
  };
}

/** 若命中 `lang` 或 `update` 子命令则执行并返回退出码; 未命中返回 `null` */
export async function tryHandleSubcommand(ctx: {
  argv: readonly string[];
  baseLocale: Locale;
  entryMetaUrl: string;
  emitErr: (msg: string, code: string, json: boolean) => void;
}): Promise<number | null> {
  const { argv, baseLocale, entryMetaUrl, emitErr } = ctx;
  const leading = stripLeadingFlags(argv, baseLocale);
  if (leading.error !== undefined) return null;

  if (leading.rest[0] === 'lang') {
    const peeled = peelSubJson(leading.rest.slice(1), leading.json);
    const leadingLocale =
      leading.lang !== undefined
        ? resolveCliLocale({ toolName: 'create-clis', flag: leading.lang })
            .locale
        : baseLocale;
    const stripped = stripLangArgs(peeled.clean, {
      fallbackLocale: leadingLocale,
    });
    if (stripped.error !== undefined) {
      emitErr(stripped.error, 'INVALID_ARGUMENT', peeled.json);
      return 1;
    }
    return runLangCommand({
      toolName: 'create-clis',
      binName: 'create-clis',
      argv: stripped.argv,
      flag: stripped.lang ?? leading.lang,
      supportsJson: true,
      json: peeled.json,
    });
  }

  if (leading.rest[0] === 'update') {
    const peeled = peelSubJson(leading.rest.slice(1), leading.json);
    const leadingLocale =
      leading.lang !== undefined
        ? resolveCliLocale({ toolName: 'create-clis', flag: leading.lang })
            .locale
        : undefined;
    try {
      return await runSelfUpdate({
        binName: 'create-clis',
        toolName: 'create-clis',
        docsUrl:
          'https://github.com/iyowei/clis/tree/main/packages/create-clis',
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
    const peeled = peelSubJson(leading.rest.slice(1), leading.json);
    const leadingLocale =
      leading.lang !== undefined
        ? resolveCliLocale({ toolName: 'create-clis', flag: leading.lang })
            .locale
        : undefined;
    try {
      return await runSelfUninstall({
        binName: 'create-clis',
        toolName: 'create-clis',
        docsUrl:
          'https://github.com/iyowei/clis/tree/main/packages/create-clis',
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

/**
 * create-clis CLI 进程入口 (支持中英双语、操作系统语言自动探测与独立 `lang` 偏好持久化)。
 */
import { existsSync } from 'node:fs';
import { resolve } from 'node:path';

import {
  type LangPreference,
  type Locale,
  parseLangPreference,
  resolveCliLocale,
  runLangCommand,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { readPackageMeta, runSelfUpdate } from '@iyowei/cli-updater';
import { detectColorChannels, paintSgr } from '@iyowei/tty-color';

import {
  type GenerateHooks,
  TargetRejectedError,
  assertTargetAvailable,
  createGitInitHook,
  createInstallHook,
  generateProject,
} from './generate.ts';
import { formatHelpText, stdoutSupportsColor } from './help.ts';
import { askAll, createPromptIO } from './prompt.ts';
import { ORIGINAL, defaultTemplateDir } from './template-snapshot.ts';
import { type Tier } from './tier.ts';
import {
  type CliOptions,
  DEFAULT_TIER,
  type Environment,
  parseFlags,
  provided,
  readGitUserName,
} from './variables.ts';

function buildHooks(options: CliOptions, locale: Locale): GenerateHooks {
  const hooks: GenerateHooks = {};
  if (options.git) hooks.gitInit = createGitInitHook(undefined, locale);
  if (options.install) {
    hooks.install = createInstallHook(undefined, undefined, locale);
  }
  return hooks;
}

function nextSteps(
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

function localizeGenerateError(error: unknown, locale: Locale): string {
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

function stripLeadingLangFlags(
  argv: readonly string[],
  fallbackLocale: Locale,
): { rest: string[]; lang?: LangPreference; error?: string } {
  let i = 0;
  let lang: LangPreference | undefined;
  while (i < argv.length) {
    const arg = argv[i]!;
    if (arg === '--lang') {
      const next = argv[i + 1];
      if (next === undefined || next.trim() === '' || next.startsWith('-')) {
        return {
          rest: argv.slice(i),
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
  return { rest: argv.slice(i), ...(lang !== undefined ? { lang } : {}) };
}

async function main(): Promise<number> {
  const argv = process.argv.slice(2);
  const colors = detectColorChannels();
  const errLine = (msg: string): void => {
    const prefix = colors.stderr ? `${paintSgr('✗', '1;31', true)} ` : '  ✗ ';
    process.stderr.write(`${colors.stderr ? `  ${prefix}` : prefix}${msg}\n`);
  };
  const baseLocale = resolveCliLocale({ toolName: 'create-clis' }).locale;
  const leading = stripLeadingLangFlags(argv, baseLocale);

  if (leading.error === undefined && leading.rest[0] === 'lang') {
    const leadingLocale =
      leading.lang !== undefined
        ? resolveCliLocale({ toolName: 'create-clis', flag: leading.lang })
            .locale
        : baseLocale;
    const stripped = stripLangArgs(leading.rest.slice(1), {
      fallbackLocale: leadingLocale,
    });
    if (stripped.error !== undefined) {
      errLine(stripped.error);
      return 1;
    }
    return runLangCommand({
      toolName: 'create-clis',
      binName: 'create-clis',
      argv: stripped.argv,
      flag: stripped.lang ?? leading.lang,
    });
  }

  if (leading.error === undefined && leading.rest[0] === 'update') {
    const leadingLocale =
      leading.lang !== undefined
        ? resolveCliLocale({ toolName: 'create-clis', flag: leading.lang })
            .locale
        : undefined;
    try {
      return await runSelfUpdate({
        binName: 'create-clis',
        toolName: 'create-clis',
        entryMetaUrl: import.meta.url,
        argv: leading.rest.slice(1),
        ...(leadingLocale !== undefined ? { locale: leadingLocale } : {}),
      });
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      errLine(
        t(
          leadingLocale ?? baseLocale,
          `更新失败: ${message}`,
          `Update failed: ${message}`,
        ),
      );
      return 1;
    }
  }

  const peeked = stripLangArgs(argv, {
    fallbackLocale: baseLocale,
    valueFlags: new Set([
      '--name',
      '--scope',
      '--bin',
      '--owner',
      '--repo',
      '--tier',
    ]),
  });
  const preLocale =
    peeked.lang !== undefined
      ? resolveCliLocale({ toolName: 'create-clis', flag: peeked.lang }).locale
      : baseLocale;

  const parsed = parseFlags(argv, preLocale);
  if ('error' in parsed) {
    errLine(
      t(
        preLocale,
        `参数错误: ${parsed.error}`,
        `Invalid argument: ${parsed.error}`,
      ),
    );
    return 1;
  }

  const locale = resolveCliLocale({
    toolName: 'create-clis',
    flag: parsed.lang,
  }).locale;

  if (parsed.version) {
    process.stdout.write(`${readPackageMeta(import.meta.url).version}\n`);
    return 0;
  }
  if (parsed.help) {
    process.stdout.write(`${formatHelpText(stdoutSupportsColor(), locale)}\n`);
    return 0;
  }

  if (parsed.dir !== undefined) {
    const precheckDir = resolve(process.cwd(), parsed.dir);
    try {
      assertTargetAvailable(precheckDir);
    } catch (error) {
      const message = localizeGenerateError(error, locale);
      errLine(t(locale, `生成失败: ${message}`, `Scaffold failed: ${message}`));
      return 1;
    }
  }

  const env: Environment = { gitUserName: readGitUserName() };
  const outcome = await askAll(
    createPromptIO(colors.stdout),
    env,
    parsed,
    locale,
  );
  if (outcome.state === 'cancelled') {
    process.stdout.write(
      `\n  ${paintSgr('!', '1;33', colors.stdout)} ${paintSgr(
        t(locale, '已取消, 未生成项目', 'Cancelled; no files generated'),
        '33',
        colors.stdout,
      )}\n`,
    );
    return 1;
  }
  if (outcome.state === 'error') {
    errLine(outcome.error);
    return 1;
  }

  const vocabulary = outcome.vocabulary;
  const targetDir = resolve(process.cwd(), parsed.dir ?? vocabulary.name);
  const tier = parsed.tier ?? DEFAULT_TIER;

  const badge = paintSgr('▍ CREATE-CLIS ', '1;7', colors.stdout);
  if (parsed.yes) {
    process.stdout.write(
      `${badge} ${paintSgr(t(locale, '生成项目', 'Scaffold Project'), '1', colors.stdout)}\n`,
    );
  }
  process.stdout.write(
    `\n  ${paintSgr(
      `░ ${t(
        locale,
        `生成 ${vocabulary.name} → ${targetDir}`,
        `Scaffolding ${vocabulary.name} → ${targetDir}`,
      )}`,
      '2',
      colors.stdout,
    )}\n`,
  );
  try {
    const { executed } = await generateProject({
      templateDir:
        provided(process.env.CREATE_CLIS_TEMPLATE_DIR) ?? defaultTemplateDir(),
      targetDir,
      vocabulary,
      tier,
      original: ORIGINAL,
      hooks: buildHooks(parsed, locale),
    });
    if (executed.length > 0) {
      const displayExecuted = executed.map((step) =>
        step === '依赖安装' ? t(locale, '依赖安装', 'bun install') : step,
      );
      process.stdout.write(
        `  ${paintSgr('✓', '1;32', colors.stdout)} ${t(
          locale,
          `收尾已执行: ${displayExecuted.join(', ')}`,
          `Completed hooks: ${displayExecuted.join(', ')}`,
        )}\n`,
      );
    }
    process.stdout.write(
      `  ${paintSgr('✓', '1;32', colors.stdout)} ${paintSgr(
        t(
          locale,
          `已生成: ${targetDir} (档位: ${tier})`,
          `Generated: ${targetDir} (tier: ${tier})`,
        ),
        '1',
        colors.stdout,
      )}\n`,
    );
    process.stdout.write(
      `${nextSteps(targetDir, parsed.install, tier, vocabulary.name, locale)}\n`,
    );
    return 0;
  } catch (error) {
    const message = localizeGenerateError(error, locale);
    errLine(t(locale, `生成失败: ${message}`, `Scaffold failed: ${message}`));
    if (!(error instanceof TargetRejectedError) && existsSync(targetDir)) {
      process.stderr.write(
        `  ${paintSgr('!', '1;33', colors.stderr)} ${paintSgr(
          t(
            locale,
            `半成品目录已保留: ${targetDir} (未自动清理, 可自行查看或删除)`,
            `Partial directory preserved: ${targetDir} (inspect or remove manually)`,
          ),
          '33',
          colors.stderr,
        )}\n`,
      );
    }
    return 1;
  }
}

process.exitCode = await main();

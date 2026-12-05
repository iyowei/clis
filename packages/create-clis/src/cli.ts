/**
 * create-clis CLI 进程入口 (支持中英双语、统一 `--json` 结构化输出与独立 `lang` 偏好持久化)。
 */
import { existsSync } from 'node:fs';
import { resolve } from 'node:path';

import {
  type Locale,
  isCliEntry,
  resolveCliLocale,
  sanitizeCliText,
  scopeValueFlagsForSubcommand,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { detectColorChannels, paintSgr } from '@iyowei/cli-tty';
import {
  UNINSTALL_VALUE_FLAGS,
  UPDATE_VALUE_FLAGS,
  readPackageMeta,
} from '@iyowei/cli-updater';

import {
  localizeGenerateError,
  nextSteps,
  tryHandleSubcommand,
} from './cli-helpers.ts';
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
    hooks.install = createInstallHook(
      undefined,
      undefined,
      locale,
      options.json === true,
    );
  }
  return hooks;
}

async function runScaffold(ctx: {
  parsed: CliOptions;
  locale: Locale;
  wantJson: boolean;
  colors: { stdout: boolean; stderr: boolean };
  emitErr: (msg: string, code: string, json: boolean) => void;
}): Promise<number> {
  const { parsed, locale, wantJson, colors, emitErr } = ctx;
  const env: Environment = {
    gitUserName:
      provided(parsed.owner) !== undefined ? null : readGitUserName(),
  };
  const outcome = await askAll(
    createPromptIO(colors.stdout),
    env,
    parsed,
    locale,
  );
  if (outcome.state === 'cancelled') {
    const cancelMsg = t(
      locale,
      '已取消, 未生成项目',
      'Cancelled; no files generated',
    );
    if (wantJson) {
      emitErr(cancelMsg, 'CANCELLED', true);
    } else {
      process.stderr.write(
        `\n  ${paintSgr('!', '1;33', colors.stderr)} ${paintSgr(cancelMsg, '33', colors.stderr)}\n`,
      );
    }
    return 130;
  }
  if (outcome.state === 'error') {
    emitErr(outcome.error, 'INVALID_ARGUMENT', wantJson);
    return 1;
  }

  const { vocabulary } = outcome;
  const rawDirArg = parsed.dir ?? vocabulary.name;
  try {
    assertTargetAvailable(rawDirArg, locale);
  } catch (error) {
    const message = localizeGenerateError(error, locale);
    emitErr(
      t(locale, `生成失败: ${message}`, `Scaffold failed: ${message}`),
      'TARGET_REJECTED',
      wantJson,
    );
    return 1;
  }
  const targetDir = resolve(process.cwd(), rawDirArg);
  const safeTargetDir = sanitizeCliText(targetDir);
  const tier = parsed.tier ?? DEFAULT_TIER;

  if (!wantJson) {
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
          `生成 ${vocabulary.name} → ${safeTargetDir}`,
          `Scaffolding ${vocabulary.name} → ${safeTargetDir}`,
        )}`,
        '2',
        colors.stdout,
      )}\n`,
    );
  }

  try {
    const { executed } = await generateProject({
      templateDir:
        provided(process.env.CREATE_CLIS_TEMPLATE_DIR) ?? defaultTemplateDir(),
      targetDir,
      vocabulary,
      tier,
      original: ORIGINAL,
      hooks: buildHooks(parsed, locale),
      locale,
    });
    if (wantJson) {
      process.stdout.write(
        `${JSON.stringify(
          { ok: true, targetDir, tier, vocabulary, executed },
          null,
          2,
        )}\n`,
      );
      return 0;
    }
    if (executed.length > 0) {
      process.stdout.write(
        `  ${paintSgr('✓', '1;32', colors.stdout)} ${t(
          locale,
          `收尾已执行: ${executed.join(', ')}`,
          `Completed hooks: ${executed.join(', ')}`,
        )}\n`,
      );
    }
    process.stdout.write(
      `  ${paintSgr('✓', '1;32', colors.stdout)} ${paintSgr(
        t(
          locale,
          `已生成: ${safeTargetDir} (档位: ${tier})`,
          `Generated: ${safeTargetDir} (tier: ${tier})`,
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
    const code =
      error instanceof TargetRejectedError
        ? 'TARGET_REJECTED'
        : 'SCAFFOLD_ERROR';
    emitErr(
      t(locale, `生成失败: ${message}`, `Scaffold failed: ${message}`),
      code,
      wantJson,
    );
    if (
      !wantJson &&
      !(error instanceof TargetRejectedError) &&
      existsSync(targetDir)
    ) {
      process.stderr.write(
        `  ${paintSgr('!', '1;33', colors.stderr)} ${paintSgr(
          t(
            locale,
            `半成品目录已保留: ${safeTargetDir} (未自动清理, 可自行查看或删除)`,
            `Partial directory preserved: ${safeTargetDir} (inspect or remove manually)`,
          ),
          '33',
          colors.stderr,
        )}\n`,
      );
    }
    return 1;
  }
}

async function main(): Promise<number> {
  const argv = process.argv.slice(2);
  const valueFlags = scopeValueFlagsForSubcommand(argv, {
    rootFlags: ['--name', '--scope', '--bin', '--owner', '--repo', '--tier'],
    updateFlags: [...UPDATE_VALUE_FLAGS],
    uninstallFlags: [...UNINSTALL_VALUE_FLAGS],
  });
  let wantJsonRaw = false;
  let expectValue = false;
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
    if (expectValue) {
      expectValue = false;
      if (tok === '--json') {
        wantJsonRaw = true;
        break;
      }
      if (tok === '--' || !tok.startsWith('-')) continue;
    }
    if (tok === '--') break;
    if (tok === '--json') {
      wantJsonRaw = true;
      break;
    }
    if (valueFlags.has(tok)) expectValue = true;
  }
  const colors = detectColorChannels();
  const emitErr = (msg: string, code: string, json: boolean): void => {
    const safeMsg = sanitizeCliText(msg);
    if (json) {
      process.stderr.write(
        `${JSON.stringify({ ok: false, error: { code, message: safeMsg } })}\n`,
      );
      return;
    }
    const prefix = colors.stderr ? `${paintSgr('✗', '1;31', true)} ` : '  ✗ ';
    process.stderr.write(
      `${colors.stderr ? `  ${prefix}` : prefix}${safeMsg}\n`,
    );
  };
  const baseResolved = resolveCliLocale({ toolName: 'create-clis' });
  const baseLocale = baseResolved.locale;
  const systemLocale = baseResolved.system.locale;

  const subExit = await tryHandleSubcommand({
    argv,
    baseLocale,
    systemLocale,
    entryMetaUrl: import.meta.url,
    emitErr,
  });
  if (subExit !== null) return subExit;

  const peeked = stripLangArgs(argv, {
    fallbackLocale: baseLocale,
    systemLocale,
    valueFlags,
  });
  const preLocale =
    peeked.lang !== undefined
      ? resolveCliLocale({ toolName: 'create-clis', flag: peeked.lang }).locale
      : baseLocale;

  const parsed = parseFlags(argv, preLocale, systemLocale);
  if ('error' in parsed) {
    emitErr(
      t(
        preLocale,
        `参数错误: ${parsed.error}`,
        `Invalid argument: ${parsed.error}`,
      ),
      'INVALID_ARGUMENT',
      wantJsonRaw,
    );
    return 1;
  }

  const wantJson = parsed.json === true;
  const locale = resolveCliLocale({
    toolName: 'create-clis',
    flag: parsed.lang,
  }).locale;

  if (parsed.version) {
    const version = readPackageMeta(import.meta.url).version;
    process.stdout.write(
      wantJson
        ? `${JSON.stringify({ ok: true, version }, null, 2)}\n`
        : `${version}\n`,
    );
    return 0;
  }
  if (parsed.help) {
    const help = formatHelpText(
      wantJson ? false : stdoutSupportsColor(),
      locale,
    );
    process.stdout.write(
      wantJson
        ? `${JSON.stringify({ ok: true, help }, null, 2)}\n`
        : `${help}\n`,
    );
    return 0;
  }

  if (wantJson && !parsed.yes) {
    emitErr(
      t(
        locale,
        '--json 模式必须同时传入 --yes 以避免交互阻塞 (示例: create-clis my-tool --yes --json)',
        "Option --json requires --yes to stay non-interactive (e.g. 'create-clis my-tool --yes --json')",
      ),
      'INVALID_ARGUMENT',
      true,
    );
    return 1;
  }

  if (parsed.dir !== undefined) {
    try {
      assertTargetAvailable(parsed.dir, locale);
    } catch (error) {
      const message = localizeGenerateError(error, locale);
      emitErr(
        t(locale, `生成失败: ${message}`, `Scaffold failed: ${message}`),
        'TARGET_REJECTED',
        wantJson,
      );
      return 1;
    }
  }

  return await runScaffold({ parsed, locale, wantJson, colors, emitErr });
}

if (isCliEntry(import.meta.url, 'create-clis.mjs')) {
  process.exitCode = await main();
}

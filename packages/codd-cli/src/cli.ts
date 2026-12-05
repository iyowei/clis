/**
 * codd CLI 薄壳入口 (`@iyowei/codd-cli`, 支持中英双语、操作系统语言自动探测与独立 `lang` 偏好持久化):
 * 退出码契约: `0` 成功 (含 help/version/init/dry-run/lang/update/uninstall), `1` 错误, `130` 交互取消。
 */
import { existsSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { stderr, stdin, stdout } from 'node:process';

import {
  isCliEntry,
  resolveCliLocale,
  runLangCommand,
  scopeValueFlagsForSubcommand,
  stripLangArgs,
} from '@iyowei/cli-i18n';
import { stripAnsi } from '@iyowei/cli-tty';
import {
  UNINSTALL_VALUE_FLAGS,
  UPDATE_VALUE_FLAGS,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
import {
  ConfigError,
  type DeployManifest,
  generateBundle,
  readPackageVersion,
} from '@iyowei/codd';

import { CliArgError, parseCliArgs } from './args.ts';
import {
  exportSchemaAndSample,
  printBundleOutcome,
  printUsage,
} from './cli-views.ts';
import { ct, setCoddLocale } from './i18n.ts';
import { hasColor, hasStderrColor } from './ui/ansi.ts';
import {
  isPromptCancelledError,
  printAlert,
  printFormulaCard,
  printHeader,
} from './ui/index.ts';
import { runWizard } from './wizard.ts';

const capturePlainUsage = (locale: 'zh' | 'en'): string => {
  const lines: string[] = [];
  const origLog = console.log;
  console.log = (...args: unknown[]) => {
    lines.push(stripAnsi(args.map((a) => String(a)).join(' ')));
  };
  try {
    printUsage(locale);
  } finally {
    console.log = origLog;
  }
  return lines.join('\n');
};

const CODD_DOCS_URL =
  'https://github.com/iyowei/clis/tree/main/packages/codd-cli';

const sanitizeJsonErrorMessage = (raw: string): string =>
  stripAnsi(raw)
    .replace(/\p{Cc}/gu, ' ')
    .replace(/\s+/g, ' ')
    .trim();

const emitCoddError = (
  message: string,
  wantJson: boolean,
  code = 'CONFIG_ERROR',
): void => {
  if (wantJson) {
    stderr.write(
      `${JSON.stringify({ ok: false, error: { code, message: sanitizeJsonErrorMessage(message) } })}\n`,
    );
    return;
  }
  stderr.write('\n');
  printAlert('err', message);
  stderr.write('\n');
};

function detectRawJson(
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

const main = async (): Promise<number> => {
  const rawArgv = process.argv.slice(2);
  const valueFlags = scopeValueFlagsForSubcommand(rawArgv, {
    rootFlags: ['-c', '--config', '-o', '--out'],
    updateFlags: [...UPDATE_VALUE_FLAGS],
    uninstallFlags: [...UNINSTALL_VALUE_FLAGS],
  });
  let wantJson = detectRawJson(rawArgv, valueFlags);

  const baseResolved = resolveCliLocale({ toolName: 'codd' });
  const baseLocale = baseResolved.locale;
  const systemLocale = baseResolved.system.locale;
  const peeked = stripLangArgs(rawArgv, {
    fallbackLocale: baseLocale,
    systemLocale,
    valueFlags,
  });
  const preLocale =
    peeked.lang !== undefined
      ? resolveCliLocale({ toolName: 'codd', flag: peeked.lang }).locale
      : baseLocale;
  setCoddLocale(preLocale);

  try {
    const opts = parseCliArgs(rawArgv, preLocale, systemLocale);
    wantJson = opts.json;
    const locale = resolveCliLocale({
      toolName: 'codd',
      flag: opts.lang,
    }).locale;
    setCoddLocale(locale);

    if (opts.langSubcommand) {
      const stripped = stripLangArgs(opts.langArgs ?? [], {
        fallbackLocale: locale,
        systemLocale,
      });
      if (stripped.error !== undefined) {
        emitCoddError(stripped.error, opts.json, 'INVALID_ARGUMENT');
        return 1;
      }
      return runLangCommand({
        toolName: 'codd',
        binName: 'codd',
        docsUrl: CODD_DOCS_URL,
        argv: stripped.argv,
        flag: stripped.lang ?? opts.lang,
        supportsJson: true,
        json: opts.json,
        color: { stdout: hasColor(), stderr: hasStderrColor() },
      });
    }

    if (opts.version) {
      const version = readPackageVersion(import.meta.url);
      stdout.write(
        opts.json
          ? `${JSON.stringify({ ok: true, version }, null, 2)}\n`
          : `${version}\n`,
      );
      return 0;
    }
    if (opts.help) {
      if (opts.json) {
        stdout.write(
          `${JSON.stringify({ ok: true, help: capturePlainUsage(locale) }, null, 2)}\n`,
        );
      } else {
        printUsage(locale);
      }
      return 0;
    }
    if (opts.update) {
      return await runSelfUpdate({
        binName: 'codd',
        toolName: 'codd',
        docsUrl: CODD_DOCS_URL,
        entryMetaUrl: import.meta.url,
        argv: opts.updateArgs ?? [],
        json: opts.json,
        ...(opts.lang !== undefined ? { locale } : {}),
      });
    }
    if (opts.uninstall) {
      return await runSelfUninstall({
        binName: 'codd',
        toolName: 'codd',
        docsUrl: CODD_DOCS_URL,
        entryMetaUrl: import.meta.url,
        argv: opts.uninstallArgs ?? [],
        json: opts.json,
        ...(opts.lang !== undefined ? { locale } : {}),
      });
    }

    const workDir = resolve(process.cwd());
    if (opts.initSchema) {
      exportSchemaAndSample(workDir, import.meta.url, opts.json, locale);
      return 0;
    }

    const defaultCfg = join(workDir, 'deploy.json');
    let manifest: DeployManifest | undefined;
    const usingWizard =
      opts.wizard ||
      (!opts.manifestPath &&
        !existsSync(defaultCfg) &&
        stdin.isTTY &&
        stdout.isTTY);

    if (usingWizard && opts.json) {
      throw new ConfigError(
        ct(
          '--json 模式不支持交互向导, 请显式传入清单路径 (如 codd deploy.json --json) 或先运行 codd init --json',
          "Interactive wizard is disabled under --json; pass a manifest path (e.g. 'codd deploy.json --json') or run 'codd init --json' first",
        ),
      );
    }

    if (usingWizard) {
      manifest = await runWizard(workDir, opts.manifestPath, opts.dryRun);
    }

    const res = generateBundle({
      workDir,
      manifest,
      manifestPath: opts.manifestPath,
      outDir: opts.outDir,
      rotate: opts.rotate,
      newFingerprint: opts.newFingerprint,
      dryRun: opts.dryRun,
      locale,
    });

    if (opts.json) {
      stdout.write(
        `${JSON.stringify(
          {
            ok: true,
            dryRun: opts.dryRun,
            deployId: res.deployId,
            mode: res.mode,
            fingerprint: res.fingerprint,
            sizing: res.sizing,
            bundleDirs: res.bundleDirs,
            backupDirs: res.backupDirs,
            stateFile: res.stateFile,
            credentialsFile: res.credentialsFile,
            warnings: res.warnings,
          },
          null,
          2,
        )}\n`,
      );
      return 0;
    }

    if (!usingWizard) {
      printHeader(
        opts.dryRun
          ? ct(
              'MongoDB 配置校验与参数预览',
              'Dry-Run Configuration & Sizing Preview',
            )
          : ct('MongoDB 部署包生成', 'MongoDB Deployment Bundle'),
        opts.dryRun
          ? ct(
              '已读取配置文件并完成干跑校验与参数测算 (不会写出任何磁盘文件)。',
              'Validated manifest and computed hardware sizing (no files written to disk).',
            )
          : ct(
              '已读取配置文件并自动为你测算参数与生成唯一实例指纹。',
              'Loaded manifest, computed sizing parameters, and bound collision-free fingerprint.',
            ),
      );
      printFormulaCard(res.sizing.hardwareSummary, res.sizing.steps);
    }

    printBundleOutcome(res, opts.dryRun);
    return 0;
  } catch (err) {
    if (isPromptCancelledError(err)) {
      const msg = err.message || ct('已取消配置向导', 'Wizard cancelled');
      if (wantJson) {
        emitCoddError(msg, true, 'CANCELLED');
      } else {
        stderr.write('\n');
        printAlert('warn', msg, 'stderr');
        stderr.write('\n');
      }
      return 130;
    }
    const msg = err instanceof Error ? err.message : String(err);
    let code = 'CODD_ERROR';
    if (err instanceof CliArgError) code = 'INVALID_ARGUMENT';
    else if (err instanceof ConfigError) code = 'CONFIG_ERROR';
    emitCoddError(msg, wantJson, code);
    return 1;
  }
};

if (isCliEntry(import.meta.url, 'codd.mjs')) {
  process.exitCode = await main();
}

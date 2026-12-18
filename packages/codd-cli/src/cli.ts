/**
 * codd CLI 薄壳入口 (`@iyowei/codd-cli`, 支持中英双语、操作系统语言自动探测与独立 `lang` 偏好持久化):
 * 退出码契约: `0` 成功 (含 help/version/init/dry-run/lang/update/uninstall), `1` 错误, `130` 交互取消。
 */
import { stderr, stdout } from 'node:process';

import {
  isCliEntry,
  resolveCliLocale,
  runLangCommand,
  sanitizeCliText,
  stripLangArgs,
} from '@iyowei/cli-i18n';
import { stripAnsi } from '@iyowei/cli-tty';
import { runSelfUninstall, runSelfUpdate } from '@iyowei/cli-updater';
import {
  ConfigError,
  type DeployManifest,
  MigrateError,
  MongoTopError,
  generateBundle,
  readPackageVersion,
  redactMongoUris,
} from '@iyowei/codd';

import {
  CliArgError,
  type CliFlags,
  parseCliArgs,
  resolveCoddValueFlags,
} from './args.ts';
import {
  CliAmbiguousManifestError,
  resolveZeroArgIntent,
} from './cli-detect.ts';
import {
  formatExistingGlobalHint,
  printWorkspaceInventory,
  scanGlobalInventory,
  scanLocalInventory,
} from './cli-list.ts';
import { runMigrateCommand } from './cli-migrate.ts';
import { runTopCommand } from './cli-top.ts';
import {
  exportSchemaAndSample,
  printBundleOutcome,
  printUsage,
} from './cli-views.ts';
import { ct, setCoddLocale } from './i18n.ts';
import { hasColor, hasStderrColor } from './ui/ansi.ts';
import {
  isPromptCancelledError,
  palette,
  printAlert,
  printFormulaCard,
  printHeader,
} from './ui/index.ts';
import { runWizard } from './wizard.ts';
import {
  resolveCliOutDir,
  resolveCliWorkspace,
  resolveManifestLookupPath,
} from './workspace.ts';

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

const sanitizeJsonErrorMessage = (raw: string): string => sanitizeCliText(raw);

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

const runGenerateFlow = async (
  opts: CliFlags,
  locale: 'zh' | 'en',
): Promise<number> => {
  const ws = resolveCliWorkspace({
    local: opts.local,
    globalOnly: opts.globalOnly,
    locale,
  });

  if (opts.list) {
    const inv = opts.local
      ? scanLocalInventory({
          localDir: ws.localDir,
          stateDir: ws.globalStateDir,
          indexFile: ws.globalIndexFile,
          locale,
        })
      : scanGlobalInventory({
          stateDir: ws.globalStateDir,
          peerStateDir: ws.peerStateDir,
          workDir: ws.localDir,
          locale,
        });
    printWorkspaceInventory(inv, opts.json, locale);
    return 0;
  }

  if (opts.initSchema) {
    exportSchemaAndSample(
      opts.globalOnly ? ws.globalDir : ws.localDir,
      import.meta.url,
      opts.json,
      locale,
      ws.scope,
    );
    return 0;
  }

  const intent = await resolveZeroArgIntent(opts, ws.localDir, locale);
  if (intent.useWizard && opts.json) {
    throw new ConfigError(
      ct(
        '--json 模式不支持交互向导, 请显式传入清单路径 (如 codd mongodb-shared.json --json) 或先运行 codd init --json',
        "Interactive wizard is disabled under --json; pass a manifest path (e.g. 'codd mongodb-shared.json --json') or run 'codd init --json' first",
      ),
    );
  }

  let manifest: DeployManifest | undefined;
  let resolvedManifestPath: string | undefined;
  if (intent.useWizard) {
    const existingHint =
      formatExistingGlobalHint(ws.globalStateDir, locale) ?? undefined;
    const wiz = await runWizard(ws.workDir, opts.manifestPath, opts.dryRun, {
      globalOnly: opts.globalOnly,
      globalStateDir: ws.globalStateDir,
      peerStateDir: ws.peerStateDir,
      ...(existingHint !== undefined ? { existingHint } : {}),
    });
    manifest = wiz.manifest;
    resolvedManifestPath = wiz.manifestPath;
  } else {
    resolvedManifestPath =
      intent.manifestPath ??
      resolveManifestLookupPath(opts.manifestPath, {
        localDir: ws.localDir,
        globalIndexFile: ws.globalIndexFile,
        locale,
      });
  }

  const resolvedOutDir = resolveCliOutDir(opts.outDir, ws.localDir, {
    globalDir: ws.globalDir,
    globalOnly: opts.globalOnly,
  });

  const res = generateBundle({
    workDir: ws.workDir,
    manifest,
    manifestPath: resolvedManifestPath,
    outDir: resolvedOutDir,
    globalStateDir: ws.globalStateDir,
    peerStateDir: ws.peerStateDir,
    globalOnly: opts.globalOnly,
    rotate: opts.rotate,
    bootstrap: opts.bootstrap,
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
          tool: res.tool,
          mode: res.mode,
          name: res.name,
          deployId: res.deployId,
          fingerprint: res.fingerprint,
          lockFile: res.lockFile,
          globalIndexFile: res.globalIndexFile,
          sizing: res.sizing,
          bundleDirs: res.bundleDirs,
          backupDirs: res.backupDirs,
          ...(res.ephemeralCredentials !== undefined
            ? { ephemeralCredentials: res.ephemeralCredentials }
            : {}),
          warnings: res.warnings,
          nextSteps: res.nextSteps,
        },
        null,
        2,
      )}\n`,
    );
    return 0;
  }

  if (!intent.useWizard) {
    if (intent.matchedHint) {
      console.log(`  ${palette.muted(intent.matchedHint)}`);
    }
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
            '已读取配置文件并自动为你测算参数与绑定无敏伴生锁。',
            'Loaded manifest, computed sizing parameters, and bound zero-secret companion lock.',
          ),
    );
    printFormulaCard(res.sizing.hardwareSummary, res.sizing.steps);
  }

  printBundleOutcome(res, opts.dryRun, {
    workDir: ws.workDir,
    scope: ws.scope,
  });
  return 0;
};

const main = async (): Promise<number> => {
  const rawArgv = process.argv.slice(2);
  const valueFlags = resolveCoddValueFlags(rawArgv);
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

    if (opts.migrate) {
      const stripped = stripLangArgs(opts.migrateArgs ?? [], {
        fallbackLocale: locale,
        systemLocale,
        valueFlags,
      });
      if (stripped.error !== undefined) {
        emitCoddError(stripped.error, opts.json, 'INVALID_ARGUMENT');
        return 1;
      }
      const migrateLocale =
        stripped.lang !== undefined
          ? resolveCliLocale({ toolName: 'codd', flag: stripped.lang }).locale
          : locale;
      setCoddLocale(migrateLocale);
      return await runMigrateCommand({
        argv: stripped.argv,
        locale: migrateLocale,
        json: opts.json,
      });
    }

    if (opts.top) {
      const stripped = stripLangArgs(opts.topArgs ?? [], {
        fallbackLocale: locale,
        systemLocale,
        valueFlags,
      });
      if (stripped.error !== undefined) {
        emitCoddError(stripped.error, opts.json, 'INVALID_ARGUMENT');
        return 1;
      }
      const topLocale =
        stripped.lang !== undefined
          ? resolveCliLocale({ toolName: 'codd', flag: stripped.lang }).locale
          : locale;
      setCoddLocale(topLocale);
      return await runTopCommand({
        argv: stripped.argv,
        locale: topLocale,
        json: opts.json,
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

    return await runGenerateFlow(opts, locale);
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
    const envSecrets = [
      process.env.CODD_FROM_PASSWORD,
      process.env.CODD_TO_PASSWORD,
      process.env.CODD_TO_APP_PASSWORD,
    ].filter((v): v is string => typeof v === 'string' && v.length > 0);
    if (err instanceof MigrateError && err.code === 'CANCELLED') {
      const msg = redactMongoUris(err.message, envSecrets);
      if (wantJson) {
        emitCoddError(msg, true, 'CANCELLED');
      } else {
        stderr.write('\n');
        printAlert('warn', msg, 'stderr');
        stderr.write('\n');
      }
      return 130;
    }
    if (err instanceof MongoTopError && err.code === 'CANCELLED') {
      const msg = redactMongoUris(err.message, envSecrets);
      if (wantJson) {
        emitCoddError(msg, true, 'CANCELLED');
      } else {
        stderr.write('\n');
        printAlert('warn', msg, 'stderr');
        stderr.write('\n');
      }
      return 130;
    }
    const rawMsg = err instanceof Error ? err.message : String(err);
    const msg = redactMongoUris(rawMsg, envSecrets);
    let code = 'CODD_ERROR';
    if (err instanceof CliArgError) code = 'INVALID_ARGUMENT';
    else if (err instanceof CliAmbiguousManifestError) code = err.code;
    else if (err instanceof MigrateError) code = err.code;
    else if (err instanceof MongoTopError) code = err.code;
    else if (err instanceof ConfigError) code = 'CONFIG_ERROR';
    emitCoddError(msg, wantJson, code);
    return 1;
  }
};

if (isCliEntry(import.meta.url, 'codd.mjs')) {
  process.exitCode = await main();
}

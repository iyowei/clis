/**
 * `@iyowei/rig-cli` 顶层 CLI 薄壳入口 (`@iyowei/rig` 领域引擎)。
 * 严格遵循跨 CLI 公共契约与 External Verifier JSON Protocol v1:
 * - 唯一锁定 `--lang <system|en|zh>`，拒绝 `--locale`；
 * - 全命令支持确定性 `--json` 信封；
 * - 无 TTY / `--json` 永不挂死，收到 SIGINT/SIGTERM 退 130。
 */
import { lstatSync, realpathSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  resolveCliLocale,
  runLangCommand,
  sanitizeCliText,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { detectColorChannels, paintSgr } from '@iyowei/cli-tty';
import {
  readPackageMeta,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
import {
  type RigDeps,
  diagnoseRig,
  isRigError,
  listRules,
  readBaselineHistory,
  resolveBaselineFile,
  runRig,
} from '@iyowei/rig';

import { parseRigArgs, resolveRigValueFlags } from './args.ts';
import { renderHelpText } from './help.ts';
import {
  renderAuditReport,
  renderBaselineHistory,
  renderDoctorReport,
  renderRulesCatalog,
} from './render.ts';

const BIN = 'rig';
const TOOL_NAME = 'rig';
const DOCS_URL = 'https://github.com/iyowei/clis/tree/main/packages/rig-cli';

export interface RigCliHooks {
  readonly cwd?: string;
  readonly baselineCacheDir?: string;
  readonly deps?: RigDeps;
  readonly out?: (line: string) => void;
  readonly err?: (line: string) => void;
  readonly colorChannels?: () => { stdout: boolean; stderr: boolean };
}

function emitError(
  message: string,
  code: string,
  json: boolean,
  stderrColor: boolean,
  errOut: (line: string) => void,
): void {
  const safeMsg = sanitizeCliText(message);
  if (json) {
    errOut(JSON.stringify({ ok: false, error: { code, message: safeMsg } }));
    return;
  }
  errOut(stderrColor ? `${paintSgr('✗', '1;31', true)} ${safeMsg}` : safeMsg);
}

function normalizeFsPath(p: string): string {
  let abs = resolve(p);
  try {
    abs = (realpathSync.native ?? realpathSync)(abs);
  } catch {
    // realpath 不可用时退回规范绝对路径
  }
  if (/^\\\\\?\\unc\\/i.test(abs)) abs = `\\\\${abs.slice(8)}`;
  else if (abs.startsWith('\\\\?\\')) abs = abs.slice(4);
  return process.platform === 'win32' ? abs.toLowerCase() : abs;
}

function isCliEntry(): boolean {
  const entryArg = process.argv[1];
  if (typeof entryArg !== 'string' || entryArg === '') return false;
  const selfPath = fileURLToPath(import.meta.url);
  const launcherPath = join(dirname(dirname(selfPath)), 'bin', `${BIN}.mjs`);
  const invoked = normalizeFsPath(entryArg);
  return (
    invoked === normalizeFsPath(selfPath) ||
    invoked === normalizeFsPath(launcherPath)
  );
}

function peelJson(
  argv: readonly string[],
  valueFlags: ReadonlySet<string>,
): { json: boolean; clean: string[] } {
  let json = false;
  let afterDash = false;
  let expectValue = false;
  const clean: string[] = [];
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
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

function runInitSubcommand(params: {
  readonly targetDir: string;
  readonly force: boolean;
  readonly json: boolean;
  readonly stderrColor: boolean;
  readonly locale: 'en' | 'zh';
  readonly deps?: RigDeps;
  readonly out: (line: string) => void;
  readonly errOut: (line: string) => void;
}): number {
  const { targetDir, force, json, stderrColor, locale, deps, out, errOut } =
    params;
  const configFile = join(targetDir, '.rig.json');
  let existing: ReturnType<typeof lstatSync> | null = null;
  try {
    existing = lstatSync(configFile);
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code !== 'ENOENT') throw err;
  }
  if (existing && (existing.isSymbolicLink() || !existing.isFile())) {
    emitError(
      t(
        locale,
        `拒绝写入符号链接或非常规文件: ${configFile}`,
        `Refused to write symlink or non-regular path: ${configFile}`,
      ),
      'UNSAFE_CONFIG_PATH',
      json,
      stderrColor,
      errOut,
    );
    return 1;
  }
  if (existing && !force) {
    emitError(
      t(
        locale,
        `${configFile} 已存在，若需覆盖请传入 --force`,
        `${configFile} already exists; pass --force to overwrite`,
      ),
      'CONFIG_EXISTS',
      json,
      stderrColor,
      errOut,
    );
    return 1;
  }
  const doc = diagnoseRig({ targetDir, locale, deps });
  let composeEntry: { compose: string | readonly string[] } | undefined;
  if (doc.target.composeFiles.length === 1) {
    composeEntry = { compose: doc.target.composeFiles[0]! };
  } else if (doc.target.composeFiles.length > 1) {
    composeEntry = { compose: doc.target.composeFiles };
  }
  const starter = {
    preset: 'ci',
    strict: true,
    ...(doc.target.containerfile
      ? { containerfile: doc.target.containerfile }
      : {}),
    ...composeEntry,
    waivers: [],
  };
  writeFileSync(configFile, `${JSON.stringify(starter, null, 2)}\n`, {
    encoding: 'utf8',
    flag: existing ? 'w' : 'wx',
  });
  out(
    json
      ? JSON.stringify({
          ok: true,
          configPath: configFile,
          config: starter,
        })
      : t(locale, `已生成 ${configFile}`, `Created ${configFile}`),
  );
  return 0;
}

export async function runCli(
  argv: readonly string[],
  hooks: RigCliHooks = {},
): Promise<number> {
  const out =
    hooks.out ?? ((line: string) => process.stdout.write(`${line}\n`));
  const errOut =
    hooks.err ?? ((line: string) => process.stderr.write(`${line}\n`));
  const colors = hooks.colorChannels?.() ?? detectColorChannels();

  const subValueFlags = resolveRigValueFlags(argv);
  const wantJsonRaw = peelJson(argv, subValueFlags).json;

  const baseResolved = resolveCliLocale({ toolName: TOOL_NAME });
  const stripped = stripLangArgs(argv, {
    fallbackLocale: baseResolved.locale,
    systemLocale: baseResolved.system.locale,
    valueFlags: subValueFlags,
  });
  if (stripped.error !== undefined) {
    emitError(
      stripped.error,
      'INVALID_ARGUMENT',
      wantJsonRaw,
      colors.stderr,
      errOut,
    );
    return 1;
  }

  const locale = resolveCliLocale({
    toolName: TOOL_NAME,
    flag: stripped.lang,
  }).locale;
  const peeled = peelJson(stripped.argv, subValueFlags);
  const json = peeled.json;
  const version = readPackageMeta(import.meta.url, locale).version;

  if (peeled.clean[0] === 'lang') {
    return runLangCommand({
      toolName: TOOL_NAME,
      binName: BIN,
      docsUrl: DOCS_URL,
      argv: peeled.clean.slice(1),
      flag: stripped.lang,
      supportsJson: true,
      json,
    });
  }
  if (peeled.clean[0] === 'update') {
    return await runSelfUpdate({
      binName: BIN,
      toolName: TOOL_NAME,
      docsUrl: DOCS_URL,
      entryMetaUrl: import.meta.url,
      argv: peeled.clean.slice(1),
      json,
      locale,
    });
  }
  if (peeled.clean[0] === 'uninstall') {
    return await runSelfUninstall({
      binName: BIN,
      toolName: TOOL_NAME,
      docsUrl: DOCS_URL,
      entryMetaUrl: import.meta.url,
      argv: peeled.clean.slice(1),
      json,
      locale,
    });
  }

  const parsed = parseRigArgs(peeled.clean, locale, json);
  if (!parsed.ok) {
    emitError(parsed.message, parsed.code, json, colors.stderr, errOut);
    return 1;
  }
  const opts = parsed.options;

  if (opts.version) {
    out(json ? JSON.stringify({ ok: true, version }, null, 2) : version);
    return 0;
  }
  if (opts.help) {
    const help = renderHelpText(version, !json && colors.stdout, locale);
    out(json ? JSON.stringify({ ok: true, help }, null, 2) : help);
    return 0;
  }

  const cwd = hooks.cwd ?? process.cwd();
  const targetDir = resolve(cwd, opts.targetDir ?? '.');

  try {
    if (opts.subcommand === 'doctor') {
      const report = diagnoseRig({
        targetDir,
        configPath: opts.configPath,
        locale,
        deps: hooks.deps,
      });
      out(
        json
          ? JSON.stringify({ ok: true, doctor: report }, null, 2)
          : renderDoctorReport(report, colors.stdout, locale),
      );
      return 0;
    }

    if (opts.subcommand === 'rules') {
      const rules = listRules(opts.probeFilter);
      out(
        json
          ? JSON.stringify({ ok: true, rules }, null, 2)
          : renderRulesCatalog(rules, colors.stdout, locale),
      );
      return 0;
    }

    if (opts.subcommand === 'baseline') {
      const entries = readBaselineHistory(targetDir, hooks.baselineCacheDir);
      const file = resolveBaselineFile(targetDir, hooks.baselineCacheDir);
      out(
        json
          ? JSON.stringify({ ok: true, file, entries }, null, 2)
          : renderBaselineHistory(entries, colors.stdout, locale),
      );
      return 0;
    }

    if (opts.subcommand === 'init') {
      return runInitSubcommand({
        targetDir,
        force: opts.force,
        json,
        stderrColor: colors.stderr,
        locale,
        deps: hooks.deps,
        out,
        errOut,
      });
    }

    const report = await runRig({
      cwd,
      targetDir,
      configPath: opts.configPath,
      containerfile: opts.containerfile,
      composePaths:
        opts.composePaths.length > 0 ? opts.composePaths : undefined,
      service: opts.service,
      preset: opts.preset,
      only: opts.only,
      skip: opts.skip,
      rules: opts.rules,
      stacks: opts.stacks,
      strict: opts.strict,
      runtime: opts.runtime,
      image: opts.image,
      saveBaseline: opts.saveBaseline,
      diffBaseline: opts.diffBaseline,
      baselineCacheDir: hooks.baselineCacheDir,
      locale,
      deps: hooks.deps,
    });

    if (json) {
      out(
        JSON.stringify(
          report.passed
            ? { ok: true, report }
            : { ok: false, code: 'GATE_FAILED', report },
          null,
          2,
        ),
      );
    } else {
      out(renderAuditReport(report, colors.stdout, locale));
    }
    return report.passed ? 0 : 1;
  } catch (err) {
    const code = isRigError(err) ? err.code : 'INTERNAL_ERROR';
    const message = err instanceof Error ? err.message : String(err);
    emitError(message, code, json, colors.stderr, errOut);
    return 1;
  }
}

if (isCliEntry()) {
  process.once('SIGINT', () => {
    process.exit(130);
  });
  process.once('SIGTERM', () => {
    process.exit(130);
  });
  process.exitCode = await runCli(process.argv.slice(2));
}

/**
 * `@iyowei/slim-cli` CLI 入口薄壳（默认 100% 数学像素级无损、双语、确定性 JSON、自更新/卸载）。
 * 语法解析在 `args.ts`，核心压缩与语义校验统一由 `@iyowei/slim` 把守。
 */
import { realpathSync, statSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type Locale,
  resolveCliLocale,
  runLangCommand,
  sanitizeCliText,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { detectColorChannels, paintSgr } from '@iyowei/cli-tty';
import {
  UNINSTALL_VALUE_FLAGS,
  UPDATE_VALUE_FLAGS,
  readPackageMeta,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
import {
  type SlimOptions,
  type SlimResult,
  isSlimError,
  slim,
} from '@iyowei/slim';

import { type CliOptions, SLIM_VALUE_FLAGS, parseArgs } from './args.ts';
import { BIN, DOCS_URL, renderHelp } from './help.ts';

const TOOL_NAME = 'slim';

function emitError(message: string, code: string, json: boolean): void {
  const safeMsg = sanitizeCliText(message);
  if (json) {
    process.stderr.write(
      `${JSON.stringify({ ok: false, error: { code, message: safeMsg } })}\n`,
    );
    return;
  }
  process.stderr.write(`${safeMsg}\n`);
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

function subcommandValueFlags(argv: readonly string[]): ReadonlySet<string> {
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
  const head = argv[i];
  if (head === 'update') return new Set([...UPDATE_VALUE_FLAGS, '--lang']);
  if (head === 'uninstall')
    return new Set([...UNINSTALL_VALUE_FLAGS, '--lang']);
  if (head === 'lang') return new Set(['--lang']);
  return new Set(['--lang', ...SLIM_VALUE_FLAGS]);
}

function renderHelpOutput(
  version: string,
  locale: Locale,
  json: boolean,
): string {
  const help = renderHelp(version, locale);
  if (json) return `${JSON.stringify({ ok: true, help }, null, 2)}\n`;
  return help.endsWith('\n') ? help : `${help}\n`;
}

function formatBytes(bytes: number): string {
  const sign = bytes < 0 ? '-' : '';
  const abs = Math.abs(bytes);
  if (abs < 1024) return `${sign}${abs} B`;
  if (abs < 1024 * 1024) return `${sign}${(abs / 1024).toFixed(1)} KB`;
  return `${sign}${(abs / 1024 / 1024).toFixed(2)} MB`;
}

function formatPct(ratio: number): string {
  return `${(ratio * 100).toFixed(1)}%`;
}

function displayPath(absPath: string): string {
  const rel = relative(process.cwd(), absPath);
  return rel !== '' && !rel.startsWith('..') ? rel : absPath;
}

function toApiOptions(opts: CliOptions, locale: Locale): SlimOptions {
  return {
    mode: opts.lossy ? 'lossy' : 'lossless',
    ...(opts.pngMode !== undefined ? { pngMode: opts.pngMode } : {}),
    ...(opts.jpegMode !== undefined ? { jpegMode: opts.jpegMode } : {}),
    ...(opts.out !== undefined ? { out: opts.out } : {}),
    variants: opts.variants,
    ...(opts.variantMode !== undefined
      ? { variantMode: opts.variantMode }
      : {}),
    verify: opts.verify,
    ...(opts.jpegQuality !== undefined
      ? { jpegQuality: opts.jpegQuality }
      : {}),
    ...(opts.webpQuality !== undefined
      ? { webpQuality: opts.webpQuality }
      : {}),
    ...(opts.avifQuality !== undefined
      ? { avifQuality: opts.avifQuality }
      : {}),
    recursive: opts.recursive,
    ...(opts.concurrency !== undefined
      ? { concurrency: opts.concurrency }
      : {}),
    dryRun: opts.dryRun,
    locale,
  };
}

function renderSuccess(res: SlimResult, locale: Locale): string {
  const colors = detectColorChannels();
  const okMark = paintSgr('✓', '1;32', colors.stdout);
  const skipMark = paintSgr('·', '2', colors.stdout);
  const lines: string[] = [];

  for (const file of res.files) {
    const mark = file.optimized ? okMark : skipMark;
    const label = sanitizeCliText(displayPath(file.output));
    const tags: string[] = [file.format];
    if (file.lossless) tags.push(t(locale, '无损', 'lossless'));
    if (file.progressive) tags.push(t(locale, '渐进', 'progressive'));
    if (file.verified === true) tags.push(t(locale, '像素已验', 'verified'));
    const extras: string[] = [];
    if (file.variants.avif) {
      extras.push(`avif=${formatBytes(file.variants.avif.bytes)}`);
    }
    if (file.variants.webp) {
      extras.push(`webp=${formatBytes(file.variants.webp.bytes)}`);
    }
    const delta = file.optimized
      ? `${formatBytes(file.rawBytes)} -> ${formatBytes(file.outputBytes)} (-${formatPct(file.savedRatio)})`
      : `${formatBytes(file.rawBytes)} (${t(locale, '已最优', 'unchanged')})`;
    const extraSuffix = extras.length > 0 ? ` [${extras.join(', ')}]` : '';
    const meta = paintSgr(
      `${delta} (${tags.join(', ')})${extraSuffix}`,
      '2',
      colors.stdout,
    );
    lines.push(`${mark} ${label}  ${meta}`);
  }

  const s = res.summary;
  const dryPrefix = s.dryRun ? t(locale, '[预览] ', '[dry-run] ') : '';
  const summaryText = t(
    locale,
    `${dryPrefix}共扫描 ${s.scanned} 张（优化 ${s.optimized} / 保持 ${s.unchanged}）：${formatBytes(s.rawBytes)} -> ${formatBytes(s.outputBytes)}，节省 ${formatBytes(s.savedBytes)} (${formatPct(s.savedRatio)})，耗时 ${Math.round(s.elapsedMs)} ms`,
    `${dryPrefix}Scanned ${s.scanned} image(s) (${s.optimized} optimized, ${s.unchanged} unchanged): ${formatBytes(s.rawBytes)} -> ${formatBytes(s.outputBytes)}, saved ${formatBytes(s.savedBytes)} (${formatPct(s.savedRatio)}) in ${Math.round(s.elapsedMs)} ms`,
  );
  lines.push(paintSgr(summaryText, '1', colors.stdout));
  return `${lines.join('\n')}\n`;
}

async function executeSlim(
  opts: CliOptions,
  locale: Locale,
  json: boolean,
): Promise<number> {
  if (opts.positional.length === 0) {
    const hint = t(
      locale,
      `请提供至少一个图片文件或目录路径 (运行 ${BIN} --help 查看用法)`,
      `At least one image file or directory path is required (see ${BIN} --help)`,
    );
    emitError(hint, 'INVALID_ARGUMENT', json);
    return 1;
  }
  try {
    const result = await slim(opts.positional, toApiOptions(opts, locale));
    process.stdout.write(
      json
        ? `${JSON.stringify(result, null, 2)}\n`
        : renderSuccess(result, locale),
    );
    return 0;
  } catch (error) {
    const code = isSlimError(error) ? error.code : 'INTERNAL_ERROR';
    emitError(
      error instanceof Error ? error.message : String(error),
      code,
      json,
    );
    return 1;
  }
}

const LANG_VALUES: ReadonlySet<string> = new Set(['system', 'en', 'zh']);

function isExistingPath(path: string): boolean {
  try {
    const info = statSync(path);
    return info.isFile() || info.isDirectory();
  } catch {
    return false;
  }
}

/**
 * 子命令判定：首个参数恰为 `lang` / `update` / `uninstall` 时分派；
 * 若同名真实文件/目录存在且带压缩选项或无子命令参数冲突，请使用 `./lang` 或 `--`。
 */
export function detectSubcommand(
  clean: readonly string[],
): 'lang' | 'update' | 'uninstall' | undefined {
  const head = clean[0];
  if (head !== 'lang' && head !== 'update' && head !== 'uninstall') {
    return undefined;
  }
  const valueFlags = new Set([
    ...subcommandValueFlags(clean),
    ...SLIM_VALUE_FLAGS,
  ]);
  const extra: string[] = [];
  for (let i = 1; i < clean.length; i += 1) {
    const tok = clean[i]!;
    if (tok === '--') break;
    if (tok.startsWith('-')) {
      if (valueFlags.has(tok)) i += 1;
      continue;
    }
    extra.push(tok);
  }
  if (extra.length === 0) return head;
  if (head === 'lang' && extra.length === 1 && LANG_VALUES.has(extra[0]!)) {
    return head;
  }
  if (isExistingPath(head) && extra.every(isExistingPath)) {
    return undefined;
  }
  return head;
}

export async function runCli(argv: readonly string[]): Promise<number> {
  const subValueFlags = subcommandValueFlags(argv);
  const wantJsonRaw = peelJson(argv, subValueFlags).json;

  const baseResolved = resolveCliLocale({ toolName: TOOL_NAME });
  const baseLocale = baseResolved.locale;
  const stripped = stripLangArgs(argv, {
    fallbackLocale: baseLocale,
    systemLocale: baseResolved.system.locale,
    valueFlags: subValueFlags,
  });
  if (stripped.error !== undefined) {
    emitError(stripped.error, 'INVALID_ARGUMENT', wantJsonRaw);
    return 1;
  }

  const locale = resolveCliLocale({
    toolName: TOOL_NAME,
    flag: stripped.lang,
  }).locale;
  const peeled = peelJson(stripped.argv, subValueFlags);
  const json = peeled.json;
  const version = readPackageMeta(import.meta.url, locale).version;

  const sub = detectSubcommand(peeled.clean);
  if (sub === 'lang') {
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
  if (sub === 'update') {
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
  if (sub === 'uninstall') {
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

  const parsed = parseArgs(peeled.clean, locale);
  if (!parsed.ok) {
    emitError(parsed.message, 'INVALID_ARGUMENT', json);
    return 1;
  }
  const opts = parsed.options;
  if (opts.version) {
    process.stdout.write(
      json
        ? `${JSON.stringify({ ok: true, version }, null, 2)}\n`
        : `${version}\n`,
    );
    return 0;
  }
  if (opts.help) {
    process.stdout.write(renderHelpOutput(version, locale, json));
    return 0;
  }
  return await executeSlim(opts, locale, json);
}

if (isCliEntry()) {
  process.once('SIGINT', () => process.exit(130));
  process.once('SIGTERM', () => process.exit(143));
  process.exitCode = await runCli(process.argv.slice(2));
}

/**
 * `@iyowei/watermark-cli` CLI 入口薄壳 (原生双语 + AI Agent 确定性 JSON 契约 + 自更新/卸载)。
 * 语法解析在 `args.ts`, 取值范围与全部业务校验统一由 `@iyowei/watermark` 把守。
 */
import { realpathSync, statSync } from 'node:fs';
import { basename, dirname, join, resolve, sep } from 'node:path';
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
  type WatermarkOptions,
  type WatermarkResult,
  isWatermarkError,
  watermark,
} from '@iyowei/watermark';

import { type CliOptions, WATERMARK_VALUE_FLAGS, parseArgs } from './args.ts';
import { BIN, DOCS_URL, renderHelp } from './help.ts';

const TOOL_NAME = 'watermark';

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
      // 非 '--' 的旗标形态未作为取值消耗, 落入当前轮正常解析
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
  return new Set(['--lang', ...WATERMARK_VALUE_FLAGS]);
}

/** 帮助输出: `--json` 时包装为 `{ ok: true, help }`, 否则保证以换行结尾 */
function renderHelpOutput(
  version: string,
  locale: Locale,
  json: boolean,
): string {
  const help = renderHelp(version, locale);
  if (json) return `${JSON.stringify({ ok: true, help }, null, 2)}\n`;
  return help.endsWith('\n') ? help : `${help}\n`;
}

/** `--out` 语义: 以分隔符结尾或已存在的目录视为输出目录, 否则视为输出文件 */
export function resolveOutputTarget(out: string): {
  path: string;
  filename?: string;
} {
  if (out.endsWith('/') || out.endsWith('\\') || out.endsWith(sep)) {
    return { path: out };
  }
  try {
    if (statSync(out).isDirectory()) return { path: out };
  } catch {
    // 不存在 / 无法 stat: 按文件处理, 由 API 在写入阶段给出精确错误
  }
  return { path: dirname(resolve(out)), filename: basename(out) };
}

function toApiOptions(opts: CliOptions, locale: Locale): WatermarkOptions {
  const mark: NonNullable<WatermarkOptions['mark']> = {};
  if (opts.scale !== undefined) mark.scale = opts.scale;
  if (opts.opacity !== undefined) mark.opacity = opts.opacity;
  if (opts.position !== undefined) mark.position = opts.position;
  const output: NonNullable<WatermarkOptions['output']> = {};
  if (opts.out !== undefined)
    Object.assign(output, resolveOutputTarget(opts.out));
  if (opts.quality !== undefined) output.quality = opts.quality;
  return {
    ...(opts.gap !== undefined ? { gap: opts.gap } : {}),
    mark,
    output,
    locale,
  };
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(2)} MB`;
}

function renderSuccess(res: WatermarkResult, locale: Locale): string {
  const colors = detectColorChannels();
  const tick = paintSgr('✓', '1;32', colors.stdout);
  const meta = paintSgr(
    `${res.width}×${res.height} ${res.format}, ${formatBytes(res.bytes)}, ${Math.round(res.elapsedMs)} ms`,
    '2',
    colors.stdout,
  );
  const lines = [`${tick} ${sanitizeCliText(res.output)}  ${meta}`];
  if (!res.placement.visible) {
    const warn = t(
      locale,
      '水印完全落在画布之外, 已原样输出画布',
      'The watermark lies entirely outside the canvas; canvas written unchanged',
    );
    lines.push(`${paintSgr('!', '1;33', colors.stdout)} ${warn}`);
  }
  return `${lines.join('\n')}\n`;
}

async function executeWatermark(
  opts: CliOptions,
  locale: Locale,
  json: boolean,
): Promise<number> {
  if (opts.positional.length !== 2) {
    const hint = t(
      locale,
      `必须同时提供水印与画布两个来源 (运行 ${BIN} --help 查看用法)`,
      `Both a watermark and a paper image are required (see ${BIN} --help)`,
    );
    emitError(hint, 'INVALID_ARGUMENT', json);
    return 1;
  }
  try {
    const result = await watermark(
      opts.positional[0]!,
      opts.positional[1]!,
      toApiOptions(opts, locale),
    );
    process.stdout.write(
      json
        ? `${JSON.stringify(result, null, 2)}\n`
        : renderSuccess(result, locale),
    );
    return 0;
  } catch (error) {
    const code = isWatermarkError(error) ? error.code : 'INTERNAL_ERROR';
    emitError(
      error instanceof Error ? error.message : String(error),
      code,
      json,
    );
    return 1;
  }
}

const LANG_VALUES: ReadonlySet<string> = new Set(['system', 'en', 'zh']);

/**
 * 子命令判定: 首个参数恰为 `lang` / `update` / `uninstall` 时分派; 唯一例外是该名字与随后的
 * 唯一位置参数都是真实存在的文件 (水印文件恰好叫 `lang` 之类), 此时按 `<mark> <paper>` 处理。
 * 想显式避免歧义请写 `./lang` 或把文件放在 `--` 之后。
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
    ...WATERMARK_VALUE_FLAGS,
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
  // 仅当「子命令名」与「唯一的另一个位置参数」都是真实存在的文件时, 才按 `<mark> <paper>` 处理
  if (extra.length === 1 && isExistingFile(head) && isExistingFile(extra[0]!)) {
    return undefined;
  }
  return head;
}

function isExistingFile(path: string): boolean {
  try {
    return statSync(path).isFile();
  } catch {
    return false;
  }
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
  return await executeWatermark(opts, locale, json);
}

if (isCliEntry()) {
  // 中断时走 process.exit 以触发 API 层的临时文件清理 ('exit' 钩子); 默认信号处置会直接杀进程
  process.once('SIGINT', () => process.exit(130));
  process.once('SIGTERM', () => process.exit(143));
  process.exitCode = await runCli(process.argv.slice(2));
}

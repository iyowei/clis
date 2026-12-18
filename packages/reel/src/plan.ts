/**
 * `@iyowei/reel` 确定性录制计划规划器 (`--dry-run` 与正式录制共用单一真源)。
 */
import {
  existsSync,
  linkSync,
  lstatSync,
  readFileSync,
  renameSync,
  statSync,
} from 'node:fs';
import { basename, dirname, extname, join, resolve } from 'node:path';

import { ReelError, loc } from './errors.ts';
import {
  DEFAULT_BACKDROP,
  DEFAULT_FONT_FAMILY,
  DEFAULT_THEME,
  computeLayout,
  detectOutputFormat,
  findBuiltinTheme,
  parseHexColor,
  parseResolution,
  validateCrf,
  validateFps,
} from './layout.ts';
import {
  buildCommandsBodyLines,
  buildVhsFramesTape,
  parseTapeContent,
  validateTapeDuration,
} from './tape.ts';
import type {
  DemoLocaleSetting,
  EncoderPreset,
  OutputTargetPlan,
  ParsedTapeInfo,
  ReelDeps,
  ReelLocale,
  ReelPlan,
  RenderReelOptions,
  RgbColor,
  WindowChrome,
} from './types.ts';

const ALLOWED_PRESETS: ReadonlySet<EncoderPreset> = new Set([
  'ultrafast',
  'fast',
  'medium',
  'slow',
  'slower',
]);

/** 输入 .tape 文件体积上限 (字节): 防超大文件/设备节点一次性读入内存造成 OOM 或阻塞 */
export const MAX_TAPE_BYTES = 1024 * 1024;

/** 目标路径是否已存在任意目录项（含悬空符号链接, `existsSync` 会漏判悬空软链） */
function pathEntryExists(targetPath: string): boolean {
  try {
    lstatSync(targetPath);
    return true;
  } catch {
    return false;
  }
}

function defaultShellForPlatform(platform: NodeJS.Platform): string {
  if (platform === 'darwin') return 'zsh';
  if (platform === 'win32') return 'pwsh';
  return 'bash';
}

function buildDemoLocaleEnv(
  demoLocale: DemoLocaleSetting,
  baseEnv: NodeJS.ProcessEnv,
): Record<string, string> {
  if (demoLocale === 'zh') {
    return {
      CLIS_LANG: 'zh',
      FAN_DEMO_LOCALE: 'zh',
      LANG: 'zh_CN.UTF-8',
      LC_ALL: 'zh_CN.UTF-8',
    };
  }
  if (demoLocale === 'en') {
    return {
      CLIS_LANG: 'en',
      FAN_DEMO_LOCALE: 'en',
      LANG: 'en_US.UTF-8',
      LC_ALL: 'en_US.UTF-8',
    };
  }
  const result: Record<string, string> = {};
  if (baseEnv.CLIS_LANG?.trim()) result.CLIS_LANG = 'system';
  return result;
}

function resolveSourceInput(
  options: RenderReelOptions,
  cwd: string,
): {
  readonly mode: 'tape' | 'commands';
  readonly sourceTapeFile: string | null;
  readonly parsedTape: ParsedTapeInfo | null;
} {
  const locale = options.locale;
  const hasTape =
    typeof options.tapeFile === 'string' && options.tapeFile.trim() !== '';
  const hasCommands = (options.commands?.length ?? 0) > 0;

  if (hasTape && hasCommands) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        '不能同时指定 .tape 文件与 --cmd 命令列表, 请二选一',
        'Cannot specify both a .tape file and --cmd commands; choose one',
      ),
    );
  }
  if (!hasTape && !hasCommands) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        '请指定 .tape 文件路径, 或使用 --cmd "<命令>" 直接录制',
        'Specify a .tape file path or pass --cmd "<command>" to record directly',
      ),
    );
  }
  if (!hasTape) {
    return { mode: 'commands', sourceTapeFile: null, parsedTape: null };
  }
  const sourceTapeFile = resolve(cwd, options.tapeFile!.trim());
  if (!existsSync(sourceTapeFile)) {
    throw new ReelError(
      'INPUT_NOT_FOUND',
      loc(
        locale,
        `找不到输入的 .tape 文件: ${sourceTapeFile}`,
        `Input .tape file not found: ${sourceTapeFile}`,
      ),
    );
  }
  let tapeStat;
  try {
    tapeStat = statSync(sourceTapeFile);
  } catch {
    throw new ReelError(
      'INPUT_NOT_FOUND',
      loc(
        locale,
        `找不到输入的 .tape 文件: ${sourceTapeFile}`,
        `Input .tape file not found: ${sourceTapeFile}`,
      ),
    );
  }
  if (!tapeStat.isFile()) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `输入 .tape 必须是普通文件: ${sourceTapeFile}`,
        `Input .tape must be a regular file: ${sourceTapeFile}`,
      ),
    );
  }
  if (tapeStat.size > MAX_TAPE_BYTES) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `输入 .tape 文件过大 (上限 ${MAX_TAPE_BYTES / 1024} KiB, 实际 ${tapeStat.size} 字节): ${sourceTapeFile}`,
        `Input .tape file is too large (limit ${MAX_TAPE_BYTES / 1024} KiB, got ${tapeStat.size} bytes): ${sourceTapeFile}`,
      ),
    );
  }
  let tapeContent: string;
  try {
    tapeContent = readFileSync(sourceTapeFile, 'utf8');
  } catch (error) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `读取 .tape 文件失败: ${sourceTapeFile} (${error instanceof Error ? error.message : String(error)})`,
        `Failed to read .tape file: ${sourceTapeFile} (${error instanceof Error ? error.message : String(error)})`,
      ),
    );
  }
  if (Buffer.byteLength(tapeContent, 'utf8') > MAX_TAPE_BYTES) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `输入 .tape 文件过大 (上限 ${MAX_TAPE_BYTES / 1024} KiB): ${sourceTapeFile}`,
        `Input .tape file is too large (limit ${MAX_TAPE_BYTES / 1024} KiB): ${sourceTapeFile}`,
      ),
    );
  }
  return {
    mode: 'tape',
    sourceTapeFile,
    parsedTape: parseTapeContent(tapeContent, locale),
  };
}

function resolveOutputTargets(
  options: RenderReelOptions,
  cwd: string,
  sourceTapeFile: string | null,
): OutputTargetPlan[] {
  const locale = options.locale;
  const rawOutputs = (options.outputs ?? [])
    .map((o) => o.trim())
    .filter(Boolean);

  let resolvedOutputs: string[];
  if (rawOutputs.length > 0) {
    resolvedOutputs = rawOutputs.map((out) => resolve(cwd, out));
  } else if (sourceTapeFile !== null) {
    const stem = basename(sourceTapeFile, extname(sourceTapeFile));
    resolvedOutputs = [join(dirname(sourceTapeFile), `${stem}.mp4`)];
  } else {
    resolvedOutputs = [resolve(cwd, 'demo.mp4')];
  }

  const outputs: OutputTargetPlan[] = resolvedOutputs.map((outPath) => ({
    path: outPath,
    format: detectOutputFormat(outPath, locale),
  }));

  if (options.overwrite === false) {
    for (const target of outputs) {
      if (pathEntryExists(target.path)) {
        throw new ReelError(
          'OUTPUT_EXISTS',
          loc(
            locale,
            `输出文件已存在 (未允许覆盖): ${target.path}`,
            `Output file already exists (overwrite disabled): ${target.path}`,
          ),
        );
      }
    }
  }
  return outputs;
}

/**
 * 将已完成编码的临时文件提交到最终输出路径:
 * - `overwrite === false`: 用同文件系统硬链原子占位（目标已存在含悬空软链一律 EEXIST -> OUTPUT_EXISTS），
 *   消除规划期 existsSync 检查到提交之间的 TOCTOU 覆盖窗口；
 * - 默认允许覆盖: 原子 rename 替换目标。
 */
export function commitStagedOutput(
  stagedPath: string,
  targetPath: string,
  overwrite: boolean | undefined,
  locale: ReelLocale | undefined,
): void {
  if (overwrite !== false) {
    renameSync(stagedPath, targetPath);
    return;
  }
  try {
    linkSync(stagedPath, targetPath);
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code;
    if (code === 'EEXIST') {
      throw new ReelError(
        'OUTPUT_EXISTS',
        loc(
          locale,
          `输出文件已存在 (未允许覆盖): ${targetPath}`,
          `Output file already exists (overwrite disabled): ${targetPath}`,
        ),
      );
    }
    throw error;
  }
}

/** 仅构造并校验录制计划 (纯规划, `--dry-run` 与正式执行共用单一真源) */
export function planReel(
  options: RenderReelOptions,
  deps: ReelDeps = {},
): {
  readonly plan: ReelPlan;
  readonly backdropRgb: RgbColor;
  readonly fallbackWindowRgb: RgbColor;
  readonly childEnv: NodeJS.ProcessEnv;
} {
  const locale = options.locale;
  const platform = deps.platform ?? process.platform;
  const baseEnv = deps.env ?? process.env;
  const cwd = resolve(options.cwd ?? process.cwd());

  const { mode, sourceTapeFile, parsedTape } = resolveSourceInput(options, cwd);
  const resSpec = parseResolution(options.resolution, locale);
  const fps = validateFps(options.fps, locale);
  const crf = validateCrf(options.crf, locale);
  const preset: EncoderPreset = options.preset ?? 'slow';
  if (!ALLOWED_PRESETS.has(preset)) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `非法编码预设 "${String(preset)}": 支持 ultrafast / fast / medium / slow / slower`,
        `Invalid encoder preset "${String(preset)}": expected ultrafast, fast, medium, slow, or slower`,
      ),
    );
  }

  const chrome: WindowChrome = options.chrome ?? 'macos';
  if (chrome !== 'macos' && chrome !== 'none') {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `非法外框模式 "${String(chrome)}": 仅支持 macos / none`,
        `Invalid chrome mode "${String(chrome)}": expected macos or none`,
      ),
    );
  }

  const layout = computeLayout({
    width: resSpec.width,
    height: resSpec.height,
    chrome,
    shadow: options.shadow ?? true,
    ...(options.fontSize !== undefined ? { fontSize: options.fontSize } : {}),
    ...(locale !== undefined ? { locale } : {}),
  });

  const theme = options.theme?.trim() || parsedTape?.theme || DEFAULT_THEME;
  const themeMeta = findBuiltinTheme(theme);
  const rawBackdrop =
    options.backdropColor?.trim() ||
    parsedTape?.backdropColor ||
    themeMeta?.backdropBg ||
    DEFAULT_BACKDROP;
  const parsedBackdrop = parseHexColor(rawBackdrop, locale);
  const fallbackWindowRgb = parseHexColor(
    themeMeta?.windowBg ?? '#16161e',
    locale,
  ).rgb;

  const fontFamily =
    options.fontFamily?.trim() || parsedTape?.fontFamily || DEFAULT_FONT_FAMILY;
  const shell =
    options.shell?.trim() ||
    parsedTape?.shell ||
    defaultShellForPlatform(platform);
  const typingSpeed = validateTapeDuration(
    options.typingSpeed ?? parsedTape?.typingSpeed ?? '50ms',
    '--typing-speed',
    locale,
  );
  const cursorBlink = options.cursorBlink ?? parsedTape?.cursorBlink ?? false;
  const outputs = resolveOutputTargets(options, cwd, sourceTapeFile);

  const bodyLines = parsedTape
    ? parsedTape.bodyLines
    : buildCommandsBodyLines({
        commands: options.commands ?? [],
        ...(options.setup !== undefined ? { setup: options.setup } : {}),
        ...(options.teardown !== undefined
          ? { teardown: options.teardown }
          : {}),
        shell,
        ...(options.prompt !== undefined ? { prompt: options.prompt } : {}),
        sleep: validateTapeDuration(options.sleep ?? '2.2s', '--sleep', locale),
        endSleep: validateTapeDuration(
          options.endSleep ?? '2.6s',
          '--end-sleep',
          locale,
        ),
        ...(locale !== undefined ? { locale } : {}),
      });

  const demoLocale: DemoLocaleSetting = options.demoLocale ?? 'system';
  const injectedEnv: Record<string, string> = {
    ...buildDemoLocaleEnv(demoLocale, baseEnv),
    ...options.env,
  };

  const previewTape = buildVhsFramesTape({
    framesDir: '<tmp>/frames',
    layout,
    fps,
    shell,
    fontFamily,
    theme,
    typingSpeed,
    cursorBlink,
    bodyLines,
  });

  return {
    plan: {
      mode,
      sourceTapeFile,
      layout,
      fps,
      theme,
      backdropColor: parsedBackdrop.hex,
      fontFamily,
      shell,
      crf,
      preset,
      demoLocale,
      injectedEnvKeys: Object.keys(injectedEnv).sort(),
      outputs,
      tapeContent: previewTape,
    },
    backdropRgb: parsedBackdrop.rgb,
    fallbackWindowRgb,
    childEnv: { ...baseEnv, ...injectedEnv },
  };
}

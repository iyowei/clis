/**
 * `@iyowei/reel` 端到端录制与渲染执行器:
 * 经 `vhs` 录出无损 PNG 帧 -> 采样窗口精确底色并生成居中浮窗底图 -> 单次 `ffmpeg` 流式合成编码。
 */
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, extname, join, resolve } from 'node:path';

import { renderBackdropPng, samplePngTopLeftRgb } from './backdrop-png.ts';
import { defaultExecAbsolute, resolveExecutableOnPath } from './env-tools.ts';
import { ReelError, loc } from './errors.ts';
import { buildFfmpegEncodeArgs, probeOutputArtifact } from './ffmpeg.ts';
import { commitStagedOutput, planReel } from './plan.ts';
import { quoteTapeString } from './tape.ts';
import type {
  OutputArtifactInfo,
  ReelDeps,
  ReelLocale,
  RenderReelOptions,
  RenderReelResult,
} from './types.ts';

/** 执行完整录制与高清编码管线 */
export function renderReel(
  options: RenderReelOptions,
  deps: ReelDeps = {},
): RenderReelResult {
  const now = deps.now ?? Date.now;
  const startedAt = now();
  const locale: ReelLocale | undefined = options.locale;
  const platform = deps.platform ?? process.platform;
  const baseEnv = deps.env ?? process.env;
  const cwd = resolve(options.cwd ?? process.cwd());

  const { plan, backdropRgb, fallbackWindowRgb, childEnv } = planReel(
    options,
    deps,
  );

  if (options.dryRun === true) {
    return {
      dryRun: true,
      plan,
      frameCount: 0,
      elapsedMs: Math.max(0, now() - startedAt),
      tempDir: null,
      artifacts: [],
    };
  }

  const resolveBin =
    deps.resolveBin ??
    ((name) => resolveExecutableOnPath(name, baseEnv, platform));
  const exec = deps.exec ?? defaultExecAbsolute;

  const vhsBin = resolveBin('vhs');
  if (!vhsBin) {
    throw new ReelError(
      'MISSING_DEPENDENCY',
      loc(
        locale,
        '未在 PATH 中找到 vhs, 请先安装 (macOS: brew install vhs) 或运行 reel doctor 检查',
        'vhs not found on PATH; install it first (macOS: brew install vhs) or run `reel doctor`',
      ),
    );
  }
  const ffmpegBin = resolveBin('ffmpeg');
  if (!ffmpegBin) {
    throw new ReelError(
      'MISSING_DEPENDENCY',
      loc(
        locale,
        '未在 PATH 中找到 ffmpeg, 请先安装 (macOS: brew install ffmpeg) 或运行 reel doctor 检查',
        'ffmpeg not found on PATH; install it first (macOS: brew install ffmpeg) or run `reel doctor`',
      ),
    );
  }
  const ffprobeBin = resolveBin('ffprobe');

  const tempDir = mkdtempSync(join(tmpdir(), 'iyowei-reel-'));
  const framesDir = join(tempDir, 'frames');
  const runtimeTapePath = join(tempDir, 'reel.tape');
  const backdropPath = join(tempDir, 'backdrop.png');

  try {
    const normalizedFramesDir = framesDir
      .replaceAll('\\', '/')
      .replace(/\/+$/, '');
    const runtimeTape = plan.tapeContent.replace(
      /^Output .*$/m,
      () => `Output ${quoteTapeString(`${normalizedFramesDir}/`)}`,
    );
    writeFileSync(runtimeTapePath, runtimeTape, 'utf8');

    const vhsRes = exec(vhsBin, [runtimeTapePath], {
      cwd,
      env: childEnv,
      timeoutMs: 300_000,
    });
    if (vhsRes.status !== 0) {
      const detail =
        vhsRes.stderr.trim() ||
        vhsRes.stdout.trim() ||
        vhsRes.error ||
        `exit ${String(vhsRes.status)}`;
      throw new ReelError(
        'VHS_FAILED',
        loc(
          locale,
          `VHS 录屏失败: ${detail}`,
          `VHS recording failed: ${detail}`,
        ),
      );
    }

    const frameFiles = existsSync(framesDir)
      ? readdirSync(framesDir)
          .filter((f) => /^frame-text-\d+\.png$/.test(f))
          .sort()
      : [];
    if (frameFiles.length === 0) {
      throw new ReelError(
        'NO_FRAMES',
        loc(
          locale,
          'VHS 未产出任何有效 PNG 帧, 请检查 .tape 指令是否包含 Show 及可执行命令',
          'VHS produced no PNG frames; verify that the tape includes Show and executable commands',
        ),
      );
    }

    const sampledWindowRgb =
      samplePngTopLeftRgb(join(framesDir, frameFiles[0]!)) ?? fallbackWindowRgb;
    writeFileSync(
      backdropPath,
      renderBackdropPng({
        layout: plan.layout,
        backdropRgb,
        windowRgb: sampledWindowRgb,
      }),
    );

    const artifacts: OutputArtifactInfo[] = [];
    for (const target of plan.outputs) {
      const outDir = dirname(target.path);
      mkdirSync(outDir, { recursive: true });
      // 私有随机 0700 落盘目录 + 同文件系统 rename: 防输出目录被共享时预测式临时文件名符号链接覆盖任意文件
      const stageDir = mkdtempSync(join(outDir, '.reel-stage-'));
      const stagePath = join(stageDir, `output${extname(target.path)}`);
      const ffArgs = buildFfmpegEncodeArgs({
        backdropPath,
        framesDir,
        layout: plan.layout,
        fps: plan.fps,
        crf: plan.crf,
        preset: plan.preset,
        format: target.format,
        outputPath: stagePath,
      });

      try {
        const ffRes = exec(ffmpegBin, ffArgs, {
          cwd,
          env: baseEnv,
          timeoutMs: 300_000,
        });
        if (ffRes.status !== 0) {
          const detail =
            ffRes.stderr.trim() ||
            ffRes.stdout.trim() ||
            ffRes.error ||
            `exit ${String(ffRes.status)}`;
          throw new ReelError(
            'FFMPEG_FAILED',
            loc(
              locale,
              `FFmpeg 编码 ${basename(target.path)} 失败: ${detail}`,
              `FFmpeg encoding failed for ${basename(target.path)}: ${detail}`,
            ),
          );
        }
        commitStagedOutput(stagePath, target.path, options.overwrite, locale);
      } finally {
        rmSync(stageDir, { recursive: true, force: true });
      }

      artifacts.push(
        probeOutputArtifact({
          ffprobeBin,
          target,
          fallbackLayout: plan.layout,
          fallbackFps: plan.fps,
          cwd,
          env: baseEnv,
          exec,
        }),
      );
    }

    return {
      dryRun: false,
      plan,
      frameCount: frameFiles.length,
      elapsedMs: Math.max(0, now() - startedAt),
      tempDir: options.keepTemp === true ? tempDir : null,
      artifacts,
    };
  } finally {
    if (options.keepTemp !== true) {
      rmSync(tempDir, { recursive: true, force: true });
    }
  }
}

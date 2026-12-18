/**
 * FFmpeg 流式合成编码参数构造与 FFprobe 产物元数据探针。
 */
import { existsSync, statSync } from 'node:fs';
import { join } from 'node:path';

import type {
  EncoderPreset,
  OutputArtifactInfo,
  OutputTargetPlan,
  ReelDeps,
  ReelFormat,
  ResolvedLayout,
} from './types.ts';

/** 构造单次 ffmpeg 流式合成与编码参数 */
export function buildFfmpegEncodeArgs(opts: {
  readonly backdropPath: string;
  readonly framesDir: string;
  readonly layout: ResolvedLayout;
  readonly fps: number;
  readonly crf: number;
  readonly preset: EncoderPreset;
  readonly format: ReelFormat;
  readonly outputPath: string;
}): string[] {
  const {
    backdropPath,
    framesDir,
    layout,
    fps,
    crf,
    preset,
    format,
    outputPath,
  } = opts;
  const textPattern = join(framesDir, 'frame-text-%05d.png');
  const cursorPattern = join(framesDir, 'frame-cursor-%05d.png');

  const baseInputs = [
    '-hide_banner',
    '-loglevel',
    'error',
    '-nostdin',
    '-y',
    '-loop',
    '1',
    '-framerate',
    String(fps),
    '-i',
    backdropPath,
    '-framerate',
    String(fps),
    '-start_number',
    '1',
    '-i',
    textPattern,
    '-framerate',
    String(fps),
    '-start_number',
    '1',
    '-i',
    cursorPattern,
  ];

  const overlayChain = `[0:v][1:v]overlay=${layout.contentLeft}:${layout.contentTop}:shortest=1[bg];[bg][2:v]overlay=${layout.contentLeft}:${layout.contentTop}:shortest=1`;

  if (format === 'mp4') {
    return [
      ...baseInputs,
      '-filter_complex',
      `${overlayChain},scale=out_color_matrix=bt709:out_range=tv,setsar=1,fps=${fps}/1[v]`,
      '-map',
      '[v]',
      '-c:v',
      'libx264',
      '-preset',
      preset,
      '-crf',
      String(crf),
      '-pix_fmt',
      'yuv420p',
      '-movflags',
      '+faststart',
      '-x264-params',
      'colorprim=bt709:transfer=bt709:colormatrix=bt709',
      '-an',
      outputPath,
    ];
  }

  if (format === 'webm') {
    const vp9Crf = Math.min(63, Math.max(12, crf + 10));
    return [
      ...baseInputs,
      '-filter_complex',
      `${overlayChain},scale=out_color_matrix=bt709:out_range=tv,setsar=1,fps=${fps}/1[v]`,
      '-map',
      '[v]',
      '-c:v',
      'libvpx-vp9',
      '-crf',
      String(vp9Crf),
      '-b:v',
      '0',
      '-row-mt',
      '1',
      '-pix_fmt',
      'yuv420p',
      '-an',
      outputPath,
    ];
  }

  return [
    ...baseInputs,
    '-filter_complex',
    `${overlayChain},fps=${fps}/1,split[s0][s1];[s0]palettegen=max_colors=256:stats_mode=diff[p];[s1][p]paletteuse=dither=sierra2_4a:diff_mode=rectangle[v]`,
    '-map',
    '[v]',
    '-loop',
    '0',
    outputPath,
  ];
}

function parseFrameRate(raw: unknown): number | null {
  if (typeof raw !== 'string' || !raw.includes('/')) return null;
  const [numStr, denStr] = raw.split('/');
  const num = Number(numStr);
  const den = Number(denStr);
  if (!Number.isFinite(num) || !Number.isFinite(den) || den === 0) return null;
  return Math.round((num / den) * 100) / 100;
}

interface ParsedProbeMeta {
  readonly width?: number;
  readonly height?: number;
  readonly fps?: number;
  readonly durationSec?: number;
  readonly codec?: string;
  readonly pixFmt?: string;
}

function parseProbeJson(rawStdout: string): ParsedProbeMeta {
  try {
    const parsed = JSON.parse(rawStdout) as {
      streams?: Array<Record<string, unknown>>;
      format?: Record<string, unknown>;
    };
    const stream = parsed.streams?.[0];
    const parsedFps = stream ? parseFrameRate(stream.r_frame_rate) : null;
    const rawDur = parsed.format?.duration;
    const numDur =
      typeof rawDur === 'string' || typeof rawDur === 'number'
        ? Number(rawDur)
        : Number.NaN;
    const durationSec =
      Number.isFinite(numDur) && numDur > 0
        ? Math.round(numDur * 1000) / 1000
        : undefined;

    return {
      ...(typeof stream?.width === 'number' ? { width: stream.width } : {}),
      ...(typeof stream?.height === 'number' ? { height: stream.height } : {}),
      ...(parsedFps !== null ? { fps: parsedFps } : {}),
      ...(durationSec !== undefined ? { durationSec } : {}),
      ...(typeof stream?.codec_name === 'string'
        ? { codec: stream.codec_name }
        : {}),
      ...(typeof stream?.pix_fmt === 'string'
        ? { pixFmt: stream.pix_fmt }
        : {}),
    };
  } catch {
    return {};
  }
}

export function probeOutputArtifact(opts: {
  readonly ffprobeBin: string | null;
  readonly target: OutputTargetPlan;
  readonly fallbackLayout: ResolvedLayout;
  readonly fallbackFps: number;
  readonly cwd: string;
  readonly env: NodeJS.ProcessEnv;
  readonly exec: NonNullable<ReelDeps['exec']>;
}): OutputArtifactInfo {
  const { ffprobeBin, target, fallbackLayout, fallbackFps, cwd, env, exec } =
    opts;
  const sizeBytes = existsSync(target.path) ? statSync(target.path).size : 0;

  let meta: ParsedProbeMeta = {};
  if (ffprobeBin) {
    const res = exec(
      ffprobeBin,
      [
        '-v',
        'error',
        '-select_streams',
        'v:0',
        '-show_entries',
        'stream=width,height,r_frame_rate,codec_name,pix_fmt:format=duration',
        '-of',
        'json',
        target.path,
      ],
      { cwd, env, timeoutMs: 15_000 },
    );
    if (res.status === 0 && res.stdout.trim()) {
      meta = parseProbeJson(res.stdout);
    }
  }

  return {
    path: target.path,
    format: target.format,
    sizeBytes,
    width: meta.width ?? fallbackLayout.canvasWidth,
    height: meta.height ?? fallbackLayout.canvasHeight,
    fps: meta.fps ?? fallbackFps,
    durationSec: meta.durationSec ?? null,
    codec: meta.codec ?? null,
    pixFmt: meta.pixFmt ?? null,
  };
}

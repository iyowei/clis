import { readFile, readdir, stat } from 'node:fs/promises';
import { availableParallelism } from 'node:os';
import { basename, extname, join, relative, resolve } from 'node:path';
import { performance } from 'node:perf_hooks';

import { normalizeBufferOptions, slimBuffer } from './codecs.ts';
import { SlimError } from './errors.ts';
import {
  type TargetPair,
  assertUniqueOutputTargets,
  pathKey,
  writeFileAtomic,
} from './file-io.ts';
import type {
  NormalizedSlimOptions,
  SlimFileResult,
  SlimLocale,
  SlimOptions,
  SlimResult,
  SlimVariantFileResult,
} from './types.ts';

/** 单个输入图片文件体积上限 (字节), 防止超大/非图像输入一次性读入内存 OOM */
export const MAX_INPUT_BYTES = 128 * 1024 * 1024;

export const DEFAULT_IMAGE_EXTENSIONS: ReadonlySet<string> = new Set([
  '.png',
  '.jpg',
  '.jpeg',
  '.webp',
  '.avif',
]);

const SIDECAR_EXTS = ['.avif', '.webp'] as const;

function msg(locale: SlimLocale, zh: string, en: string): string {
  return locale === 'zh' ? zh : en;
}

export function normalizeSlimOptions(
  options: SlimOptions = {},
): NormalizedSlimOptions {
  const base = normalizeBufferOptions(options);
  const defaultConcurrency = Math.min(4, Math.max(1, availableParallelism()));
  const concurrency = options.concurrency ?? defaultConcurrency;
  if (
    !Number.isFinite(concurrency) ||
    !Number.isInteger(concurrency) ||
    concurrency < 1 ||
    concurrency > 64
  ) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        base.locale,
        `参数 concurrency 必须为 1..64 的整数，收到: ${String(concurrency)}`,
        `Option concurrency must be an integer in 1..64, got: ${String(concurrency)}`,
      ),
    );
  }
  const out =
    options.out !== undefined && options.out.trim() !== ''
      ? options.out.trim()
      : undefined;

  return {
    ...base,
    out,
    recursive: options.recursive ?? true,
    dryRun: options.dryRun === true,
    concurrency,
  };
}

function isSidecarOfBaseImage(
  filePath: string,
  allFiles: ReadonlySet<string>,
): boolean {
  for (const suffix of SIDECAR_EXTS) {
    if (filePath.endsWith(suffix)) {
      const base = filePath.slice(0, -suffix.length);
      if (allFiles.has(base)) {
        return true;
      }
    }
  }
  return false;
}

async function scanImageFiles(
  dir: string,
  recursive: boolean,
  out: string[],
): Promise<void> {
  const entries = await readdir(dir, { withFileTypes: true });
  for (const entry of entries) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (recursive) {
        await scanImageFiles(full, true, out);
      }
    } else if (entry.isFile()) {
      const ext = extname(entry.name).toLowerCase();
      if (DEFAULT_IMAGE_EXTENSIONS.has(ext)) {
        out.push(full);
      }
    }
  }
}

async function resolveOutIsDirectory(
  outPath: string,
  multipleTargets: boolean,
  hasDirInput: boolean,
): Promise<boolean> {
  if (multipleTargets || hasDirInput) return true;
  if (outPath.endsWith('/') || outPath.endsWith('\\')) return true;
  try {
    return (await stat(outPath)).isDirectory();
  } catch {
    return false;
  }
}

async function collectTargets(
  inputs: readonly string[],
  opts: NormalizedSlimOptions,
): Promise<TargetPair[]> {
  if (inputs.length === 0) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        opts.locale,
        '请提供至少一个图片文件或目录路径',
        'At least one image file or directory path is required',
      ),
    );
  }

  const inputInfos: Array<{ abs: string; isDir: boolean }> = [];
  for (const rawInput of inputs) {
    const abs = resolve(rawInput);
    let info;
    try {
      info = await stat(abs);
    } catch (error) {
      throw new SlimError(
        'NOT_FOUND',
        msg(
          opts.locale,
          `路径不存在: ${rawInput}`,
          `Path not found: ${rawInput}`,
        ),
        { cause: error },
      );
    }
    if (!info.isFile() && !info.isDirectory()) {
      throw new SlimError(
        'INVALID_ARGUMENT',
        msg(
          opts.locale,
          `不支持的路径类型（仅支持文件或目录）: ${rawInput}`,
          `Unsupported path type (expected file or directory): ${rawInput}`,
        ),
      );
    }
    inputInfos.push({ abs, isDir: info.isDirectory() });
  }

  const hasDirInput = inputInfos.some((i) => i.isDir);
  const discovered: Array<{ input: string; rootDir?: string }> = [];
  const seen = new Set<string>();

  for (const item of inputInfos) {
    if (item.isDir) {
      const rawFiles: string[] = [];
      await scanImageFiles(item.abs, opts.recursive, rawFiles);
      const fileSet = new Set(rawFiles);
      rawFiles.sort((a, b) => a.localeCompare(b));
      for (const file of rawFiles) {
        if (isSidecarOfBaseImage(file, fileSet)) continue;
        const key = pathKey(file);
        if (seen.has(key)) continue;
        seen.add(key);
        discovered.push({ input: file, rootDir: item.abs });
      }
    } else {
      const key = pathKey(item.abs);
      if (!seen.has(key)) {
        seen.add(key);
        discovered.push({ input: item.abs });
      }
    }
  }

  let pairs: TargetPair[];
  if (opts.out === undefined) {
    pairs = discovered.map((d) => ({ input: d.input, output: d.input }));
  } else {
    const outAbs = resolve(opts.out);
    const outIsDir = await resolveOutIsDirectory(
      opts.out,
      discovered.length > 1 || inputs.length > 1,
      hasDirInput,
    );
    pairs = outIsDir
      ? discovered.map((d) => {
          const rel =
            d.rootDir !== undefined
              ? relative(d.rootDir, d.input)
              : basename(d.input);
          return { input: d.input, output: join(outAbs, rel) };
        })
      : discovered.map((d) => ({ input: d.input, output: outAbs }));
  }
  return assertUniqueOutputTargets(pairs, opts.locale);
}

async function runWithConcurrency<T, R>(
  items: readonly T[],
  limit: number,
  worker: (item: T) => Promise<R>,
): Promise<R[]> {
  const results = Array.from<R>({ length: items.length });
  let nextIdx = 0;
  const count = Math.min(Math.max(1, limit), items.length);
  await Promise.all(
    Array.from({ length: count }, async () => {
      while (nextIdx < items.length) {
        const current = nextIdx;
        nextIdx += 1;
        results[current] = await worker(items[current]!);
      }
    }),
  );
  return results;
}

/** 压缩单个图片文件并落盘（支持就地原子写回、指定输出路径、`dryRun` 与三阶变体） */
export async function slimFile(
  inputPath: string,
  options: SlimOptions = {},
): Promise<SlimFileResult> {
  const opts = normalizeSlimOptions(options);
  const absInput = resolve(inputPath);
  let absOutput = absInput;
  if (opts.out !== undefined) {
    absOutput = (await resolveOutIsDirectory(opts.out, false, false))
      ? join(resolve(opts.out), basename(absInput))
      : resolve(opts.out);
  }
  return processOnePair({ input: absInput, output: absOutput }, opts);
}

async function processOnePair(
  pair: TargetPair,
  opts: NormalizedSlimOptions,
): Promise<SlimFileResult> {
  let inputStat;
  try {
    inputStat = await stat(pair.input);
  } catch (error) {
    throw new SlimError(
      'IO_ERROR',
      msg(
        opts.locale,
        `读取文件失败 (${pair.input}): ${error instanceof Error ? error.message : String(error)}`,
        `Failed to read file (${pair.input}): ${error instanceof Error ? error.message : String(error)}`,
      ),
      { cause: error },
    );
  }
  if (!inputStat.isFile()) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        opts.locale,
        `输入不是普通文件: ${pair.input}`,
        `Input is not a regular file: ${pair.input}`,
      ),
    );
  }
  if (inputStat.size > MAX_INPUT_BYTES) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        opts.locale,
        `输入图片过大 (上限 ${MAX_INPUT_BYTES / 1024 / 1024} MiB, 实际 ${inputStat.size} 字节): ${pair.input}`,
        `Input image is too large (limit ${MAX_INPUT_BYTES / 1024 / 1024} MiB, got ${inputStat.size} bytes): ${pair.input}`,
      ),
    );
  }
  let raw: Buffer;
  try {
    raw = await readFile(pair.input);
  } catch (error) {
    throw new SlimError(
      'IO_ERROR',
      msg(
        opts.locale,
        `读取文件失败 (${pair.input}): ${error instanceof Error ? error.message : String(error)}`,
        `Failed to read file (${pair.input}): ${error instanceof Error ? error.message : String(error)}`,
      ),
      { cause: error },
    );
  }
  if (raw.length > MAX_INPUT_BYTES) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        opts.locale,
        `输入图片过大 (上限 ${MAX_INPUT_BYTES / 1024 / 1024} MiB, 实际 ${raw.length} 字节): ${pair.input}`,
        `Input image is too large (limit ${MAX_INPUT_BYTES / 1024 / 1024} MiB, got ${raw.length} bytes): ${pair.input}`,
      ),
    );
  }

  const res = await slimBuffer(raw, opts);
  const inPlace = pathKey(pair.input) === pathKey(pair.output);
  let written = false;

  if (!opts.dryRun) {
    if (res.optimized || !inPlace) {
      let targetMode = inPlace ? inputStat.mode % 0o10000 : 0o644;
      if (!inPlace) {
        try {
          targetMode = (await stat(pair.output)).mode % 0o10000;
        } catch {
          // 新输出文件沿用常规 0644
        }
      }
      try {
        await writeFileAtomic(pair.output, res.data, targetMode);
        written = true;
      } catch (error) {
        throw new SlimError(
          'IO_ERROR',
          msg(
            opts.locale,
            `写入文件失败 (${pair.output}): ${error instanceof Error ? error.message : String(error)}`,
            `Failed to write file (${pair.output}): ${error instanceof Error ? error.message : String(error)}`,
          ),
          { cause: error },
        );
      }
    }
  }

  const variants: {
    avif?: SlimVariantFileResult;
    webp?: SlimVariantFileResult;
  } = {};

  for (const key of ['webp', 'avif'] as const) {
    const variant = res.variants[key];
    if (!variant) continue;
    const variantPath = `${pair.output}.${variant.format}`;
    let variantWritten = false;
    if (!opts.dryRun) {
      try {
        await writeFileAtomic(variantPath, variant.data);
        variantWritten = true;
      } catch (error) {
        throw new SlimError(
          'IO_ERROR',
          msg(
            opts.locale,
            `写入衍生文件失败 (${variantPath}): ${error instanceof Error ? error.message : String(error)}`,
            `Failed to write variant (${variantPath}): ${error instanceof Error ? error.message : String(error)}`,
          ),
          { cause: error },
        );
      }
    }
    variants[key] = {
      format: variant.format,
      output: variantPath,
      bytes: variant.bytes,
      lossless: variant.lossless,
      written: variantWritten,
      ...(variant.verified !== undefined ? { verified: variant.verified } : {}),
    };
  }

  return {
    input: pair.input,
    output: pair.output,
    format: res.format,
    rawBytes: res.rawBytes,
    outputBytes: res.outputBytes,
    savedBytes: res.savedBytes,
    savedRatio: res.savedRatio,
    optimized: res.optimized,
    written,
    lossless: res.lossless,
    progressive: res.progressive,
    ...(res.verified !== undefined ? { verified: res.verified } : {}),
    variants,
    elapsedMs: res.elapsedMs,
  };
}

/**
 * 批量压缩图片文件与目录（默认 100% 数学像素级无损，支持并发、递归、`--variants` 与 `--verify`）。
 */
export async function slim(
  inputs: string | readonly string[],
  options: SlimOptions = {},
): Promise<SlimResult> {
  const startedAt = performance.now();
  const opts = normalizeSlimOptions(options);
  const inputList = typeof inputs === 'string' ? [inputs] : [...inputs];
  const pairs = await collectTargets(inputList, opts);

  // 文件级并发同时受 CPU 核数约束（每文件最多多路原生编码器, 再由 codecs 全局编码器信号量限流）
  const fileConcurrencyBudget = Math.max(
    1,
    Math.floor(availableParallelism() / 2),
  );
  const effectiveConcurrency = Math.min(
    opts.concurrency,
    fileConcurrencyBudget,
  );

  const files = await runWithConcurrency(pairs, effectiveConcurrency, (pair) =>
    processOnePair(pair, opts),
  );

  let optimized = 0;
  let written = 0;
  let avifWritten = 0;
  let webpWritten = 0;
  let rawBytes = 0;
  let outputBytes = 0;
  let avifBytes = 0;
  let webpBytes = 0;

  for (const f of files) {
    if (f.optimized) optimized += 1;
    if (f.written) written += 1;
    rawBytes += f.rawBytes;
    outputBytes += f.outputBytes;
    if (f.variants.avif) {
      avifWritten += 1;
      avifBytes += f.variants.avif.bytes;
    }
    if (f.variants.webp) {
      webpWritten += 1;
      webpBytes += f.variants.webp.bytes;
    }
  }

  const savedBytes = rawBytes - outputBytes;
  const savedRatio = rawBytes > 0 ? savedBytes / rawBytes : 0;

  return {
    ok: true,
    mode: opts.mode,
    summary: {
      scanned: files.length,
      optimized,
      unchanged: files.length - optimized,
      written,
      avifWritten,
      webpWritten,
      rawBytes,
      outputBytes,
      savedBytes,
      savedRatio,
      avifBytes,
      webpBytes,
      verified: opts.verify,
      dryRun: opts.dryRun,
      elapsedMs: performance.now() - startedAt,
    },
    files,
  };
}

/**
 * 图像原生引擎按需加载器（sharp / @napi-rs/image）与全局并发编码器信号量。
 * 首次真正需要编解码时才动态 import 原生绑定, 避免 `--version` / `--help` 等冷路径加载重型模块。
 */
import { availableParallelism } from 'node:os';

import type { PngRowFilter as NapiPngRowFilter } from '@napi-rs/image';

type NapiImageNamespace = typeof import('@napi-rs/image');
export type NapiImageModule = NapiImageNamespace;
export type SharpFactory = Awaited<typeof import('sharp')>['default'];

/** 全进程并发原生编码器上限 (按 CPU 核数钳制, 防并发文件 × 多候选编码器叠加爆内存/争抢 CPU) */
const MAX_ENCODER_CONCURRENCY = Math.max(1, availableParallelism());
let activeEncoders = 0;
const encoderWaiters: Array<() => void> = [];

/** 以全进程信号量限流执行单次原生编码/解码任务 */
export async function withEncoderSlot<T>(work: () => Promise<T>): Promise<T> {
  if (activeEncoders >= MAX_ENCODER_CONCURRENCY) {
    await new Promise<void>((resolve) => {
      encoderWaiters.push(resolve);
    });
  } else {
    activeEncoders += 1;
  }
  try {
    return await work();
  } finally {
    const next = encoderWaiters.shift();
    if (next !== undefined) next();
    else activeEncoders -= 1;
  }
}

/** 读取 @napi-rs/image 的全 5 种 PNG 行滤波器枚举序列 */
export function pngRowFilters(mod: NapiImageModule): NapiPngRowFilter[] {
  return [
    mod.PngRowFilter.None,
    mod.PngRowFilter.Sub,
    mod.PngRowFilter.Up,
    mod.PngRowFilter.Average,
    mod.PngRowFilter.Paeth,
  ];
}

let sharpPromise: Promise<SharpFactory> | undefined;
let napiImagePromise: Promise<NapiImageModule> | undefined;
let sharpLoaded = false;
let napiImageLoaded = false;

/** 按需加载并缓存 sharp 默认工厂 */
export async function loadSharp(): Promise<SharpFactory> {
  sharpPromise ??= import('sharp').then((m) => m.default);
  try {
    const sharp = await sharpPromise;
    sharpLoaded = true;
    return sharp;
  } catch (error) {
    sharpPromise = undefined;
    throw error;
  }
}

/** 按需加载并缓存 @napi-rs/image 原生模块 */
export async function loadNapiImage(): Promise<NapiImageModule> {
  napiImagePromise ??= import('@napi-rs/image');
  try {
    const mod = await napiImagePromise;
    napiImageLoaded = true;
    return mod;
  } catch (error) {
    napiImagePromise = undefined;
    throw error;
  }
}

/** 测试/诊断用: 是否已加载 sharp */
export function isSharpLoaded(): boolean {
  return sharpLoaded;
}

/** 测试/诊断用: 是否已加载 @napi-rs/image */
export function isNapiImageLoaded(): boolean {
  return napiImageLoaded;
}

/** 测试用: 重置按需加载缓存（生产代码不调用） */
export function resetEngineLoaderForTest(): void {
  sharpPromise = undefined;
  napiImagePromise = undefined;
  sharpLoaded = false;
  napiImageLoaded = false;
}

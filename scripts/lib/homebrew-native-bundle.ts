/**
 * 带原生预编译依赖的离线捆绑包装配辅助 (`homebrew.nativeScopes`, 如 `watermark` 的 sharp `@img/*`)。
 *
 * 每个 Homebrew 目标平台 (macOS / Linux × arm64 / x64, Linux 仅 glibc) 各装配一份捆绑包:
 * 以 `bun install --os --cpu [--libc]` 交叉补装, 只含本平台的预编译包, 用户只下载自己那份
 * (公式侧见 `homebrew-platform-assets.ts`)。本模块提供目标平台清单与装配期的两项校验 / 清理。
 */
import { existsSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

export interface NativeTarget {
  os: 'darwin' | 'linux';
  cpu: 'arm64' | 'x64';
  /** 仅 Linux 需要 (Homebrew on Linux 为 glibc) */
  libc?: 'glibc';
}

export const HOMEBREW_NATIVE_TARGETS: readonly NativeTarget[] = [
  { os: 'darwin', cpu: 'arm64' },
  { os: 'darwin', cpu: 'x64' },
  { os: 'linux', cpu: 'x64', libc: 'glibc' },
  { os: 'linux', cpu: 'arm64', libc: 'glibc' },
];

function readStringArray(value: unknown): string[] {
  return Array.isArray(value)
    ? value.filter((v): v is string => typeof v === 'string')
    : [];
}

/**
 * 递归删除 `binding.gyp`: 依赖 (如 sharp) 随包附带的源码构建回退脚本, 本流程以 `--ignore-scripts` 补装预编译包、
 * 永不触发 node-gyp, 留着只会让「零原生构建脚本」审计失真, 故在审计前剔除。
 */
export function stripBindingGyp(dir: string): number {
  let removed = 0;
  for (const ent of readdirSync(dir, { withFileTypes: true })) {
    const abs = join(dir, ent.name);
    if (ent.isDirectory()) {
      removed += stripBindingGyp(abs);
    } else if (ent.isFile() && ent.name.toLowerCase() === 'binding.gyp') {
      rmSync(abs, { force: true });
      removed += 1;
    }
  }
  return removed;
}

/** 校验 `nmDir` 下 `scopes` 内至少有一个 `os` / `cpu` 与 `target` 精确匹配的预编译包 (防 `--os` / `--cpu` 被静默忽略) */
export function assertTargetHasNative(
  nmDir: string,
  scopes: readonly string[],
  target: NativeTarget,
): void {
  for (const scope of scopes) {
    const scopeDir = join(nmDir, scope);
    if (!existsSync(scopeDir)) continue;
    for (const ent of readdirSync(scopeDir, { withFileTypes: true })) {
      if (!ent.isDirectory()) continue;
      try {
        const pkg = JSON.parse(
          readFileSync(join(scopeDir, ent.name, 'package.json'), 'utf8'),
        ) as { os?: unknown; cpu?: unknown };
        if (
          readStringArray(pkg.os).includes(target.os) &&
          readStringArray(pkg.cpu).includes(target.cpu)
        ) {
          return;
        }
      } catch {
        // 非包目录或损坏的 package.json: 忽略
      }
    }
  }
  throw new Error(
    `原生捆绑包缺少目标平台 ${target.os}-${target.cpu} 的预编译包 (scope: ${scopes.join(', ')})`,
  );
}

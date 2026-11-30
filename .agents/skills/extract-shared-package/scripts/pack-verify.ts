/**
 * 共享库构建产物打包可达性干跑验证器:
 * 优先执行 `npm pack --dry-run --json --ignore-scripts --no-update-notifier`;
 * 在无 npm 或隔离 HOME 导致 shim 不可用时自动回退至 `bun pm pack --dry-run --ignore-scripts`。
 */
import { spawnSync } from 'node:child_process';

function collectPackedPaths(pkgAbs: string): {
  files: string[] | null;
  error?: string;
} {
  const npmRes = spawnSync(
    'npm',
    ['pack', '--dry-run', '--json', '--ignore-scripts', '--no-update-notifier'],
    {
      cwd: pkgAbs,
      encoding: 'utf8',
      shell: process.platform === 'win32',
      timeout: 60_000,
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, NO_UPDATE_NOTIFIER: '1' },
    },
  );
  if (npmRes.status === 0) {
    try {
      const parsed = JSON.parse(npmRes.stdout) as Array<{
        files?: Array<{ path?: string }>;
      }>;
      return {
        files: (parsed[0]?.files ?? [])
          .map((f) => f.path)
          .filter((p): p is string => typeof p === 'string'),
      };
    } catch {
      return { files: null, error: 'npm pack --dry-run JSON 输出解析失败' };
    }
  }
  const bunRes = spawnSync(
    'bun',
    ['pm', 'pack', '--dry-run', '--ignore-scripts'],
    {
      cwd: pkgAbs,
      encoding: 'utf8',
      timeout: 60_000,
      stdio: ['ignore', 'pipe', 'pipe'],
    },
  );
  if (bunRes.status === 0) {
    const combined = `${bunRes.stdout ?? ''}\n${bunRes.stderr ?? ''}`;
    const files: string[] = [];
    for (const m of combined.matchAll(/^\s*packed\s+\S+\s+(.+?)\s*$/gm)) {
      if (m[1]) files.push(m[1].replaceAll('\\', '/'));
    }
    return { files };
  }
  const errMsg = (
    npmRes.error?.message ??
    npmRes.stderr ??
    bunRes.error?.message ??
    bunRes.stderr ??
    ''
  ).trim();
  return { files: null, error: `npm/bun pack --dry-run 执行失败: ${errMsg}` };
}

export function verifyNpmPackDryRun(
  pkgAbs: string,
  pkgDirRel: string,
  violations: string[],
): void {
  const { files: packed, error } = collectPackedPaths(pkgAbs);
  if (packed === null) {
    violations.push(`${pkgDirRel} ${error ?? 'pack --dry-run 失败'}`);
    return;
  }
  const hasJs = packed.some((p) => p.startsWith('dist/') && p.endsWith('.js'));
  const hasDts = packed.some(
    (p) => p.startsWith('dist/') && p.endsWith('.d.ts'),
  );
  if (!hasJs || !hasDts) {
    violations.push(
      `${pkgDirRel} npm pack --dry-run 产物缺少 dist/*.js 或 dist/*.d.ts (实际打包: ${packed.join(', ')})`,
    );
  }
}

/**
 * 共享库构建产物打包可达性干跑验证器:
 * 优先执行 `npm pack --dry-run --json --ignore-scripts --no-update-notifier`;
 * 在无 npm 或隔离 HOME 导致 shim 不可用时自动回退至 `bun pm pack --dry-run --ignore-scripts`。
 */
import { spawnSync } from 'node:child_process';

function firstNonEmpty(...parts: Array<string | undefined>): string {
  for (const part of parts) {
    const trimmed = part?.trim() ?? '';
    if (trimmed !== '') return trimmed;
  }
  return '';
}

export function parseNpmPackJson(stdout: string): {
  files: string[] | null;
  error?: string;
} {
  try {
    const parsed = JSON.parse(stdout) as unknown;
    if (!Array.isArray(parsed) || parsed.length === 0) {
      return { files: null, error: 'npm pack --dry-run JSON 输出非非空数组' };
    }
    const first = parsed[0] as { files?: unknown } | null;
    if (
      first === null ||
      typeof first !== 'object' ||
      !Array.isArray(first.files)
    ) {
      return { files: null, error: 'npm pack --dry-run JSON 缺少 files 数组' };
    }
    return {
      files: first.files
        .map((f) =>
          f !== null && typeof f === 'object'
            ? (f as { path?: unknown }).path
            : undefined,
        )
        .filter((p): p is string => typeof p === 'string')
        .map((p) => p.replaceAll('\\', '/').replace(/^\.\//, '')),
    };
  } catch {
    return { files: null, error: 'npm pack --dry-run JSON 输出解析失败' };
  }
}

function collectPackedPaths(pkgAbs: string): {
  files: string[] | null;
  error?: string;
} {
  let npmErr = '';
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
    const parsed = parseNpmPackJson(npmRes.stdout ?? '');
    if (parsed.files !== null) return { files: parsed.files };
    npmErr = parsed.error ?? 'npm pack --dry-run JSON 解析失败';
  } else {
    npmErr = firstNonEmpty(
      npmRes.error?.message,
      npmRes.stderr,
      npmRes.stdout,
      `exit ${npmRes.status}`,
    );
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
      if (m[1]) files.push(m[1].replaceAll('\\', '/').replace(/^\.\//, ''));
    }
    return { files };
  }
  const bunErr = firstNonEmpty(
    bunRes.error?.message,
    bunRes.stderr,
    bunRes.stdout,
    `exit ${bunRes.status}`,
  );
  const details = [
    npmErr !== '' ? `npm: ${npmErr}` : '',
    bunErr !== '' ? `bun: ${bunErr}` : '',
  ]
    .filter((d) => d !== '')
    .join('; ');
  return {
    files: null,
    error: `npm/bun pack --dry-run 执行失败: ${details || '未知错误'}`,
  };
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

/**
 * 静态路径特征表 (临时执行器与五大全局包管理器标准目录, 全 OS 折叠小写形态)。
 */
import {
  type EphemeralRunner,
  type InstallOrigin,
  type PackageManager,
  type ProjectPackageManager,
} from './detect.ts';

export const EPHEMERAL_PATH_RULES: readonly (readonly [
  EphemeralRunner,
  readonly string[],
  string,
])[] = [
  ['npx', ['/_npx/'], '位于 npx 临时缓存目录 (_npx)'],
  ['bunx', ['/bunx-'], '位于 bunx 临时执行目录'],
  [
    'pnpm-dlx',
    ['/pnpm/dlx/', '/pnpm-cache/dlx/', '/pnpm-dlx/'],
    '位于 pnpm dlx 临时缓存目录',
  ],
  ['deno', ['/deno/npm/'], '位于 Deno npm 缓存目录 (/deno/npm/)'],
];

/** 各包管理器标准全局路径片段表 (全 OS 折叠小写形态) */
export const GLOBAL_PATH_SIGNATURES: readonly (readonly [
  PackageManager,
  readonly string[],
  string,
])[] = [
  [
    'volta',
    ['/.volta/tools/', '/volta/tools/', '/.volta/bin/', '/volta/bin/'],
    '命中 Volta 全局工具安装目录',
  ],
  [
    'bun',
    ['/.bun/install/global/', '/.bun/bin/'],
    '命中 Bun 全局安装目录 (~/.bun)',
  ],
  [
    'pnpm',
    [
      '/pnpm/global/',
      '/library/pnpm/global/',
      '/.local/share/pnpm/global/',
      '/appdata/local/pnpm/global/',
      '/pnpm-global/',
    ],
    '命中 pnpm 全局安装目录',
  ],
  [
    'yarn',
    [
      '/.config/yarn/global/',
      '/yarn/data/global/',
      '/yarn/config/global/',
      '/yarn/global/',
      '/.yarn/global/',
    ],
    '命中 Yarn 全局安装目录',
  ],
  [
    'npm',
    [
      '/appdata/roaming/npm/node_modules/',
      '/usr/local/lib/node_modules/',
      '/usr/lib/node_modules/',
      '/opt/homebrew/lib/node_modules/',
      '/.nvm/versions/node/',
      '/nvm4w/',
      '/fnm/node-versions/',
      '/.fnm/node-versions/',
      '/fnm_multishells/',
      '/.asdf/installs/nodejs/',
      '/.local/share/mise/installs/node/',
      '/.mise/installs/node/',
      '/mise/installs/node/',
      '/.nodenv/versions/',
      '/.n/lib/node_modules/',
      '/program files/nodejs/node_modules/',
      '/scoop/apps/nodejs/',
    ],
    '命中 npm 全局安装目录',
  ],
];

/** 检查是否命中临时一次性运行目录 (npx / bunx / pnpm dlx / yarn dlx / deno) */
export function detectEphemeralOrigin(
  candidates: readonly string[],
  packageRoot: string,
): InstallOrigin | null {
  for (const p of candidates) {
    for (const [runner, markers, reason] of EPHEMERAL_PATH_RULES) {
      if (markers.some((m) => p.includes(m))) {
        return { kind: 'ephemeral', runner, reason, packageRoot };
      }
    }
    if (
      (p.includes('/xfs-') && p.includes('/dlx-')) ||
      (p.includes('/berry/cache/') && p.includes('/dlx'))
    ) {
      return {
        kind: 'ephemeral',
        runner: 'yarn-dlx',
        reason: '位于 yarn dlx 临时执行目录',
        packageRoot,
      };
    }
  }
  return null;
}

/** 依据各 OS 标准全局路径特征匹配 (外层按候选优先级, 内层遍历各 PM) */
export function detectFromStandardPaths(
  candidates: readonly string[],
  packageRoot: string,
): InstallOrigin | null {
  for (const rawCandidate of candidates) {
    const candidate = rawCandidate.toLowerCase();
    for (const [pm, markers, reason] of GLOBAL_PATH_SIGNATURES) {
      if (markers.some((marker) => candidate.includes(marker))) {
        return { kind: 'global', pm, reason, packageRoot };
      }
    }
  }
  return null;
}

/** 按项目根目录锁文件推导推荐包管理器 */
export function detectProjectPm(
  projectDir: string,
  pathExists: (path: string) => boolean,
  joinPath: (base: string, ...parts: string[]) => string,
): ProjectPackageManager {
  if (
    pathExists(joinPath(projectDir, 'bun.lock')) ||
    pathExists(joinPath(projectDir, 'bun.lockb'))
  ) {
    return 'bun';
  }
  if (pathExists(joinPath(projectDir, 'pnpm-lock.yaml'))) return 'pnpm';
  if (pathExists(joinPath(projectDir, 'yarn.lock'))) return 'yarn';
  return 'npm';
}

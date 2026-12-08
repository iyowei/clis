import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { resolveNpmCommand } from './lib/release-verify.ts';
import { REPO_ROOT } from './lint-doc-shared.ts';
import {
  checkLockfileConsistency,
  checkReleaseNpmIsolation,
} from './lint-lockfile.ts';

const tmpDirs: string[] = [];

function makeWorkspace(): string {
  const root = mkdtempSync(join(tmpdir(), 'lint-lockfile-'));
  tmpDirs.push(root);
  writeFileSync(
    join(root, 'package.json'),
    JSON.stringify(
      {
        name: 'demo-root',
        private: true,
        workspaces: ['packages/*'],
      },
      null,
      2,
    ),
  );
  mkdirSync(join(root, 'packages', 'alpha'), { recursive: true });
  writeFileSync(
    join(root, 'packages', 'alpha', 'package.json'),
    JSON.stringify(
      {
        name: '@demo/alpha',
        version: '1.0.0',
        bin: { alpha: 'bin/alpha.mjs' },
      },
      null,
      2,
    ),
  );
  return root;
}

function runBunInstall(cwd: string): void {
  const res = spawnSync('bun', ['install'], {
    cwd,
    encoding: 'utf8',
    timeout: 30_000,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (res.status !== 0) {
    throw new Error(
      `bun install failed: status=${String(res.status)} err=${res.error?.message ?? ''} stderr=${res.stderr ?? ''}`,
    );
  }
}

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    });
  }
}, 30_000);

describe('lint-lockfile 锁文件一致性闸门', () => {
  test('真实仓库 bun.lock 与全部工作区 package.json 一致', () => {
    expect(checkLockfileConsistency(REPO_ROOT)).toEqual([]);
  });

  test('缺失或损坏 bun.lock 均检出错误', () => {
    const root = makeWorkspace();
    expect(checkLockfileConsistency(root)[0]?.field).toBe('bun.lock');

    writeFileSync(join(root, 'bun.lock'), '{ invalid jsonc');
    expect(checkLockfileConsistency(root)[0]?.message).toContain('解析失败');

    writeFileSync(join(root, 'bun.lock'), '{"lockfileVersion": 2}');
    expect(checkLockfileConsistency(root)[0]?.message).toContain('workspaces');
  });

  test('真实 bun install 后零漂移, 改版本号 / 依赖 / 增删工作区即刻拦截', () => {
    const root = makeWorkspace();
    runBunInstall(root);
    expect(checkLockfileConsistency(root)).toEqual([]);

    // 1. 模拟 semantic-release 推进包版本但未刷新 bun.lock
    const alphaPkgPath = join(root, 'packages', 'alpha', 'package.json');
    writeFileSync(
      alphaPkgPath,
      JSON.stringify(
        {
          name: '@demo/alpha',
          version: '1.0.1',
          bin: { alpha: 'bin/alpha.mjs' },
          dependencies: { '@demo/beta': '1.0.0' },
        },
        null,
        2,
      ),
    );
    const driftIssues = checkLockfileConsistency(root);
    expect(driftIssues.some((i) => i.field === 'version')).toBe(true);
    expect(driftIssues.some((i) => i.field === 'dependencies.@demo/beta')).toBe(
      true,
    );

    // 2. 恢复 alpha 并新增未入锁的 beta 工作区
    writeFileSync(
      alphaPkgPath,
      JSON.stringify(
        {
          name: '@demo/alpha',
          version: '1.0.0',
          bin: { alpha: 'bin/alpha.mjs' },
        },
        null,
        2,
      ),
    );
    mkdirSync(join(root, 'packages', 'beta'), { recursive: true });
    writeFileSync(
      join(root, 'packages', 'beta', 'package.json'),
      JSON.stringify({ name: '@demo/beta', version: '1.0.0' }, null, 2),
    );
    const missingWs = checkLockfileConsistency(root);
    expect(missingWs).toEqual([
      expect.objectContaining({
        workspace: 'packages/beta',
        field: 'workspace',
      }),
    ]);

    // 3. 装入后又删掉 beta 目录, 检出 bun.lock 残留条目
    runBunInstall(root);
    expect(checkLockfileConsistency(root)).toEqual([]);
    rmSync(join(root, 'packages', 'beta'), {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    });
    const staleWs = checkLockfileConsistency(root);
    expect(staleWs).toEqual([
      expect.objectContaining({
        workspace: 'packages/beta',
        field: 'workspace',
      }),
    ]);
  }, 30_000);

  test('仓库根 .npmrc 与发布工作流均禁用 npm lockfile 与 workspaces-update, 子包 npm version 离线不触发 ETARGET', () => {
    expect(checkReleaseNpmIsolation(REPO_ROOT)).toEqual([]);

    // 负向校验: 缺失 .npmrc / 缺项 / 缺 release.yml 环境变量兜底均被静态闸门检出
    const badRoot = makeWorkspace();
    expect(checkReleaseNpmIsolation(badRoot)[0]?.field).toBe('.npmrc');
    writeFileSync(join(badRoot, '.npmrc'), 'package-lock=false\n');
    expect(checkReleaseNpmIsolation(badRoot)[0]?.message).toContain(
      'workspaces-update=false',
    );
    mkdirSync(join(badRoot, '.github', 'workflows'), { recursive: true });
    writeFileSync(
      join(badRoot, '.github', 'workflows', 'release.yml'),
      "steps:\n  - run: bunx --no-install multi-semantic-release\n    env:\n      npm_config_package_lock: 'false'\n",
    );
    const badRelIssues = checkReleaseNpmIsolation(badRoot);
    expect(
      badRelIssues.some(
        (i) =>
          i.field === '.github/workflows/release.yml' &&
          i.message.includes('npm_config_workspaces_update'),
      ),
    ).toBe(true);
    expect(
      badRelIssues.some(
        (i) =>
          i.field === '.github/workflows/release.yml' &&
          i.message.includes('--only build'),
      ),
    ).toBe(true);

    // 真实复现场景: beta 精确钉死未发布的 alpha@1.4.0, 剥离宿主 npm_config_* 并挂空 --userconfig
    // (1:1 对齐 @semantic-release/npm prepare), 验证仓库根 .npmrc 单独即可阻断 ETARGET 且零 package-lock.json
    const root = makeWorkspace();
    const npmrcText = readFileSync(join(REPO_ROOT, '.npmrc'), 'utf8');
    const emptyUserConfig = join(root, '.empty-userconfig');
    writeFileSync(join(root, '.npmrc'), npmrcText);
    writeFileSync(emptyUserConfig, '');
    writeFileSync(
      join(root, 'packages', 'alpha', 'package.json'),
      JSON.stringify({ name: '@demo/alpha', version: '1.4.0' }, null, 2),
    );
    mkdirSync(join(root, 'packages', 'beta'), { recursive: true });
    writeFileSync(
      join(root, 'packages', 'beta', 'package.json'),
      JSON.stringify(
        {
          name: '@demo/beta',
          version: '1.0.0',
          devDependencies: { '@demo/alpha': '1.4.0' },
        },
        null,
        2,
      ),
    );
    const cleanEnv: NodeJS.ProcessEnv = { NO_UPDATE_NOTIFIER: '1' };
    for (const [k, v] of Object.entries(process.env)) {
      if (!/^npm_config_/i.test(k)) cleanEnv[k] = v;
    }
    const inv = resolveNpmCommand([
      'version',
      '1.4.1',
      '--userconfig',
      emptyUserConfig,
      '--no-git-tag-version',
      '--allow-same-version',
    ]);
    const res = spawnSync(inv.command, inv.args, {
      cwd: join(root, 'packages', 'alpha'),
      env: cleanEnv,
      encoding: 'utf8',
      timeout: 20_000,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsVerbatimArguments: inv.windowsVerbatimArguments,
    });
    expect(res.status, res.stderr).toBe(0);
    expect(existsSync(join(root, 'package-lock.json'))).toBe(false);
    const updated = JSON.parse(
      readFileSync(join(root, 'packages', 'alpha', 'package.json'), 'utf8'),
    ) as { version: string };
    expect(updated.version).toBe('1.4.1');
  }, 30_000);
});

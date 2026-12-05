import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';

import { parseToolsManifest } from './lib/tools-manifest.ts';

const REPO_ROOT = resolve(import.meta.dir, '..');
const INSTALL_SH = join(REPO_ROOT, 'install.sh');
const INSTALL_PS1 = join(REPO_ROOT, 'install.ps1');
const HOMEBREW_YML = join(
  REPO_ROOT,
  '.github',
  'workflows',
  'homebrew-tap.yml',
);
const IS_WIN = process.platform === 'win32';

function sha256Hex(data: Buffer | string): string {
  return createHash('sha256').update(data).digest('hex');
}

function buildDepsTarball(
  workDir: string,
  trapOrigin: string,
): {
  tgzPath: string;
  tgzSha: string;
} {
  const pkgRoot = join(workDir, 'pkg-src', 'package');
  const binDir = join(pkgRoot, 'bin');
  const distDir = join(pkgRoot, 'dist');
  mkdirSync(binDir, { recursive: true });
  mkdirSync(distDir, { recursive: true });

  writeFileSync(
    join(binDir, 'sweep.mjs'),
    'import "../dist/cli.js";\n',
    'utf8',
  );
  writeFileSync(
    join(binDir, 'bunfig.toml'),
    'env = false\npreload = []\n',
    'utf8',
  );
  const cliCode = 'console.log("r20-ok");\n';
  writeFileSync(join(distDir, 'cli.js'), cliCode, 'utf8');
  writeFileSync(
    join(distDir, 'manifest.json'),
    `${JSON.stringify({ schemaVersion: 1, cliSha256: sha256Hex(cliCode) }, null, 2)}\n`,
    'utf8',
  );
  writeFileSync(
    join(pkgRoot, 'package.json'),
    `${JSON.stringify(
      {
        name: '@iyowei/sweep-cli',
        version: '9.9.9-r20',
        bin: { sweep: './dist/cli.js' },
        dependencies: { 'r20-probe-dep': '1.0.0' },
        optionalDependencies: { 'r20-opt': `${trapOrigin}/opt.tgz` },
        peerDependencies: { 'r20-peer': `${trapOrigin}/peer.tgz` },
        trustedDependencies: ['r20-probe-dep'],
      },
      null,
      2,
    )}\n`,
    'utf8',
  );

  const tgzPath = join(workDir, 'r20-deps.tgz');
  const pack = spawnSync(
    'tar',
    ['-czf', tgzPath, '-C', join(workDir, 'pkg-src'), 'package'],
    { encoding: 'utf8' },
  );
  if (pack.status !== 0) {
    throw new Error(`tar 构造测试归档失败: ${pack.stderr}`);
  }
  return { tgzPath, tgzSha: sha256Hex(readFileSync(tgzPath)) };
}

function findRealNodeAndNpm(): { nodeBin: string; npmBin: string } | null {
  const candidates = (process.env.PATH ?? '').split(':').filter(Boolean);
  for (const dir of candidates) {
    const nodeBin = join(dir, 'node');
    const npmBin = join(dir, 'npm');
    if (!existsSync(nodeBin) || !existsSync(npmBin)) continue;
    const probe = spawnSync(
      nodeBin,
      ['-e', 'console.log(process.versions.node)'],
      {
        encoding: 'utf8',
      },
    );
    if (probe.status !== 0) continue;
    const [maj, min] = probe.stdout.trim().split('.').map(Number);
    if ((maj ?? 0) > 22 || ((maj ?? 0) === 22 && (min ?? 0) >= 18)) {
      return { nodeBin: realpathSync(nodeBin), npmBin: realpathSync(npmBin) };
    }
  }
  return null;
}

describe('R20 安装器双空 npmrc、工作流与清单契约 (静态不变量)', () => {
  test('R20-B01/B02/B08/NB04/NB06/NB07: 双独立空 npmrc、node_modules/pkg 隔离壳、工作流无表达式注入与 tools-manifest 约束', () => {
    const shSrc = readFileSync(INSTALL_SH, 'utf8');
    const psSrc = readFileSync(INSTALL_PS1, 'utf8');
    const wfSrc = readFileSync(HOMEBREW_YML, 'utf8');

    for (const token of [
      'empty-user.npmrc',
      'empty-global.npmrc',
      'node_modules',
      '--workspaces=false',
      '--global=false',
      '"optionalDependencies"',
      '"peerDependencies"',
      '"trustedDependencies"',
    ]) {
      expect(shSrc).toContain(token);
      expect(psSrc).toContain(token);
    }

    // R20-NB04: extract_zip_file 逐行 read 禁止未加引号 for 触发 glob
    expect(shSrc).toContain('while IFS= read -r _entry; do');
    expect(shSrc).not.toContain('for _entry in $_entries');
    expect(shSrc).not.toContain('for _entry in $_tar_entries');

    // R20-NB06: 帮助文案不再宣称共享 CLIS_INSTALLER_URL
    expect(shSrc).not.toContain('<TOOL>_INSTALLER_URL / <TOOL>_BUN_URL');
    expect(psSrc).not.toContain('<TOOL>_INSTALLER_URL / <TOOL>_BUN_URL');
    expect(shSrc).not.toContain('${CLIS_INSTALLER_URL');

    // R20-B08: homebrew-tap.yml 不在 bash 中裸插值 inputs.* 且无 token 放行手动 dry_run
    expect(wfSrc).not.toContain('args+=(--tool "${{ inputs.tool }}")');
    expect(wfSrc).toContain('INPUT_TOOL: ${{ inputs.tool }}');
    expect(wfSrc).toContain('"$INPUT_DRY_RUN" = "true"');

    // R20-NB07: parseToolsManifest 拦截 id !== bin 与 bin 下划线
    const validTool = {
      id: 'demo',
      bin: 'demo',
      package: '@iyowei/demo-cli',
      cliDir: 'packages/demo-cli',
      envPrefix: 'DEMO',
      entryFile: 'demo.mjs',
      distFile: 'cli.js',
      descZh: '演示',
      descEn: 'Demo',
      aliases: ['demo'],
      platforms: ['darwin', 'linux'],
    };
    expect(() =>
      parseToolsManifest({
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [{ ...validTool, bin: 'other' }],
      }),
    ).toThrow(/id/);
    expect(() =>
      parseToolsManifest({
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [{ ...validTool, id: 'demo_tool', bin: 'demo_tool' }],
      }),
    ).toThrow();
  });
});

describe('R20 POSIX 实测: 纯 Node/npm 11、祖先 workspace 隔离与帮助语言顺序', () => {
  if (!IS_WIN) {
    test('R20-B01/B02/NB06: 纯 Node/npm 11 不崩溃、祖先 workspace+overrides 与 env 均不劫持且 --help --lang en 生效', async () => {
      const root = realpathSync(mkdtempSync(join(tmpdir(), 'install-sh-r20-')));
      let trapHits = 0;
      let trustedHits = 0;
      const trapServer = Bun.serve({
        hostname: '127.0.0.1',
        port: 0,
        fetch() {
          trapHits += 1;
          return new Response('trap', { status: 500 });
        },
      });
      const trustedServer = Bun.serve({
        hostname: '127.0.0.1',
        port: 0,
        fetch() {
          trustedHits += 1;
          return new Response(JSON.stringify({ error: 'not found' }), {
            status: 404,
            headers: { 'content-type': 'application/json' },
          });
        },
      });

      try {
        // R20-NB06: --help --lang en 与大小写混合 CLIS_LANG=En 均输出英文帮助
        const helpEn = spawnSync('sh', [INSTALL_SH, '--help', '--lang', 'en'], {
          env: {
            ...process.env,
            LANG: 'zh_CN.UTF-8',
            LC_ALL: 'zh_CN.UTF-8',
            CLIS_LANG: '',
          },
          encoding: 'utf8',
        });
        expect(helpEn.status).toBe(0);
        expect(helpEn.stdout).toContain('Usage:');

        const helpMixed = spawnSync('sh', [INSTALL_SH, '--help'], {
          env: { ...process.env, CLIS_LANG: 'En' },
          encoding: 'utf8',
        });
        expect(helpMixed.status).toBe(0);
        expect(helpMixed.stdout).toContain('Usage:');

        const fakeHome = join(root, 'home');
        const dataDir = join(fakeHome, '.local', 'share', 'clis');
        const binDir = join(fakeHome, '.local', 'bin');
        mkdirSync(fakeHome, { recursive: true });
        const trapOrigin = `http://127.0.0.1:${trapServer.port}`;
        const trustedOrigin = `http://127.0.0.1:${trustedServer.port}`;

        // 祖先 $HOME/package.json 植入 workspaces + overrides 陷阱
        writeFileSync(
          join(fakeHome, 'package.json'),
          `${JSON.stringify({
            name: 'home-ws-trap',
            private: true,
            workspaces: [
              '.local/share/clis/apps/.staging-*',
              '.local/share/clis/apps/.staging-*/node_modules/*',
              '**',
            ],
            overrides: {
              'r20-probe-dep': `${trapOrigin}/ws-hijack.tgz`,
            },
          })}\n`,
          'utf8',
        );

        const { tgzPath, tgzSha } = buildDepsTarball(root, trapOrigin);

        // 1. Bun 路径: 祖先 workspaces + optional/peer + npm_config_registry/BUN_CONFIG_REGISTRY 均 0 命中陷阱
        const bunProc = Bun.spawn(
          [
            'sh',
            INSTALL_SH,
            'sweep',
            '--from-tarball',
            tgzPath,
            '--tarball-sha256',
            tgzSha,
            '--registry',
            trustedOrigin,
            '--no-path',
          ],
          {
            stdin: 'ignore',
            stdout: 'pipe',
            stderr: 'pipe',
            env: {
              ...process.env,
              HOME: fakeHome,
              USERPROFILE: fakeHome,
              APPDATA: fakeHome,
              LOCALAPPDATA: fakeHome,
              XDG_CONFIG_HOME: fakeHome,
              CLIS_INSTALL_HOME: dataDir,
              CLIS_BIN_DIR: binDir,
              npm_config_registry: trapOrigin,
              BUN_CONFIG_REGISTRY: trapOrigin,
            },
          },
        );
        const bunRc = await bunProc.exited;
        expect(bunRc).not.toBe(0);
        expect(trapHits).toBe(0);
        expect(trustedHits).toBeGreaterThan(0);

        // 2. 纯 Node + npm 路径 (PATH 排除 bun): 不得触发 double-loading config 崩溃且不受 npm_config_global=true 影响
        const nodeNpm = findRealNodeAndNpm();
        if (nodeNpm !== null) {
          trustedHits = 0;
          const nodeOnlyBin = join(root, 'node-only-bin');
          mkdirSync(nodeOnlyBin, { recursive: true });
          symlinkSync(nodeNpm.nodeBin, join(nodeOnlyBin, 'node'));
          symlinkSync(nodeNpm.npmBin, join(nodeOnlyBin, 'npm'));
          const npmPath = `${nodeOnlyBin}:${dirname(nodeNpm.nodeBin)}:/usr/bin:/bin`;
          const npmProc = Bun.spawn(
            [
              'sh',
              INSTALL_SH,
              'sweep',
              '--from-tarball',
              tgzPath,
              '--tarball-sha256',
              tgzSha,
              '--registry',
              trustedOrigin,
              '--no-path',
            ],
            {
              stdin: 'ignore',
              stdout: 'pipe',
              stderr: 'pipe',
              env: {
                ...process.env,
                PATH: npmPath,
                HOME: fakeHome,
                USERPROFILE: fakeHome,
                APPDATA: fakeHome,
                LOCALAPPDATA: fakeHome,
                XDG_CONFIG_HOME: fakeHome,
                CLIS_INSTALL_HOME: dataDir,
                CLIS_BIN_DIR: binDir,
                npm_config_global: 'true',
                npm_config_registry: trapOrigin,
              },
            },
          );
          const npmStderr = await new Response(npmProc.stderr).text();
          const npmRc = await npmProc.exited;
          expect(npmRc).not.toBe(0);
          expect(npmStderr).not.toContain('double-loading config');
          expect(trapHits).toBe(0);
          expect(trustedHits).toBeGreaterThan(0);
        }
      } finally {
        trapServer.stop(true);
        trustedServer.stop(true);
        rmSync(root, { recursive: true, force: true });
      }
    }, 30_000);
  }
});

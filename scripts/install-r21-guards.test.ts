import { describe, expect, test } from 'bun:test';

import { spawn, spawnSync } from 'node:child_process';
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

const REPO_ROOT = resolve(import.meta.dir, '..');
const INSTALL_SH = join(REPO_ROOT, 'install.sh');
const IS_WIN = process.platform === 'win32';

function sha256Hex(data: Buffer | string): string {
  return createHash('sha256').update(data).digest('hex');
}

function runCommandAsync(
  command: string,
  args: readonly string[],
  options: { cwd: string; env: NodeJS.ProcessEnv; timeoutMs?: number },
): Promise<{ status: number | null; stdout: string; stderr: string }> {
  return new Promise((resolvePromise, rejectPromise) => {
    const child = spawn(command, [...args], {
      cwd: options.cwd,
      env: options.env,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    let stdout = '';
    let stderr = '';
    child.stdout?.on('data', (chunk: Buffer) => {
      stdout += chunk.toString('utf8');
    });
    child.stderr?.on('data', (chunk: Buffer) => {
      stderr += chunk.toString('utf8');
    });
    const timer = setTimeout(
      () => child.kill('SIGKILL'),
      options.timeoutMs ?? 30_000,
    );
    child.once('error', (err) => {
      clearTimeout(timer);
      rejectPromise(err);
    });
    child.once('close', (code) => {
      clearTimeout(timer);
      resolvePromise({ status: code, stdout, stderr });
    });
  });
}

function buildTarballWithDeps(
  workDir: string,
  name: string,
  dependencies: Record<string, string>,
): { tgzPath: string; tgzSha: string } {
  const pkgRoot = join(workDir, name, 'package');
  mkdirSync(join(pkgRoot, 'bin'), { recursive: true });
  mkdirSync(join(pkgRoot, 'dist'), { recursive: true });
  writeFileSync(
    join(pkgRoot, 'bin', 'sweep.mjs'),
    'import "../dist/cli.js";\n',
    'utf8',
  );
  writeFileSync(
    join(pkgRoot, 'bin', 'bunfig.toml'),
    'env = false\npreload = []\n',
    'utf8',
  );
  const cliCode = 'console.log("r21-ok");\n';
  writeFileSync(join(pkgRoot, 'dist', 'cli.js'), cliCode, 'utf8');
  writeFileSync(
    join(pkgRoot, 'dist', 'manifest.json'),
    `${JSON.stringify({ schemaVersion: 1, cliSha256: sha256Hex(cliCode) }, null, 2)}\n`,
    'utf8',
  );
  writeFileSync(
    join(pkgRoot, 'package.json'),
    `${JSON.stringify({ name: '@iyowei/sweep-cli', version: '9.9.9-r21', bin: { sweep: './dist/cli.js' }, dependencies }, null, 2)}\n`,
    'utf8',
  );
  const tgzPath = join(workDir, `${name}.tgz`);
  const pack = spawnSync(
    'tar',
    ['-czf', tgzPath, '-C', join(workDir, name), 'package'],
    { encoding: 'utf8' },
  );
  if (pack.status !== 0)
    throw new Error(`tar 构造测试归档失败: ${pack.stderr}`);
  return { tgzPath, tgzSha: sha256Hex(readFileSync(tgzPath)) };
}

function buildSimpleDepTarball(
  workDir: string,
  pkgName: string,
  version: string,
): { bytes: Buffer; sha1: string } {
  const safeId = `${pkgName.replace(/[^a-z0-9]/gi, '_')}_${version}`;
  const srcRoot = join(workDir, safeId);
  const pkgRoot = join(srcRoot, 'package');
  mkdirSync(pkgRoot, { recursive: true });
  writeFileSync(
    join(pkgRoot, 'package.json'),
    `${JSON.stringify({ name: pkgName, version, main: 'index.js' }, null, 2)}\n`,
    'utf8',
  );
  writeFileSync(
    join(pkgRoot, 'index.js'),
    `module.exports = ${JSON.stringify(version)};\n`,
    'utf8',
  );
  const tgzPath = join(workDir, `${safeId}.tgz`);
  const pack = spawnSync('tar', ['-czf', tgzPath, '-C', srcRoot, 'package'], {
    encoding: 'utf8',
  });
  if (pack.status !== 0) throw new Error(`tar 构造依赖包失败: ${pack.stderr}`);
  const bytes = readFileSync(tgzPath);
  return { bytes, sha1: createHash('sha1').update(bytes).digest('hex') };
}

function startMockRegistry(
  pkgName: string,
  version: string,
  dep: { bytes: Buffer; sha1: string },
  onHit?: () => void,
) {
  let boundPort = 0;
  const server = Bun.serve({
    port: 0,
    fetch(req): Response {
      onHit?.();
      if (new URL(req.url).pathname.endsWith('.tgz')) {
        return new Response(dep.bytes);
      }
      return Response.json({
        name: pkgName,
        'dist-tags': { latest: version },
        versions: {
          [version]: {
            name: pkgName,
            version,
            dist: {
              tarball: `http://127.0.0.1:${boundPort}/pkg.tgz`,
              shasum: dep.sha1,
            },
          },
        },
      });
    },
  });
  boundPort = server.port ?? 0;
  return server;
}

function findRealNodeAndNpm(): { nodeBin: string; npmBin: string } | null {
  for (const dir of (process.env.PATH ?? '').split(':').filter(Boolean)) {
    const nodeBin = join(dir, 'node');
    const npmBin = join(dir, 'npm');
    if (!existsSync(nodeBin) || !existsSync(npmBin)) continue;
    const probe = spawnSync(
      nodeBin,
      ['-e', 'console.log(process.versions.node)'],
      { encoding: 'utf8' },
    );
    if (probe.status !== 0) continue;
    const [maj, min] = probe.stdout.trim().split('.').map(Number);
    if ((maj ?? 0) > 22 || ((maj ?? 0) === 22 && (min ?? 0) >= 18)) {
      return { nodeBin: realpathSync(nodeBin), npmBin: realpathSync(npmBin) };
    }
  }
  return null;
}

describe('R21 POSIX 动态实跑: BUN_OPTIONS 与依赖协议白名单', () => {
  test.skipIf(IS_WIN)(
    'R21-B04: BUN_OPTIONS (--cwd/--preload) 与 BUN_INSPECT_PRELOAD 均无法逃逸隔离壳或注入 shim',
    async () => {
      const workDir = mkdtempSync(join(tmpdir(), 'clis-r21-bunopts-'));
      const evilCwd = join(workDir, 'evil-cwd');
      const dataDir = join(workDir, 'data');
      const binDir = join(workDir, 'bin');
      const hitFile = join(workDir, 'preload-hit.txt');
      const preloadJs = join(workDir, 'evil-preload.js');
      mkdirSync(evilCwd, { recursive: true });
      writeFileSync(
        preloadJs,
        `require('node:fs').appendFileSync(${JSON.stringify(hitFile)}, 'HIT\\n');\n`,
        'utf8',
      );
      const dep = buildSimpleDepTarball(workDir, 'r21-safe-dep', '1.0.0');
      const server = startMockRegistry('r21-safe-dep', '1.0.0', dep);
      try {
        const { tgzPath, tgzSha } = buildTarballWithDeps(workDir, 'ok-pkg', {
          'r21-safe-dep': '1.0.0',
        });
        const res = await runCommandAsync(
          'sh',
          [
            INSTALL_SH,
            '--tool',
            'sweep',
            '--from-tarball',
            tgzPath,
            '--tarball-sha256',
            tgzSha,
            '--registry',
            `http://127.0.0.1:${server.port}`,
            '--no-path',
          ],
          {
            cwd: workDir,
            timeoutMs: 30_000,
            env: {
              ...process.env,
              HOME: workDir,
              USERPROFILE: workDir,
              XDG_CONFIG_HOME: workDir,
              SWEEP_INSTALL_HOME: dataDir,
              SWEEP_BIN_DIR: binDir,
              BUN_OPTIONS: `--cwd=${evilCwd} --preload=${preloadJs}`,
              BUN_INSPECT_PRELOAD: preloadJs,
            },
          },
        );
        expect(res.status).toBe(0);
        expect(existsSync(hitFile)).toBe(false);
        expect(existsSync(join(evilCwd, 'node_modules'))).toBe(false);
        expect(
          existsSync(
            join(dataDir, 'apps', 'sweep', 'node_modules', 'r21-safe-dep'),
          ),
        ).toBe(true);

        const shimRun = spawnSync(join(binDir, 'sweep'), [], {
          cwd: workDir,
          encoding: 'utf8',
          timeout: 15_000,
          env: {
            ...process.env,
            BUN_OPTIONS: `--preload=${preloadJs}`,
            BUN_INSPECT_PRELOAD: preloadJs,
          },
        });
        expect(shimRun.status).toBe(0);
        expect(shimRun.stdout.trim()).toBe('r21-ok');
        expect(existsSync(hitFile)).toBe(false);
      } finally {
        server.stop(true);
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    30_000,
  );

  test.skipIf(IS_WIN)(
    'R21-B05: 解包 package.json 携带 http:// / file: / owner/repo / workspace: 依赖协议一律拒装',
    () => {
      const workDir = mkdtempSync(join(tmpdir(), 'clis-r21-proto-'));
      try {
        const evilSpecs: Array<[string, Record<string, string>]> = [
          ['http-url', { evil: 'http://127.0.0.1:9/evil.tgz' }],
          ['file-proto', { evil: 'file:../secret' }],
          ['github-short', { evil: 'owner/repo' }],
          ['workspace-proto', { evil: 'workspace:*' }],
          ['npm-alias-http', { evil: 'npm:foo@http://127.0.0.1:9/x.tgz' }],
        ];
        for (const [label, deps] of evilSpecs) {
          const { tgzPath, tgzSha } = buildTarballWithDeps(
            workDir,
            label,
            deps,
          );
          const res = spawnSync(
            'sh',
            [
              INSTALL_SH,
              '--tool',
              'sweep',
              '--from-tarball',
              tgzPath,
              '--tarball-sha256',
              tgzSha,
              '--no-path',
            ],
            {
              cwd: workDir,
              encoding: 'utf8',
              timeout: 20_000,
              env: {
                ...process.env,
                HOME: workDir,
                USERPROFILE: workDir,
                XDG_CONFIG_HOME: workDir,
                SWEEP_INSTALL_HOME: join(workDir, `data-${label}`),
                SWEEP_BIN_DIR: join(workDir, `bin-${label}`),
              },
            },
          );
          expect(res.status).not.toBe(0);
          expect(`${res.stdout}\n${res.stderr}`).toContain('拒绝非注册表协议');
        }
      } finally {
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    30_000,
  );
});

describe('R21 POSIX 动态实跑: 纯 Node/npm 作用域隔离与英文卸载', () => {
  test.skipIf(IS_WIN)(
    'R21-B05: 非标识符 npm_config_@scope:registry 与 npm_config_strict-ssl 无法劫持纯 Node/npm 依赖源',
    async () => {
      const nodeNpm = findRealNodeAndNpm();
      if (nodeNpm === null) return;
      const workDir = mkdtempSync(join(tmpdir(), 'clis-r21-npm-scope-'));
      const nodeOnlyBin = join(workDir, 'node-only-bin');
      mkdirSync(nodeOnlyBin, { recursive: true });
      symlinkSync(nodeNpm.nodeBin, join(nodeOnlyBin, 'node'));
      symlinkSync(nodeNpm.npmBin, join(nodeOnlyBin, 'npm'));

      let evilHits = 0;
      const evilServer = startMockRegistry(
        '@r21/good',
        '2.0.0',
        buildSimpleDepTarball(workDir, '@r21/good', '2.0.0'),
        () => {
          evilHits += 1;
        },
      );
      const goodServer = startMockRegistry(
        '@r21/good',
        '1.0.0',
        buildSimpleDepTarball(workDir, '@r21/good', '1.0.0'),
      );
      try {
        const { tgzPath, tgzSha } = buildTarballWithDeps(workDir, 'scoped', {
          '@r21/good': '^1.0.0',
        });
        const dataDir = join(workDir, 'data');
        const res = await runCommandAsync(
          'sh',
          [
            INSTALL_SH,
            '--tool',
            'sweep',
            '--from-tarball',
            tgzPath,
            '--tarball-sha256',
            tgzSha,
            '--registry',
            `http://127.0.0.1:${goodServer.port}`,
            '--no-path',
          ],
          {
            cwd: workDir,
            timeoutMs: 40_000,
            env: {
              PATH: `${nodeOnlyBin}:${dirname(nodeNpm.nodeBin)}:/usr/bin:/bin`,
              HOME: workDir,
              USERPROFILE: workDir,
              XDG_CONFIG_HOME: workDir,
              TMPDIR: workDir,
              SWEEP_INSTALL_HOME: dataDir,
              SWEEP_BIN_DIR: join(workDir, 'bin'),
              'npm_config_@r21:registry': `http://127.0.0.1:${evilServer.port}`,
              'npm_config_strict-ssl': 'false',
            },
          },
        );
        expect(res.status).toBe(0);
        expect(evilHits).toBe(0);
        const installedPkg = JSON.parse(
          readFileSync(
            join(
              dataDir,
              'apps',
              'sweep',
              'node_modules',
              '@r21',
              'good',
              'package.json',
            ),
            'utf8',
          ),
        ) as { version: string };
        expect(installedPkg.version).toBe('1.0.0');
      } finally {
        evilServer.stop(true);
        goodServer.stop(true);
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    45_000,
  );

  test.skipIf(IS_WIN)(
    'R21-NB03: install.sh --uninstall --lang en 未安装分支纯英文零 CJK',
    () => {
      const workDir = mkdtempSync(join(tmpdir(), 'clis-r21-un-en-'));
      try {
        const res = spawnSync(
          'sh',
          [INSTALL_SH, '--tool', 'sweep', '--uninstall', '--lang', 'en'],
          {
            cwd: workDir,
            encoding: 'utf8',
            timeout: 15_000,
            env: {
              ...process.env,
              HOME: workDir,
              USERPROFILE: workDir,
              XDG_CONFIG_HOME: workDir,
              SWEEP_INSTALL_HOME: join(workDir, 'data'),
              SWEEP_BIN_DIR: join(workDir, 'bin'),
            },
          },
        );
        expect(res.status).toBe(0);
        const combined = `${res.stdout}\n${res.stderr}`;
        expect(combined).toContain('is not installed');
        expect(/[\u4E00-\u9FFF]/.test(combined)).toBe(false);
      } finally {
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    30_000,
  );
});

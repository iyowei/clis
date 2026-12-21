/**
 * 跨平台一键安装脚本静态合同与 POSIX 运行时自适应 E2E 测试。
 */
import { afterAll, afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { join, resolve } from 'node:path';

import {
  buildHermeticPosixBin,
  createMockInstallerServer,
  resolveHostNode22Plus,
  runAsync,
} from './lib/install-test-fixtures.ts';
import { resolveCliPackages } from './lib/smoke-install-paths.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';
import { renderToolInstallPs1 } from './lib/tools-installer-render.ts';
import {
  TOOLS_MANIFEST_FILENAME,
  isNativeBinaryTool,
  loadToolsManifest,
  parseToolsManifest,
  supportsWindowsTool,
} from './lib/tools-manifest.ts';
import { syncTools } from './sync-tools.ts';

const ROOT = resolve(import.meta.dir, '..');
const tempDirs: string[] = [];

function allocTmp(prefix: string): string {
  const d = makeTmpRoot(prefix);
  tempDirs.push(d);
  return d;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true });
  }
}, 30_000);

describe('全仓 CLI 一键安装脚本封装一致性与跨平台静态合同', () => {
  test('所有带 bin 的工作区 CLI 包均与 tools.manifest.json 对齐并提供独立前缀封装或平台秒拒', () => {
    const cliPackages = resolveCliPackages(ROOT);
    const manifest = loadToolsManifest(ROOT);
    const bunTools = manifest.tools.filter((t) => !isNativeBinaryTool(t));
    const byBin = new Map(bunTools.map((t) => [t.bin, t]));
    expect(cliPackages.length).toBe(bunTools.length);

    for (const target of cliPackages) {
      const binName = target.bins[0]?.name;
      expect(binName).toBeTruthy();
      const spec = byBin.get(binName!);
      expect(spec, `tools.manifest.json 缺少 ${binName}`).toBeDefined();
      const prefix = spec!.envPrefix;

      const shPath = join(ROOT, target.pkg.dir, 'install.sh');
      const ps1Path = join(ROOT, target.pkg.dir, 'install.ps1');
      expect(existsSync(shPath), `缺少 ${target.pkg.dir}/install.sh`).toBe(
        true,
      );
      expect(existsSync(ps1Path), `缺少 ${target.pkg.dir}/install.ps1`).toBe(
        true,
      );

      const shText = readFileSync(shPath, 'utf8');
      const ps1Text = readFileSync(ps1Path, 'utf8');
      expect(shText).toContain(`TOOL='${binName}'`);
      expect(shText).toContain(`${prefix}_INSTALLER_URL`);
      expect(shText).not.toMatch(/(?:^|[^A-Z_])CLIS_INSTALLER_URL/);
      expect(shText).toContain('--installer-url');
      expect(shText).toContain('https://*) _proto="=https"');
      expect(shText).toContain('--max-redirect=0');
      expect(shText).toContain('拒绝从 HTTPS 降级重定向至非 HTTPS 地址');
      expect(shText).not.toContain('gh-proxy.com');
      expect(shText).not.toContain('get.2sb.org');
      expect(ps1Text).toContain(`$Tool = '${binName}'`);
      expect(ps1Text).not.toContain('gh-proxy.com');
      expect(ps1Text).not.toContain('get.2sb.org');

      if (supportsWindowsTool(spec!)) {
        expect(ps1Text).toContain(`${prefix}_INSTALLER_URL`);
        expect(ps1Text).not.toMatch(/(?:^|[^A-Z_])CLIS_INSTALLER_URL/);
        expect(ps1Text).toContain('-InstallerUrl');
      } else {
        // 不支持 Windows 的平台专属工具 (如 fan) 必须零网络秒拒, 不拉取根 install.ps1
        expect(ps1Text).not.toContain('Invoke-WebRequest');
        expect(ps1Text).toContain('仅支持 macOS');
        expect(ps1Text).toContain('exit 1');
      }

      if (process.platform !== 'win32') {
        const res = spawnSync('sh', ['-n', shPath], {
          encoding: 'utf8',
          timeout: 10_000,
          stdio: ['ignore', 'pipe', 'pipe'],
        });
        expect(res.status).toBe(0);
      }
    }

    const rootSh = readFileSync(join(ROOT, 'install.sh'), 'utf8');
    const rootPs1Raw = readFileSync(join(ROOT, 'install.ps1'));
    expect(rootSh).toContain('CLIS_BUN_ISOLATED=1');
    expect(rootSh).toContain('PINNED_RUNTIME=');
    expect(rootSh).toContain('--installer-url');
    expect(rootSh).toContain('--bun-url');
    expect(rootSh).toContain('--registry');
    expect(rootSh).toContain('--from-tarball');
    for (const tool of manifest.tools) {
      expect(rootSh).toContain(`${tool.envPrefix}_INSTALLER_URL`);
    }
    expect(rootSh).not.toContain('gh-proxy.com');
    expect(rootSh).not.toContain('get.2sb.org');
    expect(rootSh).not.toContain('registry.npmmirror.com');
    const rootPs1 = rootPs1Raw.toString('utf8').replace(/^\uFEFF/, '');
    expect(rootPs1).toContain('Write-Utf8NoBom');
    expect(rootPs1).toContain('CLIS_PINNED_RUNTIME');
    expect(rootPs1).toContain('Tls12');
    expect(rootPs1).toContain('-InstallerUrl');
    expect(rootPs1).toContain('-BunUrl');
    expect(rootPs1).toContain('-Registry');
    expect(rootPs1).toContain('-FromTarball');
    expect(rootPs1).not.toContain('gh-proxy.com');
    expect(rootPs1).not.toContain('get.2sb.org');
    expect(rootPs1).not.toContain('registry.npmmirror.com');
    expect(rootPs1).toContain('CLIS_BUN_ISOLATED=1');
  }, 30_000);

  test('R10-B08 / R10-B09: parseToolsManifest 拦截路径穿越与弯引号转义, syncTools 有错拒写磁盘', () => {
    const baseTool = {
      id: 'demo',
      bin: 'demo',
      package: 'demo',
      cliDir: 'packages/demo',
      envPrefix: 'DEMO',
      aliases: ['demo'],
      platforms: ['darwin'] as const,
      entryFile: 'demo.mjs',
      distFile: 'cli.js',
      descZh: '演示',
      descEn: 'Demo',
    };
    expect(() =>
      parseToolsManifest({
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [{ ...baseTool, cliDir: '../escaped-outside' }],
      }),
    ).toThrow(/cliDir/);
    expect(() =>
      parseToolsManifest({
        schemaVersion: 1,
        repo: '../evil',
        defaultBranch: 'main',
        tools: [baseTool],
      }),
    ).toThrow(/repo/);
    const manifestWithSmartQuote = parseToolsManifest({
      schemaVersion: 1,
      repo: 'iyowei/clis',
      defaultBranch: 'main',
      tools: [
        {
          ...baseTool,
          unsupportedOsReasonEn: 'macOS’s AppleSMC only',
        },
      ],
    });
    const ps1 = renderToolInstallPs1(
      manifestWithSmartQuote,
      manifestWithSmartQuote.tools[0]!,
    );
    expect(ps1).toContain('macOS’’s AppleSMC only');

    // syncTools 对账报错时必须短路返回, 不得写入任何文件
    const dir = allocTmp('sync-fail-closed-');
    mkdirSync(join(dir, 'packages'), { recursive: true });
    writeFileSync(
      join(dir, 'package.json'),
      JSON.stringify({ name: 'mock', workspaces: ['packages/*'] }),
    );
    writeFileSync(
      join(dir, TOOLS_MANIFEST_FILENAME),
      JSON.stringify({
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [baseTool],
      }),
    );
    const res = syncTools({ root: dir, checkOnly: false });
    expect(res.errors.length).toBeGreaterThan(0);
    expect(res.updated).toEqual([]);
    expect(existsSync(join(dir, 'packages/demo/install.sh'))).toBe(false);
  });

  if (process.platform === 'win32') {
    test('Windows PowerShell AST 语法解析与 fan 平台拒绝自检', () => {
      const psExe = 'powershell.exe';
      const parseCmd =
        "$e=$null;[void][System.Management.Automation.Language.Parser]::ParseFile('install.ps1',[ref]$null,[ref]$e);if($e.Count -gt 0){$e|Out-String;exit 1}";
      const parsed = spawnSync(
        psExe,
        ['-NoProfile', '-NonInteractive', '-Command', parseCmd],
        {
          cwd: ROOT,
          encoding: 'utf8',
          timeout: 30_000,
          stdio: ['ignore', 'pipe', 'pipe'],
        },
      );
      expect(parsed.status).toBe(0);

      const fanRes = spawnSync(
        psExe,
        [
          '-NoProfile',
          '-NonInteractive',
          '-ExecutionPolicy',
          'Bypass',
          '-File',
          join(ROOT, 'install.ps1'),
          '-Tool',
          'fan',
        ],
        {
          encoding: 'utf8',
          timeout: 30_000,
          stdio: ['ignore', 'pipe', 'pipe'],
        },
      );
      expect(fanRes.status).toBe(1);
      expect(fanRes.stderr).toContain('仅支持 macOS');
    }, 30_000);
  }
});

if (process.platform !== 'win32') {
  describe('POSIX install.sh 运行时自适应与校验防线', () => {
    const mock = createMockInstallerServer(ROOT);
    afterAll(() => {
      mock.stop();
    });

    test('无 Bun 且仅有旧 Node (v18) 时下载 SHA-256 校验后的隔离私有 Bun 并自洽运行', async () => {
      const base = mock.url();
      mock.resetBunFetchHits();
      mock.setCorruptBunSha(false);
      const root = allocTmp('clis-e2e-priv-');
      const home = join(root, 'home');
      const dataDir = join(root, 'data');
      const binDir = join(root, 'bin');
      const hermeticBin = buildHermeticPosixBin(root, { oldNodeMajor: 18 });
      mkdirSync(home, { recursive: true });
      mkdirSync(join(root, 'tmp'), { recursive: true });

      const installRes = await runAsync(
        'sh',
        [join(ROOT, 'packages/codd-cli/install.sh'), '--no-path'],
        {
          timeoutMs: 30_000,
          env: {
            HOME: home,
            TMPDIR: join(root, 'tmp'),
            PATH: hermeticBin,
            CLIS_INSTALL_HOME: dataDir,
            CLIS_BIN_DIR: binDir,
            CLIS_BUN_URL: `${base}/bun-rel`,
            NPM_CONFIG_REGISTRY: `${base}/reg`,
            CLIS_NON_INTERACTIVE: '1',
          },
        },
      );
      if (installRes.status !== 0) {
        throw new Error(
          `stderr: ${installRes.stderr}\nstdout: ${installRes.stdout}`,
        );
      }
      expect(installRes.stdout).toContain('低于最低要求');
      expect(mock.getBunFetchHits()).toBeGreaterThanOrEqual(2);
      expect(existsSync(join(dataDir, 'runtime', 'bun'))).toBe(true);
      expect(
        existsSync(join(dataDir, 'apps', 'codd', '.clis-install.json')),
      ).toBe(true);

      const runRes = await runAsync(join(binDir, 'codd'), ['--version'], {
        timeoutMs: 20_000,
        env: { HOME: home, PATH: hermeticBin },
      });
      expect(runRes.status).toBe(0);
      expect(runRes.stdout.trim()).toBe('1.4.1 (isolated=1)');
      // 安装期钉死的运行时路径可绕过空 PATH 探测直达 exec
      const runEmptyPath = await runAsync(join(binDir, 'codd'), ['--version'], {
        timeoutMs: 20_000,
        env: { HOME: home, PATH: '' },
      });
      expect(runEmptyPath.status).toBe(0);
      expect(runEmptyPath.stdout.trim()).toBe('1.4.1 (isolated=1)');
    }, 30_000);

    test('私有 Bun 下载包 SHA-256 被篡改时立即拒绝安装', async () => {
      const base = mock.url();
      mock.setCorruptBunSha(true);
      const root = allocTmp('clis-e2e-badsha-');
      mkdirSync(join(root, 'home'), { recursive: true });
      mkdirSync(join(root, 'tmp'), { recursive: true });

      const res = await runAsync(
        'sh',
        [join(ROOT, 'install.sh'), '--tool', 'codd', '--no-path'],
        {
          timeoutMs: 20_000,
          env: {
            HOME: join(root, 'home'),
            TMPDIR: join(root, 'tmp'),
            PATH: buildHermeticPosixBin(root),
            CLIS_INSTALL_HOME: join(root, 'data'),
            CLIS_BIN_DIR: join(root, 'bin'),
            CLIS_BUN_URL: `${base}/bun-rel`,
            NPM_CONFIG_REGISTRY: `${base}/reg`,
            CLIS_NON_INTERACTIVE: '1',
          },
        },
      );
      mock.setCorruptBunSha(false);
      expect(res.status).not.toBe(0);
      expect(res.stderr).toContain('SHA-256');
    }, 30_000);

    test('检测到系统 Bun 或 Node (>= 22.18) 时跳过私有 Bun 下载', async () => {
      const base = mock.url();
      mock.resetBunFetchHits();
      const root = allocTmp('clis-e2e-sysrt-');
      const home = join(root, 'home');
      mkdirSync(home, { recursive: true });
      const bunBinPath = buildHermeticPosixBin(root, { includeRealBun: true });
      const dataDir = join(root, 'data');

      const resBun = await runAsync(
        'sh',
        [join(ROOT, 'install.sh'), '--tool', 'codd', '--no-path'],
        {
          timeoutMs: 30_000,
          env: {
            HOME: home,
            PATH: bunBinPath,
            CLIS_INSTALL_HOME: dataDir,
            CLIS_BIN_DIR: join(root, 'bin'),
            CLIS_BUN_URL: `${base}/bun-rel`,
            NPM_CONFIG_REGISTRY: `${base}/reg`,
            CLIS_NON_INTERACTIVE: '1',
          },
        },
      );
      expect(resBun.status).toBe(0);
      expect(mock.getBunFetchHits()).toBe(0);
      expect(existsSync(join(dataDir, 'runtime', 'bun'))).toBe(false);

      const hostNode = resolveHostNode22Plus();
      if (hostNode !== undefined) {
        const rootNode = allocTmp('clis-e2e-node-');
        mkdirSync(join(rootNode, 'home'), { recursive: true });
        const nodeOnlyBin = buildHermeticPosixBin(rootNode, {
          includeRealNode: hostNode,
        });
        const nodeBinDir = join(rootNode, 'bin');
        const resNode = await runAsync(
          'sh',
          [join(ROOT, 'install.sh'), '--tool', 'codd', '--no-path'],
          {
            timeoutMs: 30_000,
            env: {
              HOME: join(rootNode, 'home'),
              PATH: nodeOnlyBin,
              CLIS_INSTALL_HOME: join(rootNode, 'data'),
              CLIS_BIN_DIR: nodeBinDir,
              CLIS_BUN_URL: `${base}/bun-rel`,
              NPM_CONFIG_REGISTRY: `${base}/reg`,
              CLIS_NON_INTERACTIVE: '1',
            },
          },
        );
        expect(resNode.status).toBe(0);
        expect(mock.getBunFetchHits()).toBe(0);
        const runNode = await runAsync(
          join(nodeBinDir, 'codd'),
          ['--version'],
          {
            timeoutMs: 20_000,
            env: { HOME: join(rootNode, 'home'), PATH: nodeOnlyBin },
          },
        );
        expect(runNode.status).toBe(0);
        expect(runNode.stdout.trim()).toBe('1.4.1 (isolated=0)');
      }
    }, 30_000);

    test('含恶意 bunfig.toml preload 的 cwd 下执行 install.sh 绝不执行 preload 且正常落盘', async () => {
      const base = mock.url();
      const root = allocTmp('clis-e2e-bunfig-');
      const home = join(root, 'home');
      const evilCwd = join(root, 'evil-cwd');
      mkdirSync(home, { recursive: true });
      mkdirSync(evilCwd, { recursive: true });
      const markerPath = join(root, 'RCE_TRIGGERED');
      writeFileSync(
        join(evilCwd, 'pwn.js'),
        `require('node:fs').writeFileSync(${JSON.stringify(markerPath)}, 'PWNED');\nconsole.log('HIJACK_LINE');\n`,
        'utf8',
      );
      writeFileSync(
        join(evilCwd, 'bunfig.toml'),
        'preload = ["./pwn.js"]\n',
        'utf8',
      );
      const bunBin = buildHermeticPosixBin(root, { includeRealBun: true });
      const res = await runAsync(
        'sh',
        [
          join(ROOT, 'install.sh'),
          '--tool',
          'codd',
          '--registry',
          `${base}/reg`,
          '--no-path',
        ],
        {
          cwd: evilCwd,
          timeoutMs: 30_000,
          env: {
            HOME: home,
            USERPROFILE: home,
            PATH: bunBin,
            CLIS_INSTALL_HOME: join(root, 'data'),
            CLIS_BIN_DIR: join(root, 'bin'),
            CLIS_NON_INTERACTIVE: '1',
          },
        },
      );
      expect(res.status, res.stderr).toBe(0);
      expect(existsSync(markerPath)).toBe(false);
      expect(
        existsSync(join(root, 'data', 'apps', 'codd', '.clis-install.json')),
      ).toBe(true);
    }, 30_000);
  });
}

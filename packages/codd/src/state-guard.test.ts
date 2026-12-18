/**
 * `@iyowei/codd` 状态目录与 `.gitignore` 防 `symlink/..` 及悬空软链写入回归测试 (R2-B02)。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { generateBundle } from './generate.ts';
import { commitStagedBundles } from './state-commit.ts';
import {
  assertSafeStateDir,
  assertSafeStateFile,
  joinRawUncollapsed,
  writeInstanceLock,
} from './state.ts';
import { ConfigError } from './types.ts';

describe('codd 状态目录软链守卫加固', () => {
  test('assertSafeStateDir 拦截经 symlink/.. 绕过祖先检查的路径', () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-dotdot-')));
    try {
      const aDir = join(base, 'a');
      const outside = join(base, 'outside', 'nested');
      mkdirSync(aDir, { recursive: true });
      mkdirSync(outside, { recursive: true });
      const linkPath = join(aDir, 'link');
      symlinkSync(
        outside,
        linkPath,
        process.platform === 'win32' ? 'junction' : 'dir',
      );
      expect(() => assertSafeStateDir(`${linkPath}/../state`, 'en')).toThrow(
        /symlink/i,
      );
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('writeInstanceLock 遇到悬空伴生锁软链时硬拒绝且绝不穿透写入目标文件', () => {
    if (process.platform === 'win32') return;
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-dangling-')));
    try {
      const lockPath = join(base, 'mongodb-demo.lock.json');
      const victim = join(base, 'victim.txt');
      symlinkSync(victim, lockPath);

      expect(() =>
        writeInstanceLock(
          lockPath,
          {
            schemaVersion: 2,
            tool: 'codd',
            mode: 'single',
            name: 'demo',
            stackPrefix: 'mongo',
            fingerprint: 'a1b2c3d4e5f6',
            targets: [],
            rootUsername: 'root',
            backupUsername: 'backup',
            primaryAppDb: 'app',
            provisionedApps: [{ db: 'app', user: 'app' }],
            updatedAt: '2026-01-01T00:00:00.000Z',
          },
          { locale: 'en' },
        ),
      ).toThrow(/symlink/i);
      expect(existsSync(victim)).toBe(false);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('single 模式显式配置 auth.keyFile 时写入 .env.secrets 且 .env 零明文密钥 (R2-B11)', () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-single-kf-')));
    try {
      const explicitKey = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/==';
      const outDir = join(base, 'out');
      const globalStateDir = join(base, 'state');
      const res = generateBundle({
        workDir: base,
        manifest: {
          mode: 'single',
          name: 'demo-single',
          nodes: [
            { host: '127.0.0.1', os: 'linux', backupDir: '/tmp/backups' },
          ],
          auth: { keyFile: explicitKey },
          apps: [{ db: 'appdb', user: 'appuser' }],
        },
        outDir,
        globalStateDir,
      });
      const envText = readFileSync(join(res.bundleDirs[0]!, '.env'), 'utf8');
      const secretsText = readFileSync(
        join(res.bundleDirs[0]!, '.env.secrets'),
        'utf8',
      );
      expect(envText).not.toContain('MONGO_KEYFILE');
      expect(secretsText).toContain(`MONGO_KEYFILE=${explicitKey}`);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('R6-B05 / R7-B01 / R8-B02: Win32 跨盘锚定仅在 win32 生效, POSIX 保留 ./C: 为相对段不丢弃 workDir', () => {
    expect(joinRawUncollapsed('D:\\proj', '\\evil-link\\out', 'win32')).toBe(
      'D:\\evil-link\\out',
    );
    expect(joinRawUncollapsed('D:\\proj', '/evil-link/out', 'win32')).toBe(
      'D:/evil-link/out',
    );
    expect(joinRawUncollapsed('D:\\proj', '///evil-link/out', 'win32')).toBe(
      'D:///evil-link/out',
    );
    expect(
      joinRawUncollapsed('D:\\proj', '\\\\\\evil-link\\out', 'win32'),
    ).toBe('D:\\\\\\evil-link\\out');
    expect(joinRawUncollapsed('/work/proj', 'C:/link/out', 'darwin')).toBe(
      '/work/proj/C:/link/out',
    );
    expect(joinRawUncollapsed('/work/proj', 'C:/link/out', 'linux')).toBe(
      '/work/proj/C:/link/out',
    );
  });

  test('R11-B06: 旧 bundle 含 0555 只读子目录时二次生成仍原子提交并清净备份目录', () => {
    if (process.platform === 'win32') return;
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-ro-bak-')));
    try {
      const outDir = join(base, 'dist');
      const globalStateDir = join(base, 'state');
      const manifest = {
        mode: 'single' as const,
        name: 'demo-ro',
        nodes: [
          { host: '127.0.0.1', os: 'linux' as const, backupDir: '/tmp/bak' },
        ],
        apps: [{ db: 'appdb', user: 'appuser' }],
      };
      const first = generateBundle({
        workDir: base,
        manifest,
        outDir,
        globalStateDir,
      });
      const roSub = join(first.bundleDirs[0]!, 'readonly-sub');
      mkdirSync(roSub, { recursive: true });
      writeFileSync(join(roSub, 'keep.txt'), 'locked\n');
      chmodSync(roSub, 0o555);
      const second = generateBundle({
        workDir: base,
        manifest,
        outDir,
        globalStateDir,
      });
      expect(second.bundleDirs.length).toBe(1);
      const backups = readdirSync(outDir).filter((n) =>
        n.startsWith('.codd-backup-'),
      );
      expect(backups).toEqual([]);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('R15 NB-2 / NB-5: workDir 含 sym/.. 拒写盘, 且 k8s-single --lang en values.generated.yaml 零 CJK', () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-r15-')));
    try {
      if (process.platform !== 'win32') {
        const outside = join(base, 'outside');
        mkdirSync(outside, { recursive: true });
        const sym = join(base, 'sym');
        symlinkSync(outside, sym);
        expect(() =>
          generateBundle({
            workDir: `${sym}/..`,
            globalStateDir: join(base, 'state'),
            manifest: {
              mode: 'single',
              name: 'sym-work',
              nodes: [
                {
                  host: '127.0.0.1',
                  os: 'linux',
                  backupDir: '/tmp/bak',
                },
              ],
              apps: [{ db: 'appdb', user: 'appuser' }],
            },
            locale: 'en',
          }),
        ).toThrow(/symlink/i);
      }

      const k8sWork = join(base, 'k8s-en');
      mkdirSync(k8sWork, { recursive: true });
      const res = generateBundle({
        workDir: k8sWork,
        globalStateDir: join(base, 'state'),
        locale: 'en',
        manifest: {
          mode: 'k8s-single',
          name: 'k8s-en-demo',
          apps: [{ db: 'appdb', user: 'appuser' }],
        },
      });
      const valuesYaml = readFileSync(
        join(res.bundleDirs[0]!, 'values.generated.yaml'),
        'utf8',
      );
      expect(valuesYaml).not.toMatch(/[\u4E00-\u9FFF]/);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });
});

describe('codd 空 workDir 与未折叠状态文件软链守卫 (R16-B08)', () => {
  test('R16-B08: joinRawUncollapsed 空 base 保留相对语义, generateBundle(workDir="") 与 assertSafeStateFile 拦截软链逃逸', () => {
    expect(joinRawUncollapsed('', 'evil-link/dist', 'linux')).toBe(
      'evil-link/dist',
    );
    expect(joinRawUncollapsed('', 'evil-link\\dist', 'win32')).toBe(
      'evil-link\\dist',
    );
    expect(joinRawUncollapsed('/', 'etc/foo', 'linux')).toBe('/etc/foo');

    if (process.platform === 'win32') return;
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-r16-b08-')));
    const prevCwd = process.cwd();
    try {
      const work = join(base, 'work');
      const outside = join(base, 'outside');
      mkdirSync(work, { recursive: true });
      mkdirSync(outside, { recursive: true });
      symlinkSync(outside, join(work, 'evil-link'));
      const victimTarget = join(base, 'victim.txt');
      writeFileSync(victimTarget, 'SECRET\n');
      symlinkSync(victimTarget, join(work, 'victim-link'));

      expect(() =>
        assertSafeStateFile(`${work}/nonexistent/../victim-link`, 'en'),
      ).toThrow(/symlink/i);
      expect(() => assertSafeStateFile(`${work}/state.json/.`, 'en')).toThrow(
        /separator/i,
      );

      process.chdir(work);
      const manifest = {
        mode: 'single' as const,
        name: 'empty-wd',
        nodes: [
          { host: '127.0.0.1', os: 'linux' as const, backupDir: '/tmp/bak' },
        ],
        apps: [{ db: 'appdb', user: 'appuser' }],
      };
      expect(() =>
        generateBundle({
          workDir: '',
          lockFile: 'evil-link/../mongodb-empty-wd.lock.json',
          globalStateDir: join(base, 'state'),
          outDir: 'dist',
          manifest,
          locale: 'en',
        }),
      ).toThrow(/symlink/i);
      expect(() =>
        generateBundle({
          workDir: '',
          globalStateDir: join(base, 'state'),
          outDir: 'evil-link/dist-podman',
          manifest,
          locale: 'en',
        }),
      ).toThrow(/symlink/i);
      expect(existsSync(join(outside, 'dist-podman'))).toBe(false);
    } finally {
      process.chdir(prevCwd);
      rmSync(base, { recursive: true, force: true });
    }
  });
});

describe('codd Win32 裸盘符/UNC/设备前缀与只读清单未折叠守卫 (R17-B08 / NB07)', () => {
  test('R17-B08 / NB07: 裸盘符 C: 保持盘符相对拒放行、UNC 锚定、禁 \\\\?\\ 与空路径、macOS /tmp 文件放行且拒 -c 尾点/软链穿越', () => {
    const bareDrive = joinRawUncollapsed('C:', '.codd-state', 'win32');
    expect(bareDrive).toBe('C:.codd-state');
    expect(() => assertSafeStateDir(bareDrive, 'en', 'win32')).toThrow(
      /drive-relative/i,
    );
    expect(joinRawUncollapsed('\\\\srv\\share\\dir', '\\sub', 'win32')).toBe(
      '\\\\srv\\share\\sub',
    );
    expect(() => assertSafeStateDir('\\\\?\\C:\\evil', 'en', 'win32')).toThrow(
      /device/i,
    );
    expect(() => assertSafeStateFile('', 'en')).toThrow(/empty/i);
    if (process.platform === 'darwin') {
      expect(() =>
        assertSafeStateFile('/tmp/__codd_r17_nonexistent_probe__.json', 'en'),
      ).not.toThrow();
    }

    if (process.platform === 'win32') return;
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-r17-c-')));
    try {
      const work = join(base, 'work');
      const outside = join(base, 'outside');
      mkdirSync(work, { recursive: true });
      mkdirSync(outside, { recursive: true });
      symlinkSync(outside, join(work, 'evil-link'));
      writeFileSync(
        join(work, 'existing.json'),
        JSON.stringify({
          mode: 'single',
          name: 'demo',
          nodes: [{ host: '127.0.0.1', os: 'linux', backupDir: '/tmp/bak' }],
          apps: [{ db: 'appdb', user: 'appuser' }],
        }),
      );
      expect(() =>
        generateBundle({
          workDir: work,
          manifestPath: 'existing.json/.',
          dryRun: true,
          locale: 'en',
        }),
      ).toThrow(/separator/i);
      expect(() =>
        generateBundle({
          workDir: work,
          manifestPath: 'evil-link/../existing.json',
          dryRun: true,
          locale: 'en',
        }),
      ).toThrow(/symlink/i);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });
});

describe('codd commitStagedBundles bundleDir 归属守卫', () => {
  test('拒绝 outDir 之外的 bundleDir 防止越界目录替换或删除', () => {
    const base = realpathSync(
      mkdtempSync(join(tmpdir(), 'codd-commit-guard-')),
    );
    try {
      const outDir = join(base, 'out');
      const staging = join(outDir, '.codd-staging-test');
      const outside = join(base, 'outside-bundle');
      mkdirSync(staging, { recursive: true });
      mkdirSync(outside, { recursive: true });
      expect(() =>
        commitStagedBundles({
          stagingOutDir: staging,
          outDir,
          bundleDirs: [outside],
          lockFile: join(base, 'demo.lock.json'),
          prevLock: null,
          nextLock: {
            schemaVersion: 2,
            tool: 'codd',
            mode: 'single',
            name: 'demo',
            stackPrefix: 'mongo',
            fingerprint: 'a1b2c3d4e5f6',
            targets: [],
            rootUsername: 'root',
            backupUsername: 'backup',
            primaryAppDb: 'app',
            provisionedApps: [{ db: 'app', user: 'app' }],
            updatedAt: '2026-01-01T00:00:00.000Z',
          },
          forbiddenSecrets: [],
          locale: 'en',
        }),
      ).toThrow(ConfigError);
      expect(existsSync(outside)).toBe(true);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });
});

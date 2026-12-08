/**
 * Podman 模板与运维脚本原生双语回归测试:
 * 1) 验证 `renderTemplate` 的 `{{#zh}}...{{/zh}}` / `{{#en}}...{{/en}}` 区块裁剪与安全守卫;
 * 2) 验证 `locale: 'en'` 生成的 Podman 全套渲染文件、凭证文件与 `Makefile` 零 CJK 且写入 `CODD_LOCALE=en`;
 * 3) 验证 `lib.ts` / `backup.ts` / `restore.ts` / `drill.ts` / `init.js` / `tune-linux-host.sh`
 *    严格遵循 `CODD_LANG` > `.env` 的 `CODD_LOCALE` > `zh` 语言优先级且英文输出零 CJK。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  FatalError,
  assertEnoughDiskSpace,
  buildMongoUri,
  intEnv,
  mongoTarget,
  need,
  parseExtraApps,
  parseRsMembersList,
  resolveBackupArchivePath,
  resolveLocale,
  validateAlnumSecret,
  validateDbName,
} from '../template/podman/lib.ts';
import {
  TemplateRenderError,
  generateBundle,
  renderTemplate,
} from './index.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);
const CJK_RE = /[\u4e00-\u9fff]/;

const tempDirs: string[] = [];
const makeTempDir = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'codd-podman-i18n-'));
  tempDirs.push(dir);
  return dir;
};

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 50,
    });
  }
}, 30_000);

const applyTempEnv = (
  patch: Record<string, string | undefined>,
): (() => void) => {
  const prev: Record<string, string | undefined> = {};
  for (const [k, v] of Object.entries(patch)) {
    prev[k] = process.env[k];
    if (v === undefined) delete process.env[k];
    else process.env[k] = v;
  }
  return () => {
    for (const [k, v] of Object.entries(prev)) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }
  };
};

const captureError = (fn: () => unknown): Error => {
  try {
    fn();
  } catch (err) {
    return err instanceof Error ? err : new Error(String(err));
  }
  throw new Error('Expected function to throw');
};

const captureAsyncError = async (
  fn: () => Promise<unknown>,
): Promise<Error> => {
  try {
    await fn();
  } catch (err) {
    return err instanceof Error ? err : new Error(String(err));
  }
  throw new Error('Expected async function to reject');
};

const resolveMakeBin = (): string => {
  const cltMake = '/Library/Developer/CommandLineTools/usr/bin/make';
  return process.platform === 'darwin' && existsSync(cltMake)
    ? cltMake
    : 'make';
};

const RENDERED_NON_SCRIPT_FILES = [
  '.env',
  'podman-compose.yml',
  'mongod.conf',
  'Makefile',
  'Dockerfile',
  'bunfig.toml',
  'package.json',
];

describe('renderTemplate 双语区块裁剪与安全守卫', () => {
  test('按 locale 选择 zh/en 区块并与 {{VAR}} 组合, 拒绝未闭合标签与变量注入花括号', () => {
    const tpl =
      '# {{#zh}}由 {{APP}} 渲染{{/zh}}{{#en}}Rendered by {{APP}}{{/en}}\nVAL={{NUM}}';
    expect(renderTemplate('t.tmpl', tpl, { APP: 'codd', NUM: 1 })).toBe(
      '# 由 codd 渲染\nVAL=1',
    );
    expect(renderTemplate('t.tmpl', tpl, { APP: 'codd', NUM: 1 }, 'zh')).toBe(
      '# 由 codd 渲染\nVAL=1',
    );
    expect(renderTemplate('t.tmpl', tpl, { APP: 'codd', NUM: 1 }, 'en')).toBe(
      '# Rendered by codd\nVAL=1',
    );
    expect(() =>
      renderTemplate('bad.tmpl', '{{#en}}unclosed', {}, 'en'),
    ).toThrow(TemplateRenderError);
    expect(() =>
      renderTemplate('inj.tmpl', '{{VAL}}', { VAL: '{{#en}}x{{/en}}' }, 'en'),
    ).toThrow(TemplateRenderError);
  });
});

describe('Podman locale=en 全套渲染产物零 CJK 与向后兼容', () => {
  test('single (macOS/Linux 多档负载) 与 replica-set 在 locale=en 下渲染产物与凭证零 CJK, 默认仍为中文', () => {
    const dir = makeTempDir();
    const enMac = generateBundle({
      workDir: dir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      locale: 'en',
      manifest: {
        mode: 'single',
        name: 'enmac',
        hardware: {
          cpuCores: 4,
          memoryGb: 8,
          diskGb: 100,
          workload: 'write-heavy',
        },
        apps: [
          { db: 'shop', user: 'shopu' },
          { db: 'logs', user: 'logsu' },
        ],
        nodes: [
          {
            os: 'macos',
            bindIp: '0.0.0.0',
            backupDir: '/Users/alice/srv/backups',
          },
        ],
      },
    });
    const macDir = enMac.bundleDirs[0]!;
    const plistName = readdirSync(macDir).find((f) => f.endsWith('.plist'))!;
    expect(plistName).toBeDefined();

    for (const f of [...RENDERED_NON_SCRIPT_FILES, plistName]) {
      const content = readFileSync(join(macDir, f), 'utf8');
      expect(content, `single en ${f}`).not.toMatch(CJK_RE);
    }
    const envEn = readFileSync(join(macDir, '.env'), 'utf8');
    expect(envEn).toContain('CODD_LOCALE=en');
    expect(envEn).toContain('MONGO_IMAGE_NAME=mongo');
    expect(envEn).toContain('MONGO_IMAGE_TAG=9.0.8');

    const composeEn = readFileSync(join(macDir, 'podman-compose.yml'), 'utf8');
    expect(composeEn).toContain('CODD_LOCALE: ${CODD_LOCALE:-en}');
    expect(composeEn).toContain('CODD_LANG: ${CODD_LANG:-}');

    const mongodEn = readFileSync(join(macDir, 'mongod.conf'), 'utf8');
    expect(mongodEn).toContain('write-heavy prefers low-overhead snappy');
    expect(mongodEn).toContain('non-cache RAM safe ceiling');

    expect(enMac.ephemeralCredentials).toBeDefined();
    expect(JSON.stringify(enMac.ephemeralCredentials)).not.toMatch(CJK_RE);
    expect(
      readFileSync(join(macDir, '.env.secrets'), 'utf8'),
      'single en .env.secrets',
    ).not.toMatch(CJK_RE);

    if (process.platform !== 'win32') {
      const helpOut = spawnSync(resolveMakeBin(), ['-C', macDir, 'help'], {
        encoding: 'utf8',
        timeout: 25_000,
      });
      expect(helpOut.status, helpOut.stderr).toBe(0);
      expect(helpOut.stdout).toContain('Available commands');
      expect(helpOut.stdout).not.toMatch(CJK_RE);
    }

    // 单核 + replica-set 覆盖所有 blockCompressor 分支与副本集连接串注释
    const enRs = generateBundle({
      workDir: dir,
      globalStateDir: join(dir, 'state'),
      templateDir: SOURCE_TEMPLATE_ROOT,
      locale: 'en',
      manifest: {
        mode: 'replica-set',
        name: 'enrs',
        hardware: {
          cpuCores: 1,
          memoryGb: 2,
          diskGb: 32,
          workload: 'balanced',
        },
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [
          { os: 'linux', bindIp: '10.8.0.11', backupDir: '/home/ops/bak' },
          { os: 'linux', bindIp: '10.8.0.12', backupDir: '/home/ops/bak' },
          { os: 'linux', bindIp: '10.8.0.13', backupDir: '/home/ops/bak' },
        ],
      },
    });
    for (const bDir of enRs.bundleDirs) {
      for (const f of RENDERED_NON_SCRIPT_FILES) {
        expect(readFileSync(join(bDir, f), 'utf8'), `rs en ${f}`).not.toMatch(
          CJK_RE,
        );
      }
      expect(readFileSync(join(bDir, 'mongod.conf'), 'utf8')).toContain(
        'single-core low-overhead snappy',
      );
    }
    expect(JSON.stringify(enRs.ephemeralCredentials)).not.toMatch(CJK_RE);

    // 省略 locale / 显式 zh 向后兼容
    const zhRes = generateBundle({
      workDir: dir,
      globalStateDir: join(dir, 'state'),
      templateDir: SOURCE_TEMPLATE_ROOT,
      manifest: {
        mode: 'single',
        name: 'zhdef',
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [{ os: 'linux', backupDir: '/home/ops/bak' }],
      },
    });
    const zhDir = zhRes.bundleDirs[0]!;
    expect(readFileSync(join(zhDir, '.env'), 'utf8')).toContain(
      'CODD_LOCALE=zh',
    );
    expect(readFileSync(join(zhDir, 'Makefile'), 'utf8')).toContain('可用命令');
    expect(readFileSync(join(zhDir, 'mongod.conf'), 'utf8')).toContain(
      '非缓存内存安全上限',
    );
  }, 30_000);
});

describe('运维脚本 lib.ts 语言优先级与错误零 CJK', () => {
  test('lib.ts 语言优先级与全部错误消息在英文模式下零 CJK', async () => {
    const restore = applyTempEnv({
      CODD_LANG: undefined,
      CODD_LOCALE: undefined,
      MISSING_VAR_XYZ: undefined,
      BAD_INT: '-1',
      MONGO_HOST: 'bad host;id',
      MONGO_PORT: '99999',
      RS_MEMBERS: 'n1:27117,n2:27117',
      RS_NAME: 'bad&rs',
    });
    try {
      expect(resolveLocale()).toBe('zh');
      process.env.CODD_LOCALE = 'en';
      expect(resolveLocale()).toBe('en');
      process.env.CODD_LANG = 'zh';
      expect(resolveLocale()).toBe('zh');
      process.env.CODD_LOCALE = 'zh';
      process.env.CODD_LANG = 'en';
      expect(resolveLocale()).toBe('en');

      const syncErrors = [
        captureError(() => need('MISSING_VAR_XYZ')),
        captureError(() => validateAlnumSecret('CHANGE_ME', 'PWD')),
        captureError(() => validateDbName('admin', 'DB')),
        captureError(() => validateDbName('bad db', 'DB')),
        captureError(() => parseExtraApps('onlytwo:parts', 'app')),
        captureError(() => parseExtraApps('app:u:p', 'app')),
        captureError(() => intEnv('BAD_INT', 7, 1)),
        captureError(() => intEnv('BAD_INT', 4, 0)),
        captureError(() => mongoTarget()),
        captureError(() => parseRsMembersList('invalid-member')),
        captureError(() => buildMongoUri('u', 'p')),
      ];
      for (const err of syncErrors) {
        expect(err).toBeInstanceOf(FatalError);
        expect(err.message).not.toMatch(CJK_RE);
      }

      const dir = makeTempDir();
      const pathErr = await captureAsyncError(() =>
        resolveBackupArchivePath('../evil.gz', dir),
      );
      expect(pathErr.message).not.toMatch(CJK_RE);

      const diskErr = await captureAsyncError(() =>
        assertEnoughDiskSpace({
          dir,
          minFreeMb: 1024,
          estimatedNewBytes: 1024 * 1024,
          readFs: async () => ({ bavail: 10, bsize: 4096, frsize: 4096 }),
        }),
      );
      expect(diskErr.message).not.toMatch(CJK_RE);
      expect(diskErr.message).toContain('Insufficient free disk space');
    } finally {
      restore();
    }
  });
});

describe('生成的运维脚本双语实测 (CODD_LANG > .env CODD_LOCALE > zh)', () => {
  test('backup.ts / restore.ts / drill.ts / init.js / tune-linux-host.sh 零 CJK 且优先级正确', () => {
    const dir = makeTempDir();
    const resEn = generateBundle({
      workDir: dir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      locale: 'en',
      manifest: {
        mode: 'single',
        name: 'opsen',
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [{ os: 'linux', backupDir: '/home/ops/bak' }],
      },
    });
    const bDir = resEn.bundleDirs[0]!;
    const cleanEnv = { ...process.env };
    delete cleanEnv.CODD_LANG;
    delete cleanEnv.CODD_LOCALE;
    delete cleanEnv.MONGO_BACKUP_USER;
    delete cleanEnv.MONGO_BACKUP_PASSWORD;

    const runSub = (cmd: string, args: string[], env: NodeJS.ProcessEnv) =>
      spawnSync(cmd, args, {
        cwd: bDir,
        encoding: 'utf8',
        env,
        timeout: 25_000,
      });

    // 1) 从 locale=en 生成目录直接跑 backup.ts / restore.ts / drill.ts (读取 .env 的 CODD_LOCALE=en)
    for (const script of ['backup.ts', 'restore.ts', 'drill.ts']) {
      const helpRun = runSub('bun', [join(bDir, script), '--help'], cleanEnv);
      expect(helpRun.status, `${script} --help: ${helpRun.stderr}`).toBe(0);
      expect(helpRun.stdout, `${script} --help`).toContain('Usage:');
      expect(helpRun.stdout, `${script} --help`).not.toMatch(CJK_RE);
    }

    const enEnv = { ...cleanEnv, CODD_LANG: 'en' };
    const zhEnv = { ...cleanEnv, CODD_LANG: 'zh' };

    const restoreNoArgEn = runSub('bun', [join(bDir, 'restore.ts')], cleanEnv);
    expect(restoreNoArgEn.status).toBe(1);
    expect(restoreNoArgEn.stdout).toContain('Error:');
    expect(restoreNoArgEn.stdout).not.toMatch(CJK_RE);

    const restoreNoYesEn = runSub(
      'bun',
      [join(bDir, 'restore.ts'), 'mongo-app-20261119_033000.archive.gz'],
      cleanEnv,
    );
    expect(restoreNoYesEn.status).toBe(1);
    expect(restoreNoYesEn.stdout).toContain('Pass --yes to confirm');
    expect(restoreNoYesEn.stdout).not.toMatch(CJK_RE);

    const restoreZh = runSub('bun', [join(bDir, 'restore.ts')], zhEnv);
    expect(restoreZh.status).toBe(1);
    expect(restoreZh.stdout).toContain('错误:');

    const backupBadDb = runSub('bun', [join(bDir, 'backup.ts'), 'unknown_db'], {
      ...enEnv,
      MONGO_BACKUP_PASSWORD: 'TestBackupPassword123',
      MONGO_APP_PASSWORD: 'TestAppPassword123',
    });
    expect(backupBadDb.status).toBe(1);
    expect(backupBadDb.stdout).toContain('is not configured in .env');
    expect(backupBadDb.stdout).not.toMatch(CJK_RE);

    const drillBadArg = runSub(
      'bun',
      [join(bDir, 'drill.ts'), '../escape.gz'],
      enEnv,
    );
    expect(drillBadArg.status).toBe(1);
    expect(drillBadArg.stdout).toContain('Error:');
    expect(drillBadArg.stdout).not.toMatch(CJK_RE);

    // 2) init.js 双语求值 (校验失败 + RS_ROLE=secondary 退出提示 + CODD_LANG 覆盖 CODD_LOCALE)
    const initSrc = readFileSync(join(bDir, 'init.js'), 'utf8');
    const initPrefix = initSrc.slice(0, initSrc.indexOf('const directUri ='));
    const runInit = (
      envMap: Record<string, string>,
    ): { exitCode: number | null; output: string } => {
      const logs: string[] = [];
      let exitCode: number | null = null;
      const fn = new Function('process', 'print', 'quit', initPrefix);
      try {
        fn(
          { env: envMap },
          (m: string) => logs.push(m),
          (c: number) => {
            exitCode = c;
            throw new Error(`QUIT_${c}`);
          },
        );
      } catch (e) {
        if (!String(e).includes('QUIT_')) throw e;
      }
      return { exitCode, output: logs.join('\n') };
    };

    const validInitEnv: Record<string, string> = {
      MONGO_INITDB_ROOT_USERNAME: 'root',
      MONGO_INITDB_ROOT_PASSWORD: 'RootPassword123',
      MONGO_APP_DATABASE: 'app',
      MONGO_APP_USER: 'appu',
      MONGO_APP_PASSWORD: 'AppPassword123',
      MONGO_BACKUP_USER: 'backup',
      MONGO_BACKUP_PASSWORD: 'BackupPassword123',
      RS_ROLE: 'secondary',
    };
    const secEn = runInit({ ...validInitEnv, CODD_LOCALE: 'en' });
    expect([secEn.exitCode, secEn.output.includes('Secondary mode')]).toEqual([
      0,
      true,
    ]);
    expect(secEn.output).not.toMatch(CJK_RE);

    const errEn = runInit({
      ...validInitEnv,
      MONGO_APP_DATABASE: 'admin',
      CODD_LOCALE: 'zh',
      CODD_LANG: 'en',
    });
    expect([errEn.exitCode, errEn.output.includes('Error:')]).toEqual([
      1,
      true,
    ]);
    expect(errEn.output).not.toMatch(CJK_RE);

    const secZh = runInit({
      ...validInitEnv,
      CODD_LOCALE: 'en',
      CODD_LANG: 'zh',
    });
    expect([secZh.exitCode, secZh.output.includes('从节点模式')]).toEqual([
      0,
      true,
    ]);

    // 3) tune-linux-host.sh 双语与语法校验 (POSIX)
    if (process.platform !== 'win32') {
      const tunePath = join(bDir, 'tune-linux-host.sh');
      expect(runSub('sh', ['-n', tunePath], cleanEnv).status).toBe(0);

      const tuneHelpEn = runSub('sh', [tunePath, '--help'], cleanEnv);
      expect(tuneHelpEn.status).toBe(0);
      expect(tuneHelpEn.stdout).toContain('Usage:');
      expect(tuneHelpEn.stdout).not.toMatch(CJK_RE);

      const tuneBadEn = runSub('sh', [tunePath, '--unknown'], cleanEnv);
      expect(tuneBadEn.status).toBe(1);
      expect(tuneBadEn.stdout).toContain('Usage:');
      expect(tuneBadEn.stdout).not.toMatch(CJK_RE);

      const tuneZh = runSub('sh', [tunePath, '--help'], zhEnv);
      expect(tuneZh.status).toBe(0);
      expect(tuneZh.stdout).toContain('用法:');
    }
  }, 30_000);
});

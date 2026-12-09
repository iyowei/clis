/**
 * `@iyowei/codd-cli` 英文 Apple HIG 排版、干跑公式卡片与独立 `lang` 持久化端到端测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { displayWidth } from '@iyowei/cli-i18n';

const CLI = fileURLToPath(new URL('./cli.ts', import.meta.url));
const tmpDirs: string[] = [];

afterEach(() => {
  for (const d of tmpDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true });
  }
}, 20_000);

function makeTempDir(): string {
  const dir = join(
    tmpdir(),
    `codd-i18n-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
  );
  mkdirSync(dir, { recursive: true });
  tmpDirs.push(dir);
  return dir;
}

const CJK_RE = /[\u4e00-\u9fff]/;

function makeIsoEnv(home: string, osLocale = 'zh-CN'): NodeJS.ProcessEnv {
  const clean: NodeJS.ProcessEnv = { ...process.env };
  delete clean.CODD_HOME;
  return {
    ...clean,
    HOME: home,
    USERPROFILE: home,
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
    XDG_DATA_HOME: join(home, '.local', 'share'),
    NO_COLOR: '1',
    CLIS_TEST_OS_LOCALE: osLocale,
  };
}

function runCodd(
  cwd: string,
  args: string[],
  env: NodeJS.ProcessEnv,
  input?: string,
) {
  return spawnSync('bun', [CLI, ...args], {
    cwd,
    encoding: 'utf8',
    env,
    ...(input !== undefined ? { input } : {}),
    timeout: 20_000,
  });
}

describe('codd-cli 英文界面与独立语言偏好', () => {
  test('中文系统下 codd lang en 持久化切换为英文并正确渲染 init / --dry-run / --help', () => {
    const home = makeTempDir();
    const work = makeTempDir();
    const cleanEnv: NodeJS.ProcessEnv = { ...process.env };
    delete cleanEnv.CODD_HOME;
    const env = {
      ...cleanEnv,
      HOME: home,
      USERPROFILE: home,
      APPDATA: join(home, 'AppData', 'Roaming'),
      LOCALAPPDATA: join(home, 'AppData', 'Local'),
      XDG_DATA_HOME: join(home, '.local', 'share'),
      NO_COLOR: '1',
      CLIS_TEST_OS_LOCALE: 'zh-Hans-SG',
    };

    const r1 = spawnSync('bun', [CLI, '--help'], {
      cwd: work,
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(r1.status).toBe(0);
    expect(r1.stdout).toContain('MongoDB 部署配置生成器');

    const r2 = spawnSync('bun', [CLI, 'lang', 'en'], {
      cwd: work,
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(r2.status).toBe(0);
    expect(r2.stdout).toContain('Language Updated');

    const r3 = spawnSync('bun', [CLI, '--help'], {
      cwd: work,
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(r3.status).toBe(0);
    expect(r3.stdout).toContain('MongoDB 9.0 Provisioning Generator');
    expect(r3.stdout).toContain('Commands');
    expect(r3.stdout).toContain('--lang <lang>');
    expect(r3.stdout).toContain(
      'https://github.com/iyowei/clis/tree/main/packages/codd-cli',
    );

    const rInit = spawnSync('bun', [CLI, 'init'], {
      cwd: work,
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(rInit.status).toBe(0);
    expect(rInit.stdout).toContain('Starter Templates Exported');

    const rDry = spawnSync(
      'bun',
      [CLI, 'mongodb-2c2g.example.json', '--dry-run'],
      {
        cwd: work,
        encoding: 'utf8',
        env,
        timeout: 20_000,
      },
    );
    expect(rDry.status).toBe(0);
    expect(rDry.stdout).toContain('Optimal Sizing Parameters');
    expect(rDry.stdout).toContain('WiredTiger Cache');
    expect(rDry.stdout).toContain('Dry-Run Preview (No Files Written)');
    expect(rDry.stdout).not.toMatch(/[\u4e00-\u9fff]/);
    expect(rDry.stderr).not.toMatch(/[\u4e00-\u9fff]/);

    const rOverride = spawnSync('bun', [CLI, '--help', '--lang', 'zh'], {
      cwd: work,
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(rOverride.status).toBe(0);
    expect(rOverride.stdout).toContain('MongoDB 部署配置生成器');

    // 前置 --lang 路由到 update / lang 子命令帮助页且零中文泄漏
    const cjkRe = /[\u4e00-\u9fff]/;
    const rUpd = spawnSync('bun', [CLI, '--lang', 'en', 'update', '--help'], {
      cwd: work,
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(rUpd.status).toBe(0);
    expect(rUpd.stdout).toContain('CODD UPDATE');
    expect(rUpd.stdout).not.toMatch(cjkRe);

    const rLang = spawnSync('bun', [CLI, '--lang', 'en', 'lang', '--help'], {
      cwd: work,
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(rLang.status).toBe(0);
    expect(rLang.stdout).toContain('CODD LANG');
    expect(rLang.stdout).not.toMatch(cjkRe);

    // 缺失清单与非法 JSON 在英文模式下零中文泄漏
    const rMissing = spawnSync(
      'bun',
      [CLI, '--lang', 'en', join(work, 'missing-manifest.json')],
      {
        cwd: work,
        encoding: 'utf8',
        env,
        timeout: 20_000,
      },
    );
    expect(rMissing.status).toBe(1);
    expect(rMissing.stderr).toContain('Manifest file not found');
    expect(rMissing.stderr).not.toMatch(cjkRe);

    // 统一 --json 契约: init / --dry-run / 错误结构化 JSON
    const rInitJson = spawnSync('bun', [CLI, 'init', '--json'], {
      cwd: work,
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(rInitJson.status).toBe(0);
    expect(JSON.parse(rInitJson.stdout)).toMatchObject({ ok: true });

    const rDryJson = spawnSync(
      'bun',
      [CLI, 'mongodb-2c2g.example.json', '--dry-run', '--json'],
      {
        cwd: work,
        encoding: 'utf8',
        env,
        timeout: 20_000,
      },
    );
    expect(rDryJson.status).toBe(0);
    expect(JSON.parse(rDryJson.stdout)).toMatchObject({
      ok: true,
      dryRun: true,
      mode: 'single',
    });

    const rErrJson = spawnSync(
      'bun',
      [CLI, '--lang', 'en', join(work, 'missing-manifest.json'), '--json'],
      { cwd: work, encoding: 'utf8', env, timeout: 20_000 },
    );
    expect(rErrJson.status).toBe(1);
    expect(JSON.parse(rErrJson.stderr)).toMatchObject({
      ok: false,
      error: { code: 'CONFIG_ERROR' },
    });

    const alignedChecks: ReadonlyArray<{
      stdout: string;
      sections: string[];
    }> = [
      {
        stdout: r3.stdout,
        sections: ['Commands', 'Options', 'Examples', 'Exit Codes'],
      },
      {
        stdout: rOverride.stdout,
        sections: ['子命令', '选项', '示例', '退出码'],
      },
    ];
    for (const { stdout, sections } of alignedChecks) {
      const alignedSet = new Set(sections);
      let section = '';
      const cols = new Set<number>();
      for (const line of stdout.split('\n')) {
        const trimmed = line.trim();
        if (/^  \S/.test(line)) {
          section = trimmed;
          continue;
        }
        if (!alignedSet.has(section) || trimmed === '') continue;
        const contMatch = /^( {5,})(\S.*)$/.exec(line);
        if (contMatch) {
          cols.add(contMatch[1]!.length - 4);
          continue;
        }
        const rowMatch = /^(    .+?)( {2,})(\S.*)$/.exec(line);
        expect(rowMatch, `未匹配两栏行: ${line}`).not.toBeNull();
        cols.add(displayWidth(rowMatch![1]!.slice(4)) + rowMatch![2]!.length);
      }
      expect(cols.size).toBe(1);
    }
  }, 60_000);
});

describe('codd-cli --lang en / --lang en --json 原生零 CJK 端到端契约', () => {
  test('含告警的 --dry-run 与正式生成在 --lang en 与 --lang en --json 下 stdout/stderr 零 CJK', () => {
    const env = makeIsoEnv(makeTempDir());
    const work = makeTempDir();
    const warnManifestPath = join(work, 'warn.json');
    writeFileSync(
      warnManifestPath,
      JSON.stringify(
        {
          mode: 'single',
          name: 'enapp',
          port: 27017,
          hardware: {
            cpuCores: 1,
            memoryGb: 1,
            diskGb: 20,
            workload: 'balanced',
            expectedAppConnections: 500,
          },
          apps: [{ db: 'shop', user: 'shopu' }],
          nodes: [
            {
              os: 'macos',
              bindIp: '0.0.0.0',
              backupDir: '/private/var/mongo-bak',
            },
          ],
        },
        null,
        2,
      ),
      'utf8',
    );

    const rPlanText = runCodd(
      work,
      ['--lang', 'en', warnManifestPath, '--dry-run'],
      env,
    );
    expect(rPlanText.status, rPlanText.stderr).toBe(0);
    expect(rPlanText.stdout).toContain('WiredTiger Cache');
    expect(rPlanText.stdout).toContain('--dry-run validation');
    expect(rPlanText.stdout).not.toMatch(CJK_RE);
    expect(rPlanText.stderr).not.toMatch(CJK_RE);

    const rPlanJson = runCodd(
      work,
      ['--lang', 'en', warnManifestPath, '--dry-run', '--json'],
      env,
    );
    expect(rPlanJson.status, rPlanJson.stderr).toBe(0);
    expect(rPlanJson.stdout).not.toMatch(CJK_RE);
    expect(rPlanJson.stderr).not.toMatch(CJK_RE);
    const planPayload = JSON.parse(rPlanJson.stdout) as {
      ok: boolean;
      sizing: {
        hardwareSummary: string;
        steps: Array<{ label: string }>;
      };
      warnings: string[];
    };
    expect(planPayload.ok).toBe(true);
    expect(planPayload.sizing.hardwareSummary).toContain('Cores');
    expect(planPayload.sizing.steps[0]?.label).toBe('WiredTiger Cache');
    expect(planPayload.warnings.length).toBeGreaterThanOrEqual(4);

    const rGenText = runCodd(work, ['--lang', 'en', warnManifestPath], env);
    expect(rGenText.status, rGenText.stderr).toBe(0);
    expect(rGenText.stdout).toContain('Deployment Bundle Ready');
    expect(rGenText.stdout.replace(/\s+/g, '')).toContain('/Users/<username>');
    expect(rGenText.stdout).not.toMatch(CJK_RE);
    expect(rGenText.stderr).not.toMatch(CJK_RE);

    const rGenJson = runCodd(
      work,
      ['--lang', 'en', warnManifestPath, '--json'],
      env,
    );
    expect(rGenJson.status, rGenJson.stderr).toBe(0);
    expect(rGenJson.stdout).not.toMatch(CJK_RE);
    expect(rGenJson.stderr).not.toMatch(CJK_RE);
    expect(JSON.parse(rGenJson.stdout)).toMatchObject({
      ok: true,
      dryRun: false,
      mode: 'single',
    });
  }, 60_000);
});

describe('codd-cli --lang en / --lang en --json 错误与向导零 CJK 契约', () => {
  test('缺失/损坏清单、校验错误、损坏状态与管道向导纠错在 --lang en 与 --json 下零 CJK', () => {
    const env = makeIsoEnv(makeTempDir());
    const work = makeTempDir();
    const badJsonFile = join(work, 'broken.json');
    writeFileSync(badJsonFile, '{ broken', 'utf8');

    const invalidCases: Array<[string, Record<string, unknown>]> = [
      [
        'invalid-fp.json',
        {
          mode: 'single',
          name: 'a',
          fingerprint: 'abcdef123456',
          apps: [{ db: 'app', user: 'appu' }],
          nodes: [{ os: 'linux', backupDir: '/home/ops/bak' }],
        },
      ],
      [
        'invalid-db.json',
        {
          mode: 'single',
          name: 'a',
          apps: [{ db: 'admin', user: 'appu' }],
          nodes: [{ os: 'linux', backupDir: '/home/ops/bak' }],
        },
      ],
      [
        'invalid-path.json',
        {
          mode: 'single',
          name: 'a',
          apps: [{ db: 'app', user: 'appu' }],
          nodes: [{ os: 'linux', backupDir: '/etc/mongo' }],
        },
      ],
      [
        'invalid-ssh.json',
        {
          mode: 'single',
          name: 'a',
          apps: [{ db: 'app', user: 'appu' }],
          nodes: [
            {
              os: 'linux',
              backupDir: '/home/ops/bak',
              sshTarget: 'ssh -J jump host',
            },
          ],
        },
      ],
    ];
    const errorManifests = [join(work, 'missing.json'), badJsonFile];
    for (const [fname, obj] of invalidCases) {
      const p = join(work, fname);
      writeFileSync(p, JSON.stringify(obj, null, 2), 'utf8');
      errorManifests.push(p);
    }

    for (const manifestPath of errorManifests) {
      const rText = runCodd(work, ['--lang', 'en', manifestPath], env);
      expect(rText.status, manifestPath).toBe(1);
      expect(rText.stdout, manifestPath).not.toMatch(CJK_RE);
      expect(rText.stderr, manifestPath).not.toMatch(CJK_RE);

      const rJson = runCodd(
        work,
        ['--lang', 'en', manifestPath, '--json'],
        env,
      );
      expect(rJson.status, `${manifestPath} --json`).toBe(1);
      expect(rJson.stdout, `${manifestPath} --json`).not.toMatch(CJK_RE);
      expect(rJson.stderr, `${manifestPath} --json`).not.toMatch(CJK_RE);
      const parsed = JSON.parse(rJson.stderr) as {
        ok: boolean;
        error: { code: string; message: string };
      };
      expect(parsed.ok).toBe(false);
      expect(parsed.error.code).toBe('CONFIG_ERROR');
      expect(parsed.error.message).not.toMatch(CJK_RE);
    }

    // 损坏伴生锁文件在 --lang en --json 下零 CJK
    const validPath = join(work, 'valid.json');
    writeFileSync(
      validPath,
      JSON.stringify({
        mode: 'single',
        name: 'stapp',
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [{ os: 'linux', backupDir: '/home/ops/bak' }],
      }),
      'utf8',
    );
    writeFileSync(join(work, 'valid.lock.json'), '{ corrupt', 'utf8');
    const rCorrupt = runCodd(
      work,
      ['--lang', 'en', '--local', validPath, '--json'],
      env,
    );
    expect(rCorrupt.status).toBe(1);
    expect(rCorrupt.stdout).not.toMatch(CJK_RE);
    expect(rCorrupt.stderr).not.toMatch(CJK_RE);
    expect(JSON.parse(rCorrupt.stderr)).toMatchObject({
      ok: false,
      error: { code: 'CONFIG_ERROR' },
    });

    // 英文管道向导 (含内联校验纠错) 零 CJK
    const wizInput = [
      '1',
      'wizapp',
      '27117',
      '1',
      '1',
      'admin:u',
      'app:appu',
      '1',
      '127.0.0.1',
      'ssh -J jump host',
      '',
      '/etc/bak',
      '/home/ops/srv/backups',
    ].join('\n');
    const rWiz = runCodd(
      work,
      ['--lang', 'en', 'wizard', '--dry-run'],
      env,
      `${wizInput}\n`,
    );
    expect(rWiz.status, rWiz.stderr).toBe(0);
    const collapsed = rWiz.stdout.replace(/\s+/g, ' ');
    expect(collapsed).toContain('reserved');
    expect(collapsed).toContain('protected system directory');
    expect(collapsed).toContain('does not support passing -J');
    expect(rWiz.stdout).not.toMatch(CJK_RE);
    expect(rWiz.stderr).not.toMatch(CJK_RE);
  }, 60_000);
});

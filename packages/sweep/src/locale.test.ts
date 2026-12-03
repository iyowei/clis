/**
 * `@iyowei/sweep` 原生双语 (`locale: 'en'` / 默认 `'zh'`) 契约测试:
 * 覆盖分类、规则校验、配置加载、迁移、扫描、体积统计、安全闸、跳过集册、删除/回收站与编排全链路,
 * 确认 `locale: 'en'` 产出零中文字符 (`!/[\u4e00-\u9fff]/`), 缺省保持中文向后兼容。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { classifyTarget } from './classify.ts';
import { loadConfig, loadResolvedConfig } from './config.ts';
import { removeTargets } from './delete.ts';
import { SweepError } from './errors.ts';
import { POSIX_STYLE, validateTargets } from './guard.ts';
import { applyMigration, convertV1ToV2, detectMigration } from './migrate.ts';
import { validateRuleMatch } from './rules.ts';
import { createScanner } from './scan.ts';
import { createDuSizer } from './size-du.ts';
import { createJsSizer } from './size-js.ts';
import { collectSkips, crossDeviceNote } from './skip.ts';
import { createSweeper } from './sweep.ts';
import { moveToTrash } from './trash.ts';

const CJK_RE = /[\u4e00-\u9fff]/;
const realpathNative = realpathSync.native ?? realpathSync;

const dirs: string[] = [];
afterEach(() => {
  for (const dir of dirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function makeTempDir(prefix = 'sweep-locale-'): string {
  const dir = realpathNative(mkdtempSync(join(tmpdir(), prefix)));
  dirs.push(dir);
  return dir;
}

async function catchSweepError(
  fn: () => Promise<unknown>,
): Promise<SweepError> {
  try {
    await fn();
  } catch (error) {
    expect(error).toBeInstanceOf(SweepError);
    return error as SweepError;
  }
  throw new Error('Expected SweepError to be thrown');
}

function catchSyncSweepError(fn: () => unknown): SweepError {
  try {
    fn();
  } catch (error) {
    expect(error).toBeInstanceOf(SweepError);
    return error as SweepError;
  }
  throw new Error('Expected synchronous SweepError to be thrown');
}

describe('@iyowei/sweep locale: en 原生英文零中文 (分类 / 规则 / 配置 / 迁移)', () => {
  test('classifyTarget / validateRuleMatch / skip / crossDeviceNote: 英文无 CJK 且默认保持中文', () => {
    const c1 = classifyTarget('/Users/demo/.bun/cache/node_modules', {
      home: '/Users/demo',
      style: POSIX_STYLE,
      locale: 'en',
    });
    const c2 = classifyTarget('/opt/node/v22/lib/node_modules', {
      home: '/Users/demo',
      style: POSIX_STYLE,
      locale: 'en',
    });
    const c3 = classifyTarget('/Users/demo/.hidden/app/node_modules', {
      home: '/Users/demo',
      style: POSIX_STYLE,
      locale: 'en',
    });
    for (const c of [c1, c2, c3]) {
      expect(c.kind).toBe('suspect-install-tree');
      expect(c.reason).toBeDefined();
      expect(c.reason!).not.toMatch(CJK_RE);
    }

    // 默认保持中文兼容
    const cDefault = classifyTarget('/opt/node/v22/lib/node_modules', {
      home: '/Users/demo',
      style: POSIX_STYLE,
    });
    expect(cDefault.reason).toContain('父目录为 lib');

    for (const bad of ['', ' a ', '*', 'a/b', '\u0001x', '*.*']) {
      const msg = validateRuleMatch(bad, 'en');
      expect(msg).not.toBeNull();
      expect(msg!).not.toMatch(CJK_RE);
    }

    expect(crossDeviceNote('on-path', 'en')).not.toMatch(CJK_RE);
    expect(crossDeviceNote('target-itself', 'en')).not.toMatch(CJK_RE);

    const book = collectSkips(
      [
        { target: '/w/lib/node_modules', bytes: 100, suspect: true },
        { target: '/w/mnt/node_modules', bytes: 200, suspect: false },
        { target: '/w/vol/node_modules', bytes: 300, suspect: false },
        {
          target: '/w/err/node_modules',
          bytes: undefined,
          unmeasuredReason: 'permission denied',
          suspect: false,
        },
      ],
      new Map([
        ['/w/mnt/node_modules', 'on-path'],
        ['/w/vol/node_modules', 'target-itself'],
      ]),
      { releaseSuspects: false },
      'en',
    );
    expect(book.entries.length).toBe(4);
    for (const entry of book.entries) expect(entry.note).not.toMatch(CJK_RE);
    for (const line of book.trailer) expect(line).not.toMatch(CJK_RE);
    for (const hint of book.hints.values()) expect(hint).not.toMatch(CJK_RE);
  });

  test('loadConfig / loadResolvedConfig: 缺失、坏 JSON、旧版本、形状错误均输出纯英文', async () => {
    const base = makeTempDir();
    const missingPath = join(base, 'missing.json');
    const absentErr = await catchSweepError(() =>
      loadResolvedConfig(
        { path: missingPath, source: 'flag' },
        { homedir: base, locale: 'en' },
      ),
    );
    expect(absentErr.code).toBe('CONFIG_ABSENT');
    expect(absentErr.message).not.toMatch(CJK_RE);

    const badJsonPath = join(base, 'bad.json');
    writeFileSync(badJsonPath, '{invalid');
    const jsonErr = await catchSweepError(() =>
      loadConfig(badJsonPath, { homedir: base, locale: 'en' }),
    );
    expect(jsonErr.code).toBe('CONFIG_CORRUPT_JSON');
    expect(jsonErr.message).not.toMatch(CJK_RE);

    const v1Path = join(base, 'v1.json');
    writeFileSync(v1Path, JSON.stringify({ roots: [base] }));
    const v1Err = await catchSweepError(() =>
      loadConfig(v1Path, { homedir: base, locale: 'en' }),
    );
    expect(v1Err.code).toBe('CONFIG_NEEDS_MIGRATION');
    expect(v1Err.message).not.toMatch(CJK_RE);

    const shapeCases = [
      { version: 2, extra: 1 },
      { version: 2, roots: [] },
      { version: 2, presets: { node: { enabled: true } } },
      { version: 2, presets: { unknown: {} } },
      {
        version: 2,
        rules: [{ name: 'bad', kind: 'file', match: '*.*' }],
      },
    ];
    for (let i = 0; i < shapeCases.length; i += 1) {
      const p = join(base, `shape-${i}.json`);
      writeFileSync(p, JSON.stringify(shapeCases[i]));
      const err = await catchSweepError(() =>
        loadConfig(p, { homedir: base, locale: 'en' }),
      );
      expect(err.code).toBe('CONFIG_CORRUPT_SHAPE');
      expect(err.message).not.toMatch(CJK_RE);
    }
  });

  test('convertV1ToV2 / detectMigration / applyMigration: 迁移失败与拒绝原因均为纯英文', async () => {
    const base = makeTempDir();
    for (const raw of [
      null,
      { roots: [base], bogus: true },
      { version: 9, roots: [base] },
      { roots: [] },
      { roots: [base], exclude: 'bad' },
      { roots: [base], include: 123 },
    ]) {
      const res = convertV1ToV2(raw, base, 'en');
      expect(res.ok).toBe(false);
      if (!res.ok) expect(res.reason).not.toMatch(CJK_RE);
    }

    const futureCfg = join(base, 'future.json');
    writeFileSync(futureCfg, JSON.stringify({ version: 9, roots: [base] }));
    const detectedFuture = await detectMigration(
      { path: futureCfg, source: 'flag' },
      { homedir: base, locale: 'en' },
    );
    expect(detectedFuture.state).toBe('unsupported');
    if (detectedFuture.state === 'unsupported') {
      expect(detectedFuture.reason).not.toMatch(CJK_RE);
    }

    const v1Cfg = join(base, 'v1.json');
    writeFileSync(v1Cfg, JSON.stringify({ roots: [base] }));
    const detected = await detectMigration(
      { path: v1Cfg, source: 'flag' },
      { homedir: base, locale: 'en' },
    );
    expect(detected.state).toBe('migratable');
    if (detected.state === 'migratable') {
      const fixedDate = new Date(2026, 0, 2, 3, 4, 5);
      // 预占备份文件触发 wx 冲突
      writeFileSync(join(base, 'v1.json.20260102_030405.modified'), 'occupied');
      const err = await catchSweepError(() =>
        applyMigration(detected, { now: () => fixedDate, locale: 'en' }),
      );
      expect(err.code).toBe('CONFIG_MIGRATION_FAILED');
      expect(err.message).not.toMatch(CJK_RE);
    }
  });
});

describe('@iyowei/sweep locale: en 原生英文零中文 (扫描 / 体积 / 安全闸 / 清理编排)', () => {
  test('scan / size / guard / removeTargets / moveToTrash: 告警、拒绝、取消与回收站错误全纯英文', async () => {
    const base = makeTempDir();
    const missingRoot = join(base, 'does-not-exist');
    const fileRoot = join(base, 'not-a-dir');
    writeFileSync(fileRoot, 'hello');

    const scanRes = await createScanner().scan({
      roots: [missingRoot, fileRoot],
      exclude: [],
      include: [],
      locale: 'en',
    });
    expect(scanRes.warnings.length).toBe(2);
    for (const w of scanRes.warnings) expect(w.message).not.toMatch(CJK_RE);

    const abortedController = new AbortController();
    abortedController.abort();
    const scanCancel = await catchSweepError(() =>
      createScanner().scan({
        roots: [base],
        exclude: [],
        include: [],
        signal: abortedController.signal,
        locale: 'en',
      }),
    );
    expect(scanCancel.code).toBe('CANCELLED');
    expect(scanCancel.message).not.toMatch(CJK_RE);

    const duMissing = await createDuSizer(null).measure([join(base, 'a')], {
      locale: 'en',
    });
    for (const w of duMissing.warnings) expect(w.message).not.toMatch(CJK_RE);
    for (const u of duMissing.unmeasured) expect(u.reason).not.toMatch(CJK_RE);

    const jsVanished = await createJsSizer().measure([join(base, 'vanished')], {
      locale: 'en',
    });
    for (const w of jsVanished.warnings) expect(w.message).not.toMatch(CJK_RE);

    const realDir = join(base, 'real-ws');
    const nm = join(realDir, 'app', 'node_modules');
    mkdirSync(nm, { recursive: true });
    const linkRoot = join(base, 'link-ws');
    symlinkSync(realDir, linkRoot);

    const valRes = await validateTargets(
      [
        join(realDir, 'app', 'not-nm'),
        join(realDir, 'missing', 'node_modules'),
        join(linkRoot, 'app', 'node_modules'),
        nm,
        nm,
      ],
      { roots: [linkRoot, realDir], home: base, locale: 'en' },
    );
    expect(valRes.rejected.length).toBeGreaterThanOrEqual(3);
    for (const r of valRes.rejected) expect(r.message).not.toMatch(CJK_RE);

    const rmRes = await removeTargets([join(base, 'outside', 'node_modules')], {
      roots: [{ configured: realDir, real: realDir }],
      locale: 'en',
    });
    expect(rmRes.aborted).toBeDefined();
    expect(rmRes.aborted!.message).not.toMatch(CJK_RE);

    const trashUnsupported = await moveToTrash(join(base, 'x'), {
      platform: 'freebsd' as NodeJS.Platform,
      locale: 'en',
    });
    expect(trashUnsupported.ok).toBe(false);
    if (!trashUnsupported.ok) {
      expect(trashUnsupported.message).not.toMatch(CJK_RE);
    }
  });

  test('createSweeper({ locale: "en" }): 构造错误、plan 与 run 全产物零中文', async () => {
    const argErr = catchSyncSweepError(() =>
      createSweeper({ roots: ['relative/path'], locale: 'en' }),
    );
    expect(argErr.code).toBe('INVALID_ARGUMENT');
    expect(argErr.message).not.toMatch(CJK_RE);

    const base = makeTempDir();
    const projNm = join(base, 'app', 'node_modules');
    const suspectNm = join(base, 'lib', 'node_modules');
    mkdirSync(projNm, { recursive: true });
    mkdirSync(suspectNm, { recursive: true });
    writeFileSync(join(base, 'app', 'package.json'), '{}');
    writeFileSync(join(base, 'lib', 'package.json'), '{}');
    writeFileSync(join(projNm, 'a.txt'), 'data');
    writeFileSync(join(suspectNm, 'b.txt'), 'data');

    const missingRoot = join(base, 'ghost-root');
    const sweeper = createSweeper({
      roots: [base, missingRoot],
      exclude: [],
      home: base,
      presets: { node: {} },
      locale: 'en',
    });
    expect(sweeper.options.locale).toBe('en');

    const plan = await sweeper.plan();
    expect(plan.warnings.length).toBe(1);
    expect(plan.skipped.length).toBe(1);
    expect(plan.trailer?.length).toBe(1);
    expect(JSON.stringify(plan)).not.toMatch(CJK_RE);

    const report = await sweeper.run();
    expect(report.status).toBe('executed');
    expect(JSON.stringify(report)).not.toMatch(CJK_RE);
  });
});

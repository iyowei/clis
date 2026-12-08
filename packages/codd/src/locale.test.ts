/**
 * `@iyowei/codd` 原生双语 (`locale: 'en'` / 默认 `'zh'`) 契约单测:
 * 覆盖硬件公式、清单/路径/IP/SSH 校验、模板定位与渲染、状态机与排他锁及 `generateBundle` 全路径,
 * 断言 `locale: 'en'` 下全部 API 返回值 (`hardwareSummary` / `steps` / `warnings` / `nextSteps`) 与抛出异常零 CJK 泄漏。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { formatUploadNextStep } from './emit-podman-helpers.ts';
import {
  type CoddLocale,
  ConfigError,
  type DeployManifest,
  SizingError,
  TemplateRenderError,
  assertBunEngineCompatible,
  computeSizing,
  digitalRoot,
  generateBundle,
  parseSshInput,
  readInstanceLock,
  renderTemplate,
  resolveTemplateRoot,
  validateAppInput,
  validateManifest,
  validateNodeBindIp,
  validateSafeAbsPath,
  withStateLock,
} from './index.ts';

const CJK_RE = /[\u4e00-\u9fff]/;

const expectNoCjk = (text: string, label?: string): void => {
  expect(text, label).not.toMatch(CJK_RE);
};

const noop = (): number => 1;

const captureError = (fn: () => unknown): Error => {
  try {
    fn();
  } catch (err) {
    return err instanceof Error ? err : new Error(String(err));
  }
  throw new Error('Expected function to throw');
};

const tempDirs: string[] = [];
const makeTempDir = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'codd-locale-test-'));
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
});

const baseSingle = (): DeployManifest => ({
  mode: 'single',
  name: 'app',
  apps: [{ db: 'app', user: 'appu' }],
  nodes: [{ os: 'linux', backupDir: '/home/ops/srv/backups' }],
});

describe('@iyowei/codd 公式推导原生双语 (computeSizing)', () => {
  test('locale=en 输出原生英文 hardwareSummary / steps / warnings / SizingError, 默认仍为中文', () => {
    const zhDefault = computeSizing({ cpuCores: 2, memoryGb: 2, diskGb: 32 });
    expect(zhDefault.hardwareSummary).toContain('核');
    expect(zhDefault.steps[0]?.label).toBe('热数据内存缓存');

    const cases = [
      { cpuCores: 1, memoryGb: 1, diskGb: 20, workload: 'balanced' as const },
      {
        cpuCores: 2,
        memoryGb: 2,
        diskGb: 32,
        workload: 'balanced' as const,
        expectedAppConnections: 500,
      },
      {
        cpuCores: 4,
        memoryGb: 8,
        diskGb: 100,
        workload: 'write-heavy' as const,
      },
      {
        cpuCores: 8,
        memoryGb: 16,
        diskGb: 250,
        workload: 'read-heavy' as const,
      },
    ];
    for (const hw of cases) {
      const s = computeSizing(hw, 'en');
      expectNoCjk(s.hardwareSummary, 'hardwareSummary');
      expectNoCjk(s.formulaSummary, 'formulaSummary');
      expect(s.steps.length).toBe(6);
      for (const step of s.steps) {
        expectNoCjk(step.label, `${step.key}.label`);
        expectNoCjk(step.value, `${step.key}.value`);
        expectNoCjk(step.formula, `${step.key}.formula`);
        expectNoCjk(step.plainReason, `${step.key}.plainReason`);
      }
      for (const w of s.warnings) expectNoCjk(w, 'sizing.warning');
    }

    const sLow = computeSizing(
      { cpuCores: 1, memoryGb: 1, diskGb: 20, expectedAppConnections: 500 },
      'en',
    );
    expect(sLow.warnings.length).toBe(2);
    expect(sLow.hardwareSummary).toContain('Cores');
    expect(sLow.steps[0]?.label).toBe('WiredTiger Cache');

    const badHwCases = [
      { cpuCores: 0, memoryGb: 4, diskGb: 50 },
      { cpuCores: 2, memoryGb: 0, diskGb: 50 },
      { cpuCores: 2, memoryGb: 4, diskGb: 5 },
      { cpuCores: 2, memoryGb: 4, diskGb: 50, expectedAppConnections: 0 },
      {
        cpuCores: 2,
        memoryGb: 4,
        diskGb: 50,
        workload: 'invalid' as 'balanced',
      },
    ];
    for (const hw of badHwCases) {
      const err = captureError(() => computeSizing(hw, 'en'));
      expect(err).toBeInstanceOf(SizingError);
      expectNoCjk(err.message);
    }

    expectNoCjk(captureError(() => digitalRoot(0, 'en')).message);
  });
});

describe('@iyowei/codd 校验 / SSH / 模板渲染原生英文零 CJK', () => {
  test('validateManifest、细粒度校验、parseSshInput、renderTemplate 与 resolveTemplateRoot 在 locale=en 下零 CJK', () => {
    const en: CoddLocale = 'en';

    for (const p of ['relative/dir', '/path/to/bak', '/etc/bak', '/System/x']) {
      const msg = validateSafeAbsPath(p, 'macos', en);
      expect(msg).not.toBeNull();
      expectNoCjk(msg!, `path=${p}`);
    }
    for (const app of [
      { db: 'bad db', user: 'u' },
      { db: 'admin', user: 'u' },
      { db: 'shop', user: 'CHANGE_ME' },
      { db: 'shop', user: 'shopu', password: 'bad!' },
    ]) {
      const msg = validateAppInput(app, en);
      expect(msg).not.toBeNull();
      expectNoCjk(msg!, `app=${JSON.stringify(app)}`);
    }
    expectNoCjk(validateNodeBindIp('not-ip', 'single', en)!);
    expectNoCjk(validateNodeBindIp('127.0.0.1', 'replica-set', en)!);

    const warnSingle = validateManifest(
      {
        ...baseSingle(),
        port: 27017,
        networkMode: 'host',
        nodes: [{ os: 'linux', bindIp: '0.0.0.0', backupDir: '/home/ops/bak' }],
      },
      en,
    );
    expect(warnSingle.length).toBeGreaterThanOrEqual(2);
    for (const w of warnSingle) expectNoCjk(w, 'warnSingle');

    const warnMacRs = validateManifest(
      {
        mode: 'replica-set',
        name: 'ha',
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [
          { os: 'linux', bindIp: '10.8.0.11', backupDir: '/home/ops/bak' },
          { os: 'linux', bindIp: '10.8.0.12', backupDir: '/home/ops/bak' },
          { os: 'macos', bindIp: '10.8.0.13', backupDir: '/Users/ops/bak' },
        ],
      },
      en,
    );
    expect(warnMacRs.length).toBe(1);
    expectNoCjk(warnMacRs[0]!, 'warnMacRs');

    const badManifests: unknown[] = [
      null,
      { ...baseSingle(), fingerprint: 'deadbeef1234' },
      { ...baseSingle(), overrides: {} },
      { ...baseSingle(), extraField: 1 },
      { ...baseSingle(), $schema: 123 },
      { ...baseSingle(), mode: 'sharded' },
      { ...baseSingle(), name: 'BadName' },
      { ...baseSingle(), networkMode: 'overlay' },
      { ...baseSingle(), port: 80 },
      { ...baseSingle(), networkMode: 'host', hostPort: 27118 },
      { ...baseSingle(), multiNetAlias: 'yes' },
      {
        ...baseSingle(),
        hardware: { cpuCores: 2, memoryGb: 4, diskGb: 50, workload: 'bad' },
      },
      {
        ...baseSingle(),
        hardware: {
          cpuCores: 2,
          memoryGb: 4,
          diskGb: 50,
          expectedAppConnections: 0,
        },
      },
      { ...baseSingle(), apps: [] },
      {
        ...baseSingle(),
        apps: [
          { db: 'app', user: 'u1' },
          { db: 'app', user: 'u2' },
        ],
      },
      { ...baseSingle(), auth: { keyFile: 'short' } },
      {
        mode: 'k8s-single',
        name: 'app',
        apps: [{ db: 'app', user: 'appu' }],
        k8s: { serviceType: 'LB' },
      },
      {
        mode: 'k8s-single',
        name: 'app',
        apps: [{ db: 'app', user: 'appu' }],
        k8s: { podAntiAffinity: 'x' },
      },
      { ...baseSingle(), nodes: [] },
      {
        ...baseSingle(),
        networkMode: 'host',
        nodes: [{ os: 'macos', backupDir: '/Users/ops/bak' }],
      },
      { ...baseSingle(), nodes: [{ os: 'linux', backupDir: '/etc/bak' }] },
      {
        ...baseSingle(),
        nodes: [
          { os: 'linux', backupDir: '/home/ops/bak', podmanBin: 'podman;id' },
        ],
      },
      {
        ...baseSingle(),
        nodes: [
          {
            os: 'linux',
            backupDir: '/home/ops/bak',
            sshTarget: 'ssh -J jump host',
          },
        ],
      },
    ];
    for (const m of badManifests) {
      const err = captureError(() => validateManifest(m as DeployManifest, en));
      expect(err).toBeInstanceOf(ConfigError);
      expectNoCjk(err.message, `manifest=${JSON.stringify(m)}`);
    }

    for (const badSsh of [
      '',
      'host;id',
      'ssh -p 99999 host',
      'ssh -i -bad host',
      'ssh -l bad/user host',
      'ssh -F /tmp/cfg host',
      'ssh -Z host',
      'ssh',
      'user@@host',
    ]) {
      const err = captureError(() => parseSshInput(badSsh, 'sshTarget', en));
      expect(err).toBeInstanceOf(ConfigError);
      expectNoCjk(err.message, `ssh=${badSsh}`);
    }

    expectNoCjk(
      captureError(() => assertBunEngineCompatible('>=99.0.0', '1.4.5', en))
        .message,
    );
    const tplMissing = captureError(() =>
      renderTemplate('a.tmpl', '{{MISSING}}', {}, en),
    );
    expect(tplMissing).toBeInstanceOf(TemplateRenderError);
    expectNoCjk(tplMissing.message);

    const tplBrace = captureError(() =>
      renderTemplate('b.tmpl', '{{leftover', {}, en),
    );
    expect(tplBrace).toBeInstanceOf(TemplateRenderError);
    expectNoCjk(tplBrace.message);

    const emptyDir = makeTempDir();
    const fakeMod = join(emptyDir, 'index.js');
    writeFileSync(fakeMod, '', 'utf8');
    expectNoCjk(
      captureError(() =>
        resolveTemplateRoot(undefined, pathToFileURL(fakeMod).href, en),
      ).message,
    );
  });
});

describe('@iyowei/codd generateBundle 与 state 锁/损坏原生英文零 CJK', () => {
  test('dryRun / single / replica-set / 文件与状态错误在 locale=en 下零 CJK', () => {
    const dir = makeTempDir();
    const outDir = join(dir, 'dist');
    const stateDir = join(dir, 'state');

    const missingErr = captureError(() =>
      generateBundle({
        workDir: dir,
        manifestPath: 'does-not-exist.json',
        locale: 'en',
      }),
    );
    expect(missingErr.message).toContain('Manifest file not found');
    expectNoCjk(missingErr.message);

    const badJsonPath = join(dir, 'bad.json');
    writeFileSync(badJsonPath, '{ bad', 'utf8');
    const parseErr = captureError(() =>
      generateBundle({ workDir: dir, manifestPath: badJsonPath, locale: 'en' }),
    );
    expect(parseErr.message).toContain('Failed to parse JSON manifest');
    expectNoCjk(parseErr.message);

    const dryRes = generateBundle({
      workDir: dir,
      outDir,
      globalStateDir: stateDir,
      dryRun: true,
      locale: 'en',
      manifest: {
        mode: 'single',
        name: 'preview',
        port: 27017,
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [{ os: 'linux', bindIp: '0.0.0.0', backupDir: '/home/ops/bak' }],
      },
    });
    expectNoCjk(dryRes.sizing.hardwareSummary);
    for (const step of dryRes.sizing.steps) {
      expectNoCjk(step.label);
      expectNoCjk(step.value);
      expectNoCjk(step.formula);
      expectNoCjk(step.plainReason);
    }
    expect(dryRes.warnings.length).toBeGreaterThanOrEqual(3);
    for (const w of dryRes.warnings) expectNoCjk(w, 'dryRes.warning');
    for (const s of dryRes.nextSteps) expectNoCjk(s, 'dryRes.nextStep');

    const macRes = generateBundle({
      workDir: dir,
      outDir,
      globalStateDir: stateDir,
      locale: 'en',
      manifest: {
        mode: 'single',
        name: 'macdb',
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [{ os: 'macos', backupDir: '/private/var/mongo-bak' }],
      },
    });
    expect(macRes.warnings.some((w) => w.includes('/Users/<username>'))).toBe(
      true,
    );
    for (const w of macRes.warnings) expectNoCjk(w, 'macRes.warning');
    for (const s of macRes.nextSteps) expectNoCjk(s, 'macRes.nextStep');
    expect(macRes.ephemeralCredentials).toBeDefined();
    expectNoCjk(
      JSON.stringify(macRes.ephemeralCredentials),
      'ephemeralCredentials',
    );

    const rotRes = generateBundle({
      workDir: dir,
      outDir,
      globalStateDir: stateDir,
      rotate: 'all',
      locale: 'en',
      manifest: {
        mode: 'single',
        name: 'macdb',
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [{ os: 'macos', backupDir: '/private/var/mongo-bak' }],
      },
    });
    expect(rotRes.warnings.some((w) => w.includes('--rotate-all'))).toBe(true);
    for (const w of rotRes.warnings) expectNoCjk(w, 'rotRes.warning');

    const rsRes = generateBundle({
      workDir: dir,
      outDir,
      globalStateDir: stateDir,
      locale: 'en',
      manifest: {
        mode: 'replica-set',
        name: 'haen',
        hardware: { cpuCores: 4, memoryGb: 8, diskGb: 100 },
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [
          { os: 'linux', bindIp: '10.8.0.11', backupDir: '/home/ops/bak' },
          { os: 'linux', bindIp: '10.8.0.12', backupDir: '/home/ops/bak' },
          { os: 'linux', bindIp: '10.8.0.13', backupDir: '/home/ops/bak' },
        ],
      },
    });
    for (const s of rsRes.nextSteps) expectNoCjk(s, 'rsRes.nextStep');

    const winStep = formatUploadNextStep({
      nodeName: 'main',
      rsRole: 'primary',
      bundleDir: 'C:\\work\\dist\\mongo-app-abc',
      remoteStackDir: '~/srv/stacks/mongo-app-abc',
      parsedSsh: null,
      platform: 'win32',
      locale: 'en',
    });
    expectNoCjk(winStep, 'winStep');

    mkdirSync(stateDir, { recursive: true });
    const lockStateFile = join(stateDir, 'lock-test.lock.json');
    writeFileSync(`${lockStateFile}.lock`, `pid=${process.pid}\n`, 'utf8');
    const lockErr = captureError(() =>
      withStateLock(lockStateFile, noop, 'en'),
    );
    expect(lockErr).toBeInstanceOf(ConfigError);
    expectNoCjk(lockErr.message, 'lockErr');
    rmSync(`${lockStateFile}.lock`, { force: true });

    for (const content of [
      '{ broken',
      '[]',
      JSON.stringify({ schemaVersion: 2, tool: 'codd', fingerprint: '../bad' }),
    ]) {
      writeFileSync(lockStateFile, content, 'utf8');
      const err = captureError(() => readInstanceLock(lockStateFile, 'en'));
      expect(err).toBeInstanceOf(ConfigError);
      expectNoCjk(err.message, `lock=${content}`);
    }
  });
});

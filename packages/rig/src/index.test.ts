import { afterEach, beforeEach, describe, expect, it } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  diagnoseRig,
  listRules,
  parseComposeServices,
  parseContainerfile,
  runRig,
} from './index.ts';

function writeTree(root: string, files: Record<string, string>): void {
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(root, rel);
    mkdirSync(join(abs, '..'), { recursive: true });
    writeFileSync(abs, content, 'utf8');
  }
}

describe('@iyowei/rig core engine', () => {
  let tmpRoot = '';

  beforeEach(() => {
    tmpRoot = mkdtempSync(join(tmpdir(), 'rig-core-test-'));
  });

  afterEach(() => {
    if (tmpRoot) rmSync(tmpRoot, { recursive: true, force: true });
  });

  it('passes strict gate on a hardened Bun + container + compose repo', async () => {
    writeTree(tmpRoot, {
      'package.json': JSON.stringify({
        name: 'demo-svc',
        packageManager: 'bun@1.4.5',
        dependencies: { mongoose: '9.13.2' },
      }),
      'bun.lock': '{}\n',
      '.gitignore': 'node_modules\n.env\n.env.*.local\n',
      '.containerignore': '.git\n.env*\ntest\n',
      Containerfile: [
        'FROM docker.io/oven/bun:1.4.5-alpine AS base',
        'FROM base AS runner',
        'ARG APP_RELEASE=""',
        'WORKDIR /app',
        'RUN apk add --no-cache tzdata',
        'COPY --chown=bun:bun package.json bun.lock ./',
        'RUN bun install --frozen-lockfile --production',
        'COPY --chown=bun:bun src ./src',
        'ENV NODE_ENV=production LOG_FORMAT=json LOG_TO_FILE=false',
        'USER bun',
        'CMD ["bun", "./src/index.ts"]',
      ].join('\n'),
      'compose.yaml': [
        'services:',
        '  api:',
        '    image: demo-svc:1.0.0',
        '    init: true',
        '    read_only: true',
        '    tmpfs:',
        '      - /tmp:rw,noexec,nosuid,size=16m',
        '    security_opt:',
        '      - no-new-privileges:true',
        '    cap_drop:',
        '      - ALL',
        '    stop_grace_period: 10s',
        '    cpus: 2',
        '    mem_limit: 512m',
        '    environment:',
        '      - LOG_FORMAT=json',
        '      - LOG_TO_FILE=false',
        '      - INTERNAL_SECRET',
        '    logging:',
        '      driver: k8s-file',
        '      options:',
        '        max-size: 50m',
        '        max-file: "3"',
        '    healthcheck:',
        '      test: ["CMD", "bun", "-e", "fetch(\'http://127.0.0.1:9292/health\')"]',
        '      interval: 30s',
      ].join('\n'),
      'src/index.ts': [
        'import mongoose from "mongoose";',
        'const srv = Bun.serve({ port: 9292, fetch: () => new Response("ok") });',
        'const conn = mongoose.createConnection(process.env.MONGO_URI!, {',
        '  serverSelectionTimeoutMS: 3000,',
        '  socketTimeoutMS: 5000,',
        '  heartbeatFrequencyMS: 5000,',
        '});',
        'process.once("SIGTERM", async () => { await srv.stop(false); await conn.close(); });',
      ].join('\n'),
    });

    const report = await runRig({
      targetDir: tmpRoot,
      strict: true,
      locale: 'en',
    });

    expect(report.passed).toBe(true);
    expect(report.verdict.failures).toHaveLength(0);
    expect(report.verdict.warnings).toHaveLength(0);
    expect(report.verdict.skipped).toHaveLength(0);
    expect(report.detectedStacks).toEqual(['bun-ts', 'node-ts']);
    expect(report.verdict.executedCount).toBeGreaterThanOrEqual(20);
  });

  it('catches root container, unpinned image, leaked secrets, finite Redis autoReconnect, and compose gaps', async () => {
    writeTree(tmpRoot, {
      'package.json': JSON.stringify({
        name: 'bad-svc',
        dependencies: { foo: '*' },
      }),
      'bun.lock': '{}\n',
      '.gitignore': 'node_modules\n',
      Containerfile: [
        'FROM oven/bun:latest',
        'ENV API_SECRET=super-hardcoded-value',
        'COPY . .',
        'CMD bun run ./src/index.ts',
      ].join('\n'),
      'compose.yaml': [
        'services:',
        '  api:',
        '    image: bad-svc:latest',
        '    environment:',
        '      REDIS_PASS: my-plaintext-secret',
      ].join('\n'),
      'src/index.ts': [
        'const r = new Bun.RedisClient("redis://127.0.0.1:6379", { autoReconnect: true });',
        'const srv = Bun.serve({ port: 3000, fetch: () => new Response("x") });',
        'console.log(r, srv.stop(true));',
      ].join('\n'),
    });

    const report = await runRig({
      targetDir: tmpRoot,
      strict: true,
      locale: 'zh',
    });

    expect(report.passed).toBe(false);
    const failedIds = new Set(report.verdict.failures.map((f) => f.id));
    expect(failedIds.has('container:non-root-user')).toBe(true);
    expect(failedIds.has('container:pinned-base-image')).toBe(true);
    expect(failedIds.has('container:no-secrets-in-env')).toBe(true);
    expect(failedIds.has('container:exec-form-cmd')).toBe(true);
    expect(failedIds.has('container:ignore-env-files')).toBe(true);
    expect(failedIds.has('compose:cap-drop-all')).toBe(true);
    expect(failedIds.has('compose:no-new-privileges')).toBe(true);
    expect(failedIds.has('compose:resource-limits')).toBe(true);
    expect(failedIds.has('compose:healthcheck')).toBe(true);
    expect(failedIds.has('compose:no-hardcoded-secrets')).toBe(true);
    expect(failedIds.has('12f:gitignore-env-secrets')).toBe(true);
    expect(failedIds.has('12f:graceful-sigterm')).toBe(true);
    expect(failedIds.has('stack:bun:redis-finite-reconnect')).toBe(true);
    expect(failedIds.has('stack:node:pinned-deps')).toBe(true);
  });
});

describe('@iyowei/rig waivers, runtime & helpers', () => {
  let tmpRoot = '';

  beforeEach(() => {
    tmpRoot = mkdtempSync(join(tmpdir(), 'rig-core-test-'));
  });

  afterEach(() => {
    if (tmpRoot) rmSync(tmpRoot, { recursive: true, force: true });
  });

  it('supports waivers, --rule narrowing, external --compose with owner=infra-repo, and baseline --diff', async () => {
    const infraDir = mkdtempSync(join(tmpdir(), 'rig-infra-test-'));
    const cacheDir = join(tmpRoot, '.rig-cache');
    try {
      const extCompose = join(infraDir, 'compose.yaml');
      writeFileSync(
        extCompose,
        [
          'services:',
          '  my-svc:',
          '    image: my-svc:1.0.0',
          '    cap_drop:',
          '      - ALL',
          '    security_opt:',
          '      - no-new-privileges:true',
          '    cpus: 1',
          '    mem_limit: 256m',
          '    healthcheck:',
          '      test: ["CMD", "true"]',
          '      interval: 30s',
          '  other-svc:',
          '    image: other:latest',
        ].join('\n'),
        'utf8',
      );
      writeTree(tmpRoot, {
        'go.mod': 'module example.com/svc\n',
        'go.sum': 'example.com/a v1.0.0 h1:abc\n',
        '.gitignore': '.env*\n',
        'main.go':
          'package main\nimport "net/http"\nfunc main() { http.ListenAndServe(":8080", nil) }\n',
      });

      const first = await runRig({
        targetDir: tmpRoot,
        composePaths: [extCompose],
        service: 'my-svc',
        only: ['compose', 'stack'],
        strict: true,
        saveBaseline: true,
        baselineCacheDir: cacheDir,
        locale: 'en',
      });
      expect(first.passed).toBe(false);
      const composeFinding = first.verdict.checks.find(
        (c) => c.id === 'compose:cap-drop-all',
      );
      expect(composeFinding?.owner).toBe('infra-repo');
      expect(
        first.verdict.failures.some(
          (f) => f.id === 'stack:go:http-server-timeouts',
        ),
      ).toBe(true);

      // 单条靶向复测报告必须携带 report.rules
      const single = await runRig({
        targetDir: tmpRoot,
        rules: ['stack:go:http-server-timeouts'],
        waivers: [
          {
            ruleId: 'stack:go:http-server-timeouts',
            reason: 'Behind reverse proxy in dev sandbox',
          },
        ],
        strict: true,
        locale: 'en',
      });
      expect(single.rules).toEqual(['stack:go:http-server-timeouts']);
      expect(single.passed).toBe(true);
      expect(single.verdict.waived).toHaveLength(1);

      // 修复 Go 超时后执行 --diff 应检出 fixed 且 regressed=false
      writeTree(tmpRoot, {
        'main.go':
          'package main\nimport ("net/http"; "os/signal")\nfunc main() { _ = signal.NotifyContext; _ = &http.Server{} }\n',
      });
      const second = await runRig({
        targetDir: tmpRoot,
        composePaths: [extCompose],
        service: 'my-svc',
        only: ['compose', 'stack'],
        strict: true,
        diffBaseline: true,
        baselineCacheDir: cacheDir,
        locale: 'en',
      });
      expect(second.passed).toBe(true);
      expect(second.baselineDiff?.fixed).toContain(
        'stack:go:http-server-timeouts',
      );
      expect(second.baselineDiff?.regressed).toBe(false);
    } finally {
      rmSync(infraDir, { recursive: true, force: true });
    }
  });

  it('runs --runtime live container probe with injected container engine mock', async () => {
    writeTree(tmpRoot, {
      'package.json': '{"name":"rt"}',
      'bun.lock': '{}\n',
      '.gitignore': '.env*\n',
      'src/index.ts': 'process.once("SIGTERM", () => {});',
    });
    const commands: string[][] = [];
    const report = await runRig({
      targetDir: tmpRoot,
      only: ['twelve-factor'],
      runtime: true,
      image: 'demo:verify',
      strict: true,
      locale: 'en',
      deps: {
        resolveBin: (name) => (name === 'podman' ? '/usr/bin/podman' : null),
        execFile: async (_bin, args) => {
          commands.push([...args]);
          if (args[0] === 'inspect' && args[2] === '{{.State.Running}}') {
            return { status: 0, stdout: 'true\n', stderr: '' };
          }
          if (args[0] === 'inspect' && args[2] === '{{.State.ExitCode}}') {
            return { status: 0, stdout: '0\n', stderr: '' };
          }
          if (args[0] === 'logs') {
            return {
              status: 0,
              stdout:
                '{"time":"2026-12-08T00:00:00Z","level":"info","msg":"started"}\n',
              stderr: '',
            };
          }
          return { status: 0, stdout: 'ok\n', stderr: '' };
        },
      },
    });
    expect(report.passed).toBe(true);
    expect(
      commands.some((c) => c[0] === 'run' && c.includes('--read-only')),
    ).toBe(true);
    expect(commands.some((c) => c[0] === 'rm' && c[1] === '-f')).toBe(true);
  });

  it('exposes parsers, rule catalog, and doctor diagnostics cleanly', () => {
    const cf = parseContainerfile(
      'FROM alpine:3.20\nRUN apk add \\\n  --no-cache tzdata\nUSER nobody\n',
    );
    expect(cf.stageCount).toBe(1);
    expect(cf.instructions).toHaveLength(3);

    const svcs = parseComposeServices(
      'services:\n  web:\n    read_only: true\n    init: true\n',
    );
    expect(svcs[0]?.name).toBe('web');
    expect(svcs[0]?.readOnly).toBe(true);

    expect(listRules().length).toBeGreaterThanOrEqual(24);
    const doc = diagnoseRig({ targetDir: tmpRoot, locale: 'en' });
    expect(doc.tool).toBe('rig');
    expect(doc.schemaVersion).toBe(1);
  });
});

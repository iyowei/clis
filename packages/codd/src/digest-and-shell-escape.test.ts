/**
 * 镜像 `@sha256:` 摘要钉死与上传指引 POSIX Shell 转义加固专项回归测试:
 * 1) `imageTag` / `bunImage` 正反例校验 (含标准 tag、`tag@sha256:<64hex>`、`sha256:<64hex>`、`@sha256:<64hex>`),
 *    验证 Podman compose + `.env` / Makefile 与 Helm 均拼出合法镜像坐标且无 `mongo:@sha256:` 畸形拼接;
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  ConfigError,
  type DeployManifest,
  generateBundle,
  validateManifest,
} from './index.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);

const DIGEST =
  '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef';

const tempDirs: string[] = [];
const makeTempDir = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'codd-digest-esc-'));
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

const baseSingle = (): DeployManifest => ({
  mode: 'single',
  name: 'app',
  apps: [{ db: 'app', user: 'appu' }],
  nodes: [{ os: 'linux', backupDir: '/home/ops/srv/backups' }],
});

/** 轻量模拟 podman-compose 对 `${VAR}` / `${VAR:?msg}` / `${VAR:-def}` 的环境变量求值 */
const expandComposeVars = (
  text: string,
  envMap: Record<string, string>,
): string =>
  text.replace(
    /\$\{([A-Z0-9_]+)(?::([?-])([^}]*))?\}/g,
    (_full, name: string, op?: string, fallback?: string) => {
      const val = envMap[name];
      if (val !== undefined && val !== '') return val;
      if (op === '-') return fallback ?? '';
      throw new Error(`Missing required compose var ${name}`);
    },
  );

const parseDotEnv = (raw: string): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const line of raw.split('\n')) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const eq = trimmed.indexOf('=');
    if (eq > 0) out[trimmed.slice(0, eq)] = trimmed.slice(eq + 1);
  }
  return out;
};

describe('镜像 @sha256: 摘要钉死校验与拼接', () => {
  test('允许标准 tag / tag@sha256:<64hex> / sha256:<64hex> / @sha256:<64hex> 与 bunImage 摘要, 严格拦截畸形输入', () => {
    const validPatches: Array<Partial<DeployManifest>> = [
      { imageTag: '9.0.8' },
      { imageTag: `9.0.8@sha256:${DIGEST}` },
      { imageTag: `sha256:${DIGEST}` },
      { imageTag: `@sha256:${DIGEST}` },
      { bunImage: 'oven/bun:1.4.5-slim' },
      { bunImage: `oven/bun:1.4.5-slim@sha256:${DIGEST}` },
      { bunImage: `oven/bun@sha256:${DIGEST}` },
    ];
    for (const patch of validPatches) {
      expect(
        () => validateManifest({ ...baseSingle(), ...patch }),
        JSON.stringify(patch),
      ).not.toThrow();
    }

    const invalidPatches: Array<Partial<DeployManifest>> = [
      { imageTag: '' },
      { imageTag: `9.0.8@sha256:${DIGEST.slice(0, 63)}` },
      { imageTag: `9.0.8@sha256:${DIGEST}0` },
      { imageTag: `9.0.8@sha256:${'g'.repeat(64)}` },
      { imageTag: `9.0.8@sha256:${'A'.repeat(64)}` },
      { imageTag: `9.0.8@md5:${'a'.repeat(32)}` },
      { imageTag: `sha256:${DIGEST.slice(0, 63)}` },
      { imageTag: '@sha256:' },
      { imageTag: `:@sha256:${DIGEST}` },
      { imageTag: `@@sha256:${DIGEST}` },
      { imageTag: `9.0.8 @sha256:${DIGEST}` },
      { imageTag: `9.0.8@sha256:${DIGEST}\nevil: 1` },
      { imageTag: `9.0.8@sha256:${DIGEST};id` },
      { imageTag: `sha256:${DIGEST}$(id)` },
      { imageTag: `9.0.8@sha256:${DIGEST}@sha256:${DIGEST}` },
      { bunImage: 'oven/bun@sha256:short' },
      { bunImage: `oven/bun@sha256:${'A'.repeat(64)}` },
      { bunImage: `oven/bun@md5:${'a'.repeat(32)}` },
      { bunImage: `oven/bun:1.4.5-slim@sha256:${DIGEST};id` },
      { imageName: `mongo@sha256:${DIGEST}` },
    ];
    for (const patch of invalidPatches) {
      expect(
        () => validateManifest({ ...baseSingle(), ...patch }),
        JSON.stringify(patch),
      ).toThrow(ConfigError);
    }
  });

  test('Podman compose / Makefile 与 Helm 正确拼接 mongo:tag@sha256 与 mongo@sha256, 绝不出现 mongo:@sha256:', () => {
    const dir = makeTempDir();
    const shortHex = DIGEST.slice(0, 12);
    const cases: Array<{
      name: string;
      imageTag: string;
      expectedMongoImg: string;
      expectedToolsImg: string;
    }> = [
      {
        name: 'tagplain',
        imageTag: '9.0.8',
        expectedMongoImg: 'mongo:9.0.8',
        expectedToolsImg: 'mongo-tools:9.0.8',
      },
      {
        name: 'tagpin',
        imageTag: `9.0.8@sha256:${DIGEST}`,
        expectedMongoImg: `mongo:9.0.8@sha256:${DIGEST}`,
        expectedToolsImg: `mongo-tools:9.0.8-${shortHex}`,
      },
      {
        name: 'puredig',
        imageTag: `sha256:${DIGEST}`,
        expectedMongoImg: `mongo@sha256:${DIGEST}`,
        expectedToolsImg: `mongo-tools:sha256-${shortHex}`,
      },
      {
        name: 'atdig',
        imageTag: `@sha256:${DIGEST}`,
        expectedMongoImg: `mongo@sha256:${DIGEST}`,
        expectedToolsImg: `mongo-tools:sha256-${shortHex}`,
      },
    ];

    for (const c of cases) {
      const res = generateBundle({
        workDir: dir,
        templateDir: SOURCE_TEMPLATE_ROOT,
        manifest: {
          ...baseSingle(),
          name: c.name,
          imageTag: c.imageTag,
          bunImage: `oven/bun:1.4.5-slim@sha256:${DIGEST}`,
        },
      });
      const bDir = res.bundleDirs[0]!;
      const envMap = parseDotEnv(readFileSync(join(bDir, '.env'), 'utf8'));
      const rawCompose = readFileSync(join(bDir, 'podman-compose.yml'), 'utf8');
      const expanded = expandComposeVars(rawCompose, envMap);

      expect(expanded, c.name).not.toContain('mongo:@sha256:');
      expect(expanded, c.name).not.toContain('mongo:sha256:');
      const mongoImgMatches = expanded.match(
        new RegExp(`image: ${c.expectedMongoImg.replaceAll('.', '\\.')}`, 'g'),
      );
      expect(mongoImgMatches?.length, c.name).toBe(2);
      expect(expanded, c.name).toContain(`MONGO_IMAGE: ${c.expectedMongoImg}`);
      expect(expanded, c.name).toContain(`image: ${c.expectedToolsImg}`);
      expect(expanded, c.name).toContain(
        `BUN_IMAGE: oven/bun:1.4.5-slim@sha256:${DIGEST}`,
      );

      // 校验 mongo-tools 本地 tag 严格符合 OCI tag 字符集 (不含 @ 与 :)
      const toolsTagPart = c.expectedToolsImg.split(':')[1]!;
      expect(/^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$/.test(toolsTagPart)).toBe(
        true,
      );
      const makefile = readFileSync(join(bDir, 'Makefile'), 'utf8');
      expect(makefile).not.toContain(`:${c.imageTag}@`);
    }

    // K8s Helm 模板同样不拼出 mongo:@sha256: / mongo:sha256:
    const helmProbe = spawnSync('helm', ['version', '--short'], {
      stdio: 'ignore',
      timeout: 20_000,
    });
    if (helmProbe.status === 0) {
      for (const [kName, tag, want] of [
        ['kdig1', `9.0.8@sha256:${DIGEST}`, `mongo:9.0.8@sha256:${DIGEST}`],
        ['kdig2', `sha256:${DIGEST}`, `mongo@sha256:${DIGEST}`],
        ['kdig3', `@sha256:${DIGEST}`, `mongo@sha256:${DIGEST}`],
      ] as const) {
        const kRes = generateBundle({
          workDir: dir,
          templateDir: SOURCE_TEMPLATE_ROOT,
          manifest: {
            mode: 'k8s-single',
            name: kName,
            imageTag: tag,
            apps: [{ db: 'app', user: 'appu' }],
          },
        });
        const kDir = kRes.bundleDirs[0]!;
        const tpl = spawnSync(
          'helm',
          [
            'template',
            kName,
            join(kDir, 'chart'),
            '-f',
            join(kDir, 'values.generated.yaml'),
          ],
          { encoding: 'utf8', timeout: 25_000 },
        );
        expect(tpl.status, tpl.stderr).toBe(0);
        expect(tpl.stdout).toContain(`image: "${want}"`);
        expect(tpl.stdout).not.toContain('mongo:@sha256:');
        expect(tpl.stdout).not.toContain('mongo:sha256:');
      }
    }
  }, 30_000);
});

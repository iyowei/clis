/**
 * `@iyowei/db-state` Node.js 双运行时冒烟测试: 验证构建产物 `dist/index.js` 在原生 Node 22+ 下可零异常导入与执行。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const DIST_ENTRY = join(PKG_ROOT, 'dist', 'index.js');

describe('@iyowei/db-state Node.js 双运行时冒烟', () => {
  test.skipIf(!existsSync(DIST_ENTRY))(
    'Node.js 原生导入 dist/index.js 并执行核心纯函数',
    () => {
      const url = pathToFileURL(DIST_ENTRY).href;
      const script = [
        `import * as m from ${JSON.stringify(url)};`,
        `if (m.defaultManifestFileName('codd', 'mongodb-shared') !== 'mongodb-shared.json') process.exit(2);`,
        `if (m.dedupeStackNameSegment('redis', 'redis-cache') !== 'redis-cache') process.exit(3);`,
        `if (m.normalizeHostKey({ sshTarget: 'ops@10.0.0.10' }) !== 'host:10.0.0.10') process.exit(4);`,
        `console.log('NODE_OK');`,
      ].join('\n');

      const res = spawnSync('node', ['--input-type=module', '-e', script], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      });
      expect(res.error).toBeUndefined();
      expect(res.status).toBe(0);
      expect(res.stdout.trim()).toBe('NODE_OK');
    },
    30_000,
  );
});

/**
 * `sweep-cli` 配置落盘与 `nonexistent/..` 路径防绕过回归测试 (R13-B04)。
 */
import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { firstSymlinkOnTarget } from '@iyowei/sweep';

import {
  pathExists,
  pathIsNonRegular,
  rootIsDirectory,
  writeConfigFile,
} from './config-io.ts';
import { runInitDefault } from './init.ts';

describe('R13-B04: sweep init 与 writeConfigFile 防 nonexistent/.. 绕过与空目录污染', () => {
  test('nonexistent/../victim.json 阻断非交互静默覆写、既有目录与点段叶路径且绝不建垃圾目录', async () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'sweep-r13-b04-')));
    try {
      const ghostDir = join(base, 'nonexistent');
      const victim = join(base, 'victim.json');
      writeFileSync(victim, '{"version":2,"roots":["/keep"]}\n', 'utf8');
      const subdir = join(base, 'subdir');
      mkdirSync(subdir, { recursive: true });

      const warns: string[] = [];
      const resExist = await runInitDefault({
        configPath: `${ghostDir}/../victim.json`,
        configExists: pathExists,
        configIsDirectory: rootIsDirectory,
        configIsNonRegular: pathIsNonRegular,
        firstSymlinkOnTarget,
        writeFile: writeConfigFile,
        home: base,
        locale: 'en',
        interactive: false,
        color: false,
        print: () => {},
        warn: (l) => warns.push(l),
      });
      expect(resExist.state).toBe('conflict');
      expect(existsSync(ghostDir)).toBe(false);
      expect(readFileSync(victim, 'utf8')).toContain('"/keep"');

      const resDir = await runInitDefault({
        configPath: `${ghostDir}/../subdir`,
        configExists: pathExists,
        configIsDirectory: rootIsDirectory,
        configIsNonRegular: pathIsNonRegular,
        firstSymlinkOnTarget,
        writeFile: writeConfigFile,
        home: base,
        locale: 'en',
        interactive: false,
        color: false,
        print: () => {},
        warn: (l) => warns.push(l),
      });
      expect(resDir.state).toBe('conflict');
      expect(existsSync(ghostDir)).toBe(false);

      await expect(
        writeConfigFile(`${ghostDir}/.`, '{"version":2}\n'),
      ).rejects.toThrow(/invalid path/i);
      expect(existsSync(ghostDir)).toBe(false);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });
});

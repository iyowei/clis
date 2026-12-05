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
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  detectMigration,
  firstSymlinkOnTarget,
  loadConfig,
} from '@iyowei/sweep';

import { reportConfig } from './cli-commands.ts';
import {
  firstNonDirectoryAncestor,
  pathExists,
  pathIsNonRegular,
  rootIsDirectory,
  writeConfigFile,
} from './config-io.ts';
import { collapseConfigPath } from './init-parse.ts';
import { runInitDefault } from './init.ts';
import { runMigrationFlow } from './migrate-cli.ts';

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

  test('R14-B04: POSIX 反斜杠路径不误用 win32 归一化且 nonexistent/../cfg.json 读写/迁移/查询对称', async () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'sweep-r14-b04-')));
    try {
      if (process.platform !== 'win32') {
        const bsDir = join(base, 'dir\\sub');
        const bsFile = `${bsDir}/config.json`;
        expect(collapseConfigPath(bsFile, 'linux')).toBe(bsFile);
        await writeConfigFile(
          bsFile,
          `${JSON.stringify({ version: 2, roots: [base], presets: { node: {} }, rules: [] })}\n`,
        );
        expect(existsSync(bsFile)).toBe(true);
        const loadedBs = await loadConfig(bsFile, { homedir: base });
        expect(loadedBs.state).toBe('ok');
      }

      const ghostCfg = `${join(base, 'nonexistent')}/../sym-cfg.json`;
      const collapsedCfg = join(base, 'sym-cfg.json');
      const initRes = await runInitDefault({
        configPath: ghostCfg,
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
        warn: () => {},
      });
      expect(initRes.state).toBe('written');
      expect(existsSync(join(base, 'nonexistent'))).toBe(false);
      expect(existsSync(collapsedCfg)).toBe(true);

      const loaded = await loadConfig(ghostCfg, { homedir: base });
      expect(loaded.state).toBe('ok');

      const out: string[] = [];
      const rc = await reportConfig(
        { path: ghostCfg, source: 'flag' },
        false,
        (l) => out.push(l),
        'en',
        true,
      );
      expect(rc).toBe(0);
      expect(JSON.parse(out.join('\n'))).toMatchObject({
        ok: true,
        path: collapsedCfg,
        exists: true,
      });

      const v1Collapsed = join(base, 'v1.json');
      writeFileSync(v1Collapsed, `${JSON.stringify({ roots: [base] })}\n`);
      const mig = await detectMigration(
        { path: `${join(base, 'ghost-m')}/../v1.json`, source: 'flag' },
        { homedir: base, locale: 'en' },
      );
      expect(mig.state).toBe('migratable');
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('R15-B05 / NB-1: 前导空白+sym/..、非目录祖先、同文件自穿越均被写/读/查/迁移全链拦截, migrate 折叠态幂等', async () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'sweep-r15-b05-')));
    try {
      if (process.platform !== 'win32') {
        const outside = join(base, 'outside');
        mkdirSync(outside, { recursive: true });
        const sym = join(base, 'sym');
        symlinkSync(outside, sym);
        const paddedSym = ` ${sym}/../escaped.json `;
        await expect(
          writeConfigFile(paddedSym, '{"version":2}\n'),
        ).rejects.toThrow(/symlink/i);
        expect(existsSync(join(base, 'escaped.json'))).toBe(false);

        const initSym = await runInitDefault({
          configPath: paddedSym,
          configExists: pathExists,
          configIsDirectory: rootIsDirectory,
          configIsNonRegular: pathIsNonRegular,
          firstSymlinkOnTarget,
          firstNonDirAncestor: firstNonDirectoryAncestor,
          writeFile: writeConfigFile,
          home: base,
          locale: 'en',
          interactive: false,
          color: false,
          print: () => {},
          warn: () => {},
        });
        expect(initSym.state).toBe('conflict');
        expect(existsSync(join(base, 'escaped.json'))).toBe(false);
      }

      // 非目录祖先与同文件自穿越均拒写拒读
      const blocker = join(base, 'blocker');
      writeFileSync(blocker, '{"version":2,"roots":["/a"]}\n', 'utf8');
      await expect(
        writeConfigFile(`${blocker}/../cfg.json`, '{"version":2}\n'),
      ).rejects.toThrow(/non-directory ancestor/i);
      await expect(
        writeConfigFile(`${blocker}/../blocker`, '{"version":2}\n'),
      ).rejects.toThrow(/non-directory ancestor/i);
      await expect(
        loadConfig(`${blocker}/../blocker`, { homedir: base, locale: 'en' }),
      ).rejects.toThrow(/not a directory/i);

      // nonexistent/.. 下 v2 migrate 幂等退 none (不误报不存在) 且旧路径可探测
      const v2File = join(base, 'v2.json');
      writeFileSync(
        v2File,
        `${JSON.stringify({ version: 2, roots: [base], presets: { node: {} }, rules: [] })}\n`,
      );
      const warns: string[] = [];
      const migFlow = await runMigrationFlow({
        resolved: {
          path: `${join(base, 'ghost-idemp')}/../v2.json`,
          source: 'flag',
        },
        explicit: true,
        interactive: false,
        colors: { stdout: false, stderr: false },
        home: base,
        locale: 'en',
        print: () => {},
        warn: (l) => warns.push(l),
        notice: () => {},
      });
      expect(migFlow.state).toBe('none');
      expect(warns).toEqual([]);

      if (process.platform !== 'win32') {
        const xdgBase = join(base, 'xdg-root');
        const legacyFile = join(xdgBase, 'sweep-node-modules', 'config.json');
        mkdirSync(join(xdgBase, 'sweep-node-modules'), { recursive: true });
        writeFileSync(legacyFile, `${JSON.stringify({ roots: [base] })}\n`);
        const legacyMig = await detectMigration(
          {
            path: `${xdgBase}/ghost-xdg/../sweep/config.json`,
            source: 'platform-default',
          },
          {
            platform: 'linux',
            homedir: base,
            env: { XDG_CONFIG_HOME: `${xdgBase}/ghost-xdg/..` },
            locale: 'en',
          },
        );
        expect(legacyMig.state).toBe('migratable');
      }
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });
});

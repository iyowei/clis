import { describe, expect, test } from 'bun:test';

import {
  cpSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { syncAllLaunchers } from './generate-launchers.ts';
import { REPO_ROOT } from './lint-doc-shared.ts';

describe('启动器单源模板生成与防漂移守卫', () => {
  test('工作区全部 CLI 启动器与单源模板逐字节一致', () => {
    const manifest = JSON.parse(
      readFileSync(join(REPO_ROOT, 'tools.manifest.json'), 'utf8'),
    ) as { tools: Array<{ runtime?: string }> };
    const bunTools = manifest.tools.filter(
      (t) => t.runtime !== 'native-binary',
    );
    const res = syncAllLaunchers({ root: REPO_ROOT, checkOnly: true });
    expect(res.checkedFiles).toBe(bunTools.length * 5);
    expect(res.drifted).toEqual([]);
  });

  test('任意手改任一 CLI 启动器文件均被 check 模式精准拦截并可一键修复', () => {
    const tmp = mkdtempSync(join(tmpdir(), 'clis-launchers-'));
    try {
      cpSync(join(REPO_ROOT, 'package.json'), join(tmp, 'package.json'));
      for (const pkg of [
        'sweep-cli',
        'codd-cli',
        'fan-cli',
        'wake-cli',
        'create-clis',
      ]) {
        cpSync(
          join(REPO_ROOT, 'packages', pkg, 'package.json'),
          join(tmp, 'packages', pkg, 'package.json'),
          {
            recursive: true,
          },
        );
        cpSync(
          join(REPO_ROOT, 'packages', pkg, 'bin'),
          join(tmp, 'packages', pkg, 'bin'),
          {
            recursive: true,
          },
        );
      }

      const target = join(tmp, 'packages', 'wake-cli', 'bin', 'wake');
      writeFileSync(target, `${readFileSync(target, 'utf8')}\n# tampered\n`);
      const bad = syncAllLaunchers({ root: tmp, checkOnly: true });
      expect(bad.drifted).toEqual(['packages/wake-cli/bin/wake']);

      const fixed = syncAllLaunchers({ root: tmp, checkOnly: false });
      expect(fixed.updated).toEqual(['packages/wake-cli/bin/wake']);
      expect(syncAllLaunchers({ root: tmp, checkOnly: true }).drifted).toEqual(
        [],
      );
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

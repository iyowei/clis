/**
 * Homebrew 离线捆绑包测试共享夹具 (避免 `*.test.ts` 互相导入导致重复注册执行)。
 */
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import {
  type DiscoveredHomebrewCli,
  computeSha256Hex,
} from './homebrew-formula-core.ts';

export function installMockPureJsDeps(packageDir: string): void {
  for (const [dep, ver] of [
    ['axe-core', '4.14.1'],
    ['lighthouse', '13.7.0'],
  ] as const) {
    const depDir = join(packageDir, 'node_modules', dep);
    mkdirSync(depDir, { recursive: true });
    writeFileSync(
      join(depDir, 'package.json'),
      JSON.stringify({ name: dep, version: ver, scripts: { test: 'echo ok' } }),
    );
    writeFileSync(join(depDir, 'index.js'), `export default "${dep}";\n`);
  }
}

export function createCleanPackageFixture(
  rootDir: string,
  opts: { withDeps?: boolean } = {},
): { packageDir: string; cliJs: Buffer } {
  const packageDir = join(rootDir, 'package');
  mkdirSync(join(packageDir, 'bin'), { recursive: true });
  mkdirSync(join(packageDir, 'dist'), { recursive: true });
  const cliJs = Buffer.from('console.log("rim-ok");\n', 'utf8');
  writeFileSync(
    join(packageDir, 'package.json'),
    JSON.stringify(
      {
        name: '@iyowei/rim-cli',
        version: '1.0.0',
        type: 'module',
        bin: { rim: 'bin/rim.mjs' },
        dependencies: { 'axe-core': '4.14.1', lighthouse: '13.7.0' },
      },
      null,
      2,
    ),
  );
  writeFileSync(join(packageDir, 'bin', 'rim.mjs'), '#!/usr/bin/env node\n');
  writeFileSync(
    join(packageDir, 'bin', 'bunfig.toml'),
    'env = false\npreload = []\n',
  );
  writeFileSync(join(packageDir, 'dist', 'cli.js'), cliJs);
  writeFileSync(
    join(packageDir, 'dist', 'manifest.json'),
    JSON.stringify({ schemaVersion: 1, cliSha256: computeSha256Hex(cliJs) }),
  );
  if (opts.withDeps === true) installMockPureJsDeps(packageDir);
  return { packageDir, cliJs };
}

export const RIM_CLI_FIXTURE: DiscoveredHomebrewCli = {
  formula: 'rim',
  packageName: '@iyowei/rim-cli',
  dir: 'packages/rim-cli',
  workspaceVersion: '1.0.0',
  binRel: 'bin/rim.mjs',
  license: 'MIT',
  desc: 'All-in-one black-box website audit and release gate CLI',
  homepage: 'https://github.com/iyowei/clis/tree/main/packages/rim-cli',
  macosOnly: false,
  testHelpMatch: 'Usage',
  runtimeDeps: ['axe-core', 'lighthouse'],
  bundleMode: 'offline-bundle',
  eligible: true,
};

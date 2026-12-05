import { describe, expect, test } from 'bun:test';

import { resolveHookCommand } from './generate-hooks.ts';

describe('R18 create-clis Win32 PATH 设备前缀守卫', () => {
  test('R18-NB01: resolveHookCommand 跳过 Win32 设备命名空间 PATH 条目 (\\\\?\\ / \\\\.\\)', () => {
    const hit = resolveHookCommand('git', {
      platform: 'win32',
      pathEnv: '\\\\?\\C:\\bin;\\\\.\\C:\\tools;C:\\Program Files\\Git\\cmd',
      fileProbe: (p) =>
        p === '\\\\?\\C:\\bin\\git.exe' ||
        p === '\\\\.\\C:\\tools\\git.exe' ||
        p === 'C:\\Program Files\\Git\\cmd\\git.exe',
    });
    expect(hit).toEqual({
      command: 'C:\\Program Files\\Git\\cmd\\git.exe',
      isBatch: false,
    });
  });
});

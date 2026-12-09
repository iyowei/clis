import { describe, expect, test } from 'bun:test';

import { ConfigError } from '@iyowei/codd';
import { buildCleanupDistHint, buildEphemeralNotice } from '@iyowei/db-state';

import { parseCliArgs } from './args.ts';
import {
  displayWidth,
  formatEphemeralCredentialsLines,
  formatNextStepsLines,
  parseNextStepDisplay,
  stripAnsi,
} from './ui/index.ts';

const CJK_RE = /[\u4e00-\u9fff]/;

describe('outcome-widgets: 一次性凭据卡片与后续步骤视图', () => {
  test('渲染对齐无右框的一次性凭据卡 (含 replica-set keyFile), 无 ==== 残线且不重复提示', () => {
    const prevNoColor = process.env.NO_COLOR;
    process.env.NO_COLOR = '1';
    try {
      const lines = formatEphemeralCredentialsLines(
        {
          notice: buildEphemeralNotice('zh'),
          reason: 'initial',
          system: {
            root: { user: 'root', password: 'pw-root-123' },
            backup: { user: 'backup', password: 'pw-backup-456' },
          },
          keyFile: 'BASE64KEYFILETOKEN123456',
          apps: [
            {
              id: 'orders',
              user: 'ordersu',
              password: 'pw-orders-789',
              uris: [
                'mongodb://ordersu:pw-orders-789@127.0.0.1:27117/orders?authSource=orders&directConnection=true',
              ],
            },
          ],
          cleanupHint: buildCleanupDistHint('zh'),
        },
        { locale: 'zh', boxW: 72 },
      );

      const joined = lines.join('\n');
      expect(joined).toBe(stripAnsi(joined));
      expect(joined).not.toContain('====');
      expect(joined).not.toContain('[!]');
      expect(joined.split('1Password').length - 1).toBe(1);
      const keyLine = lines.find((l) => l.includes('BASE64KEYFILETOKEN123456'));
      expect(keyLine?.trim()).toBe('BASE64KEYFILETOKEN123456');
      const uriLine = lines.find((l) => l.includes('mongodb://ordersu:'));
      expect(uriLine?.trim()).toBe(
        'mongodb://ordersu:pw-orders-789@127.0.0.1:27117/orders?authSource=orders&directConnection=true',
      );
      for (const line of lines) {
        if (line.includes('mongodb://')) continue;
        expect(displayWidth(line)).toBeLessThanOrEqual(74);
      }

      const enLines = formatEphemeralCredentialsLines(
        {
          notice: buildEphemeralNotice('en'),
          reason: 'rotate-all',
          system: { root: { user: 'root', password: 'pw-r' } },
          keyFile: 'KF',
        },
        { locale: 'en', boxW: 64 },
      );
      expect(enLines.join('\n')).not.toMatch(CJK_RE);
      expect(enLines.join('\n')).toContain('One-Time Credentials');
      expect(enLines.join('\n')).toContain('Replica Set KeyFile');
    } finally {
      if (prevNoColor === undefined) delete process.env.NO_COLOR;
      else process.env.NO_COLOR = prevNoColor;
    }
  });

  test('分层渲染 nextSteps 并保持命令独立整行可复制', () => {
    const parsed = parseNextStepDisplay(
      `[启动与验证] 登录目标服务器执行: cd ~/srv/stacks/mongo-shared-fp && make up && make status (可选: 首次部署前执行 make tune-host 完成内核调优)`,
    );
    expect(parsed).toEqual({
      tag: '启动与验证',
      intro: '登录目标服务器执行',
      body: 'cd ~/srv/stacks/mongo-shared-fp && make up && make status',
      note: '可选: 首次部署前执行 make tune-host 完成内核调优',
      isCommand: true,
    });

    const prevNoColor = process.env.NO_COLOR;
    process.env.NO_COLOR = '1';
    try {
      const rendered = formatNextStepsLines(
        'Preview Summary',
        ['--dry-run validation and sizing preview passed; no files written'],
        { locale: 'en', dryRun: true, boxW: 60 },
      );
      const text = rendered.join('\n');
      expect(text).not.toMatch(CJK_RE);
      expect(text).toContain('Preview Summary');
      expect(text).not.toContain('1 step');
    } finally {
      if (prevNoColor === undefined) delete process.env.NO_COLOR;
      else process.env.NO_COLOR = prevNoColor;
    }
  });

  test('parses --bootstrap and rejects mutually exclusive flag combinations', () => {
    expect(parseCliArgs(['prod.json', '--bootstrap'])).toMatchObject({
      manifestPath: 'prod.json',
      bootstrap: true,
    });
    for (const bad of [
      ['init', '--bootstrap'],
      ['list', '--bootstrap'],
      ['--bootstrap', '--rotate'],
      ['--bootstrap', '--rotate-all'],
    ]) {
      expect(() => parseCliArgs(bad)).toThrow(ConfigError);
    }
  });
});

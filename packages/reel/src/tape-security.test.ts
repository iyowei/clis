/**
 * 安全回归: VHS tape 字面量引号逃逸与 --cmd prompt 的 shell/tape 指令注入防线。
 */
import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';

import {
  buildCommandsBodyLines,
  buildVhsFramesTape,
  computeLayout,
  encodeRgbPng,
  isReelError,
  quoteTapeString,
  renderReel,
} from './index.ts';

describe('tape 构造安全', () => {
  test('quoteTapeString 选择无冲突分隔符并拒绝三引号 fail-closed (防 VHS 指令注入)', () => {
    expect(quoteTapeString('fan max')).toBe('"fan max"');
    expect(quoteTapeString('a"b')).toBe("'a\"b'");
    expect(quoteTapeString("a'b")).toBe('"a\'b"');
    expect(quoteTapeString('a`b')).toBe('"a`b"');
    expect(quoteTapeString('a"b\'c')).toBe('`a"b\'c`');

    const allQuotes = "x'`\" Type 'touch /tmp/pwn' Enter #";
    for (const value of [allQuotes, 'a"b\'c`d']) {
      try {
        quoteTapeString(value);
        expect.unreachable();
      } catch (err) {
        expect(isReelError(err)).toBe(true);
        if (isReelError(err)) expect(err.code).toBe('INVALID_ARGUMENT');
      }
    }

    const layout = computeLayout({
      width: 640,
      height: 360,
      chrome: 'none',
      shadow: false,
    });
    expect(() =>
      buildVhsFramesTape({
        framesDir: '<tmp>/frames',
        layout,
        fps: 30,
        shell: 'zsh',
        fontFamily: allQuotes,
        theme: 'TokyoNight',
        typingSpeed: '50ms',
        cursorBlink: false,
        bodyLines: ['Show'],
      }),
    ).toThrow();
  });

  test('--cmd prompt 以 ANSI-C 字节字面量注入并关闭提示符命令替换 (防 shell 注入)', () => {
    const evil = 'a"b\'c`d\n$(touch /tmp/reel-pwn)`id`';
    for (const shell of ['zsh', 'bash'] as const) {
      const body = buildCommandsBodyLines({
        commands: ['echo hi'],
        shell,
        prompt: evil,
        sleep: '1s',
        endSleep: '1s',
      });
      const promptLine = body.find((line) =>
        line.includes(shell === 'zsh' ? 'PROMPT=' : 'PS1='),
      );
      expect(promptLine).toBeDefined();
      expect(promptLine).not.toContain('$(touch');
      expect(promptLine).not.toContain('`id`');
      expect(promptLine).not.toContain('\n');
      // 所有危险字符均已 hex 编码, 且提示符变量替换被显式关闭
      expect(promptLine).toContain('\\x24\\x28');
      expect(promptLine).toContain('\\x60\\x69\\x64\\x60');
      expect(promptLine).toContain(
        shell === 'zsh' ? 'unsetopt prompt_subst' : 'shopt -u promptvars',
      );
      // 生成行仍可被 VHS 安全引用
      expect(() => quoteTapeString(promptLine!)).not.toThrow();
    }
    // 默认 zsh 提示符经编码后仍保留其原始 %F 序列
    const defaultBody = buildCommandsBodyLines({
      commands: ['echo hi'],
      shell: 'zsh',
      sleep: '1s',
      endSleep: '1s',
    }).join('\n');
    expect(defaultBody).toContain('\\x25\\x46\\x7b\\x63\\x79\\x61\\x6e\\x7d');
  });
});

describe('临时文件落盘隔离', () => {
  test('ffmpeg 输出写入私有 0700 随机目录并在 rename 后清理 (防预测名软链覆盖)', () => {
    const dir = mkdtempSync(join(tmpdir(), 'reel-stage-sec-'));
    try {
      const outPath = join(dir, 'out.mp4');
      const tinyPng = encodeRgbPng(2, 2, new Uint8Array(2 * 2 * 3).fill(22));
      let stageDirSeen = '';
      let stageFileSeen = '';
      const res = renderReel(
        {
          commands: ['echo hi'],
          outputs: [outPath],
          resolution: '320x320',
          fps: 10,
          cwd: dir,
          locale: 'en',
        },
        {
          resolveBin: (name) => `/fake/bin/${name}`,
          exec: (bin, args) => {
            if (bin.endsWith('/vhs')) {
              const tape = readFileSync(args[0]!, 'utf8');
              const m = /Output "([^"]+)"/.exec(tape);
              mkdirSync(m![1]!, { recursive: true });
              writeFileSync(join(m![1]!, 'frame-text-00001.png'), tinyPng);
              writeFileSync(join(m![1]!, 'frame-cursor-00001.png'), tinyPng);
              return { status: 0, stdout: '', stderr: '' };
            }
            if (bin.endsWith('/ffmpeg')) {
              const outArg = args[args.length - 1]!;
              stageDirSeen = dirname(outArg);
              stageFileSeen = basename(outArg);
              expect(stageDirSeen).not.toBe(dir);
              expect(basename(stageDirSeen)).toStartWith('.reel-stage-');
              expect(stageFileSeen).not.toContain('.reel-tmp-');
              if (process.platform !== 'win32') {
                expect(statSync(stageDirSeen).mode % 0o10000).toBe(0o700);
              }
              writeFileSync(outArg, Buffer.from('MP4'));
              return { status: 0, stdout: '', stderr: '' };
            }
            return { status: 0, stdout: '{}', stderr: '' };
          },
        },
      );
      expect(res.frameCount).toBe(1);
      expect(stageDirSeen).not.toBe('');
      expect(existsSync(stageDirSeen)).toBe(false);
      expect(existsSync(outPath)).toBe(true);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

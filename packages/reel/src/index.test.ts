/**
 * `@iyowei/reel` 核心引擎全链路单测 (纯注入式, 零宿主外设依赖, 跨平台确定性)。
 */
import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  buildCommandsBodyLines,
  buildFfmpegEncodeArgs,
  computeLayout,
  detectOutputFormat,
  diagnoseReel,
  encodeRgbPng,
  isReelError,
  parseHexColor,
  parseResolution,
  parseTapeContent,
  planReel,
  renderBackdropPng,
  renderReel,
  samplePngTopLeftRgb,
  validateCrf,
  validateFps,
} from './index.ts';

function makeTmpDir(): string {
  return mkdtempSync(join(tmpdir(), 'reel-test-'));
}

describe('layout & validators', () => {
  test('分辨率预设与自定义 WxH 校验', () => {
    expect(parseResolution(undefined)).toEqual({
      label: '1080p',
      width: 1920,
      height: 1080,
    });
    expect(parseResolution('720p')).toEqual({
      label: '720p',
      width: 1280,
      height: 720,
    });
    expect(parseResolution('4K')).toEqual({
      label: '4k',
      width: 3840,
      height: 2160,
    });
    expect(parseResolution('1600x900')).toEqual({
      label: '1600x900',
      width: 1600,
      height: 900,
    });

    expect(() => parseResolution('1921x1080', 'en')).toThrow(/even width/i);
    expect(() => parseResolution('100x100', 'zh')).toThrow(/超出范围/);
    expect(() => parseResolution('bad', 'en')).toThrow(/Invalid resolution/i);
  });

  test('1080p macOS 居中浮窗几何参数精确匹配黄金比例', () => {
    const layout = computeLayout({
      width: 1920,
      height: 1080,
      chrome: 'macos',
      shadow: true,
    });
    expect(layout).toEqual({
      canvasWidth: 1920,
      canvasHeight: 1080,
      winWidth: 1600,
      winHeight: 980,
      winLeft: 160,
      winTop: 50,
      padding: 54,
      barHeight: 54,
      borderRadius: 20,
      contentLeft: 214,
      contentTop: 158,
      contentWidth: 1492,
      contentHeight: 818,
      fontSize: 33,
      chrome: 'macos',
      shadow: true,
    });

    const frameless = computeLayout({
      width: 1280,
      height: 720,
      chrome: 'none',
      shadow: true,
    });
    expect(frameless.winLeft).toBe(0);
    expect(frameless.barHeight).toBe(0);
    expect(frameless.shadow).toBe(false);
  });

  test('颜色、帧率、CRF 与输出格式校验', () => {
    expect(parseHexColor('#0F111A')).toEqual({
      hex: '#0f111a',
      rgb: { r: 15, g: 17, b: 26 },
    });
    expect(() => parseHexColor('red', 'en')).toThrow(/Invalid color/i);
    expect(validateFps(30)).toBe(30);
    expect(() => validateFps(120, 'en')).toThrow(/Invalid fps/i);
    expect(validateCrf(14)).toBe(14);
    expect(() => validateCrf(40, 'zh')).toThrow(/非法 CRF/);
    expect(detectOutputFormat('a.mp4')).toBe('mp4');
    expect(detectOutputFormat('a.WEBM')).toBe('webm');
    expect(detectOutputFormat('a.gif')).toBe('gif');
    expect(() => detectOutputFormat('a.avi', 'en')).toThrow(
      /Unsupported output format/i,
    );
  });
});

describe('backdrop-png 编解码与采样', () => {
  test('无损 PNG 编码与左上角像素 RGB 精确回读', () => {
    const dir = makeTmpDir();
    try {
      const rgb = new Uint8Array(4 * 4 * 3);
      for (let i = 0; i < rgb.length; i += 3) {
        rgb[i] = 0x16;
        rgb[i + 1] = 0x16;
        rgb[i + 2] = 0x1e;
      }
      const png = encodeRgbPng(4, 4, rgb);
      const file = join(dir, 'sample.png');
      writeFileSync(file, png);

      expect(samplePngTopLeftRgb(file)).toEqual({ r: 0x16, g: 0x16, b: 0x1e });

      const layout = computeLayout({
        width: 640,
        height: 360,
        chrome: 'macos',
        shadow: true,
      });
      const backdrop = renderBackdropPng({
        layout,
        backdropRgb: { r: 0x0f, g: 0x11, b: 0x1a },
        windowRgb: { r: 0x16, g: 0x16, b: 0x1e },
      });
      const backdropFile = join(dir, 'backdrop.png');
      writeFileSync(backdropFile, backdrop);
      expect(samplePngTopLeftRgb(backdropFile)).toEqual({
        r: 0x0f,
        g: 0x11,
        b: 0x1a,
      });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('tape 解析与生成', () => {
  test('解析已有 .tape 并剥离旧输出与旧画布尺寸', () => {
    const parsed = parseTapeContent(`
# comment
Output "demo.gif"
Set Shell "zsh"
Set Theme "TokyoNight"
Set Width 880
Set Height 580
Set Framerate 24
Set TypingSpeed 50ms
Show
Type "fan max"
Enter
Sleep 2s
`);
    expect(parsed.theme).toBe('TokyoNight');
    expect(parsed.shell).toBe('zsh');
    expect(parsed.typingSpeed).toBe('50ms');
    expect(parsed.originalOutputs).toEqual(['demo.gif']);
    expect(parsed.bodyLines).toEqual([
      'Show',
      'Type "fan max"',
      'Enter',
      'Sleep 2s',
    ]);
  });

  test('--cmd 模式自动生成含 Hide/Show 的规范动作流', () => {
    const body = buildCommandsBodyLines({
      commands: ['fan max', 'fan auto'],
      setup: ['export FOO=1'],
      teardown: ['unset FOO'],
      shell: 'zsh',
      sleep: '2s',
      endSleep: '2.5s',
    });
    expect(body).toContain('Hide');
    expect(body).toContain('Show');
    expect(body).toContain('Type "export FOO=1"');
    expect(body).toContain('Type "fan max"');
    expect(body).toContain('Sleep 2s');
    expect(body).toContain('Type "fan auto"');
    expect(body).toContain('Sleep 2.5s');
    expect(body).toContain('Type "unset FOO"');
  });
});

describe('diagnoseReel & renderReel 编排', () => {
  test('doctor 检出可用依赖与缺失提示 (中英双语)', () => {
    const okReport = diagnoseReel(
      { locale: 'en' },
      {
        platform: 'darwin',
        resolveBin: (name) => `/opt/homebrew/bin/${name}`,
        exec: (bin) => ({
          status: 0,
          stdout: bin.endsWith('vhs')
            ? 'vhs version 2.0.0\n'
            : 'ffmpeg version 7.1 Copyright\n',
          stderr: '',
        }),
      },
    );
    expect(okReport.ok).toBe(true);
    expect(okReport.tools.vhs.version).toBe('2.0.0');
    expect(okReport.tools.ffmpeg.version).toBe('7.1');

    const missReport = diagnoseReel(
      { locale: 'en' },
      {
        platform: 'darwin',
        resolveBin: () => null,
      },
    );
    expect(missReport.ok).toBe(false);
    expect(missReport.missingRequired).toEqual(['vhs', 'ffmpeg']);
    expect(missReport.hints[0]).toContain('brew install vhs ffmpeg');
  });

  test('planReel 与 dryRun 零副作用返回完整计划', () => {
    const dir = makeTmpDir();
    try {
      const tapeFile = join(dir, 'demo.tape');
      writeFileSync(
        tapeFile,
        'Output "demo.gif"\nSet Theme "Dracula"\nShow\nType "echo hi"\nEnter\nSleep 1s\n',
      );
      const res = renderReel({
        tapeFile,
        resolution: '1080p',
        fps: 30,
        demoLocale: 'zh',
        env: { CUSTOM_FLAG: 'yes' },
        dryRun: true,
        cwd: dir,
      });
      expect(res.dryRun).toBe(true);
      expect(res.plan.theme).toBe('Dracula');
      expect(res.plan.fps).toBe(30);
      expect(res.plan.outputs).toEqual([
        { path: join(dir, 'demo.mp4'), format: 'mp4' },
      ]);
      expect(res.plan.injectedEnvKeys).toContain('CLIS_LANG');
      expect(res.plan.injectedEnvKeys).toContain('CUSTOM_FLAG');
      expect(res.plan.tapeContent).toContain('Set Framerate 30');
      expect(res.plan.tapeContent).toContain('Set Width 1600');
      expect(res.plan.tapeContent).toContain('Set Height 980');
      expect(existsSync(join(dir, 'demo.mp4'))).toBe(false);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('renderReel & buildFfmpegEncodeArgs', () => {
  test('renderReel 全链路注入执行: 录帧 -> 采样底色 -> 合成编码 -> ffprobe -> 清理临时目录', () => {
    const dir = makeTmpDir();
    try {
      const outMp4 = join(dir, 'out.mp4');
      const outGif = join(dir, 'out.gif');
      const calls: Array<{ bin: string; args: readonly string[] }> = [];
      let capturedTempFramesDir = '';

      const sampleRgb = new Uint8Array(4 * 4 * 3);
      for (let i = 0; i < sampleRgb.length; i += 3) {
        sampleRgb[i] = 0x16;
        sampleRgb[i + 1] = 0x16;
        sampleRgb[i + 2] = 0x1e;
      }
      const tinyPng = encodeRgbPng(4, 4, sampleRgb);

      const res = renderReel(
        {
          commands: ['echo ok'],
          outputs: [outMp4, outGif],
          resolution: '720p',
          fps: 30,
          demoLocale: 'zh',
          cwd: dir,
        },
        {
          resolveBin: (name) => `/fake/bin/${name}`,
          exec: (bin, args) => {
            calls.push({ bin, args });
            if (bin.endsWith('/vhs')) {
              const tapeContent = readFileSync(args[0]!, 'utf8');
              const m = /Output "([^"]+)"/.exec(tapeContent);
              capturedTempFramesDir = m![1]!;
              mkdirSync(capturedTempFramesDir, { recursive: true });
              writeFileSync(
                join(capturedTempFramesDir, 'frame-text-00001.png'),
                tinyPng,
              );
              writeFileSync(
                join(capturedTempFramesDir, 'frame-cursor-00001.png'),
                tinyPng,
              );
              return { status: 0, stdout: '', stderr: '' };
            }
            if (bin.endsWith('/ffmpeg')) {
              const outArg = args[args.length - 1]!;
              writeFileSync(outArg, Buffer.from('FAKE_MEDIA_DATA'));
              return { status: 0, stdout: '', stderr: '' };
            }
            if (bin.endsWith('/ffprobe')) {
              return {
                status: 0,
                stdout: JSON.stringify({
                  streams: [
                    {
                      width: 1280,
                      height: 720,
                      r_frame_rate: '30/1',
                      codec_name: 'h264',
                      pix_fmt: 'yuv420p',
                    },
                  ],
                  format: { duration: '3.000' },
                }),
                stderr: '',
              };
            }
            return { status: 1, stdout: '', stderr: 'unexpected' };
          },
        },
      );

      expect(res.dryRun).toBe(false);
      expect(res.frameCount).toBe(1);
      expect(res.artifacts).toHaveLength(2);
      expect(res.artifacts[0]!.width).toBe(1280);
      expect(res.artifacts[0]!.fps).toBe(30);
      expect(res.artifacts[0]!.codec).toBe('h264');
      expect(existsSync(outMp4)).toBe(true);
      expect(existsSync(outGif)).toBe(true);
      // 临时帧目录已清理
      expect(existsSync(capturedTempFramesDir)).toBe(false);
      // 校验 ffmpeg 调用包含显式 -framerate 30 与 bt709 参数
      const mp4Call = calls.find(
        (c) => c.bin.endsWith('/ffmpeg') && c.args.includes('libx264'),
      );
      expect(mp4Call?.args).toContain('-framerate');
      expect(mp4Call?.args).toContain('30');
      expect(mp4Call?.args).toContain('+faststart');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('buildFfmpegEncodeArgs 为 mp4/webm/gif 生成规范参数', () => {
    const layout = computeLayout({
      width: 1920,
      height: 1080,
      chrome: 'macos',
      shadow: true,
    });
    const mp4 = buildFfmpegEncodeArgs({
      backdropPath: '/tmp/bg.png',
      framesDir: '/tmp/frames',
      layout,
      fps: 30,
      crf: 14,
      preset: 'slow',
      format: 'mp4',
      outputPath: '/tmp/out.mp4',
    });
    expect(mp4).toContain('-loop');
    expect(mp4).toContain('libx264');
    expect(mp4).toContain('yuv420p');
    expect(mp4).toContain('colorprim=bt709:transfer=bt709:colormatrix=bt709');

    const webm = buildFfmpegEncodeArgs({
      backdropPath: '/tmp/bg.png',
      framesDir: '/tmp/frames',
      layout,
      fps: 30,
      crf: 14,
      preset: 'slow',
      format: 'webm',
      outputPath: '/tmp/out.webm',
    });
    expect(webm).toContain('libvpx-vp9');

    const gif = buildFfmpegEncodeArgs({
      backdropPath: '/tmp/bg.png',
      framesDir: '/tmp/frames',
      layout,
      fps: 24,
      crf: 14,
      preset: 'slow',
      format: 'gif',
      outputPath: '/tmp/out.gif',
    });
    expect(gif.join(' ')).toContain('palettegen');
  });

  test('同时指定 tapeFile 与 commands 抛出结构化 INVALID_ARGUMENT', () => {
    try {
      planReel({ tapeFile: 'a.tape', commands: ['echo hi'], locale: 'en' });
      expect.unreachable();
    } catch (err) {
      expect(isReelError(err)).toBe(true);
      if (isReelError(err)) {
        expect(err.code).toBe('INVALID_ARGUMENT');
      }
    }
  });
});

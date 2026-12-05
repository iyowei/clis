/**
 * `@iyowei/cli-tty` Braille 旋转进度控制器与流光渲染单元测试。
 */
import { describe, expect, test } from 'bun:test';

import {
  type SpinnerTimerHandle,
  createTtySpinner,
  displayWidth,
  formatElapsedMs,
  renderShimmerText,
  spinnerFrameAt,
  stripAnsi,
} from './index.ts';
import {
  BRAILLE_SPINNER_FRAMES,
  CLEAR_LINE_SEQ,
  formatSpinnerLine,
} from './spinner-core.ts';

describe('纯渲染核', () => {
  test('spinnerFrameAt 与 formatElapsedMs 覆盖正常与边界输入', () => {
    expect(spinnerFrameAt(0)).toBe(BRAILLE_SPINNER_FRAMES[0]!);
    expect(spinnerFrameAt(10)).toBe(BRAILLE_SPINNER_FRAMES[0]!);
    expect(spinnerFrameAt(-1)).toBe(BRAILLE_SPINNER_FRAMES.at(-1)!);
    expect(spinnerFrameAt(0, [])).toBe('');

    expect(formatElapsedMs(undefined)).toBe('');
    expect(formatElapsedMs(Number.NaN)).toBe('');
    expect(formatElapsedMs(99)).toBe('');
    expect(formatElapsedMs(100)).toBe('0.1s');
    expect(formatElapsedMs(1450)).toBe('1.4s');
  });

  test('renderShimmerText 关色零 ANSI, 开色保持逐字等价且零 24-bit RGB', () => {
    expect(renderShimmerText('正在加载任务', 0, false)).toBe('正在加载任务');
    expect(renderShimmerText('', 2, true)).toBe('');
    const a = renderShimmerText('正在加载任务', 1, true);
    const b = renderShimmerText('正在加载任务', 5, true);
    expect(a).not.toBe(b);
    expect(a).not.toMatch(/38;2;|48;2;/);
    expect(stripAnsi(a)).toBe('正在加载任务');
    expect(stripAnsi(b)).toBe('正在加载任务');
  });

  test('formatSpinnerLine 按显示列宽安全裁剪防软折行', () => {
    const line = formatSpinnerLine({
      frameIndex: 1,
      action: '正在检查远端元数据',
      detail: 'registry.example.org · 1.2s',
      maxCols: 22,
      color: true,
    });
    const plain = stripAnsi(line);
    expect(plain).toContain('⠙');
    expect(plain).toContain('…');
    expect(displayWidth(plain)).toBeLessThanOrEqual(22);
  });
});

describe('createTtySpinner 控制器', () => {
  test('enabled=false 严格零字节输出', () => {
    const chunks: string[] = [];
    const sp = createTtySpinner({
      enabled: false,
      color: true,
      write: (c) => chunks.push(c),
    });
    sp.start('扫描中', '2 个目标');
    sp.setText('处理中');
    sp.refresh();
    sp.suspend();
    sp.resume();
    sp.stop();
    expect(chunks).toEqual([]);
  });

  test('静态文案模式与动态 resolveText 模式均满足首帧立现、suspend/resume 擦行与 stop 幂等', () => {
    const chunks: string[] = [];
    let clock = 1000;
    let tick: (() => void) | undefined;
    let cleared = 0;
    let unrefed = false;

    const sp = createTtySpinner({
      enabled: true,
      color: false,
      write: (c) => chunks.push(c),
      columns: () => 80,
      now: () => clock,
      setTimer: (fn): SpinnerTimerHandle => {
        tick = fn;
        return {
          unref: () => {
            unrefed = true;
          },
        };
      },
      clearTimer: () => {
        cleared += 1;
      },
    });

    sp.start('Checking', 'host.example');
    expect(unrefed).toBe(true);
    expect(chunks[0]).toBe(`${CLEAR_LINE_SEQ}  ⠋ Checking · host.example`);

    clock = 1500;
    tick?.();
    expect(chunks.at(-1)).toBe(
      `${CLEAR_LINE_SEQ}  ⠙ Checking · host.example · 0.5s`,
    );

    sp.suspend();
    expect(chunks.at(-1)).toBe(CLEAR_LINE_SEQ);
    expect(cleared).toBe(1);

    sp.resume();
    expect(chunks.at(-1)).toBe(
      `${CLEAR_LINE_SEQ}  ⠙ Checking · host.example · 0.5s`,
    );

    sp.setText('Installing', 'v2.0.0');
    expect(chunks.at(-1)).toBe(
      `${CLEAR_LINE_SEQ}  ⠙ Installing · v2.0.0 · 0.5s`,
    );

    sp.stop();
    expect(chunks.at(-1)).toBe(CLEAR_LINE_SEQ);
    const count = chunks.length;
    sp.stop();
    expect(chunks.length).toBe(count);
  });

  test('resolveText 动态回调模式随状态 refresh 实时刷新', () => {
    const chunks: string[] = [];
    let hits = 0;
    const sp = createTtySpinner({
      enabled: true,
      color: false,
      write: (c) => chunks.push(c),
      columns: () => 80,
      now: () => 0,
      setTimer: () => ({}),
      clearTimer: () => {},
      resolveText: () => ({ action: 'Scanning', detail: `${hits} found` }),
    });
    sp.start();
    expect(chunks.at(-1)).toBe(`${CLEAR_LINE_SEQ}  ⠋ Scanning · 0 found`);
    hits = 3;
    sp.refresh();
    expect(chunks.at(-1)).toBe(`${CLEAR_LINE_SEQ}  ⠋ Scanning · 3 found`);
    sp.stop();
  });

  test('R16-NB06: suspend() 后直接 start(newAction) 必须重新拉起动画定时器', () => {
    let created = 0;
    let cleared = 0;
    const sp = createTtySpinner({
      enabled: true,
      color: false,
      write: () => {},
      columns: () => 80,
      now: () => 0,
      setTimer: () => {
        created += 1;
        return {};
      },
      clearTimer: () => {
        cleared += 1;
      },
    });
    sp.start('step1');
    expect(created).toBe(1);
    sp.suspend();
    expect(cleared).toBe(1);
    sp.start('step2');
    expect(created).toBe(2);
    sp.stop();
    expect(cleared).toBe(2);

    // R17-NB02: resolveText 动态文案模式下 suspend() 后调用无参 start() 同样恢复渲染与定时器
    const dynChunks: string[] = [];
    let dynCreated = 0;
    const dyn = createTtySpinner({
      enabled: true,
      color: false,
      write: (c) => dynChunks.push(c),
      columns: () => 80,
      now: () => 0,
      setTimer: () => {
        dynCreated += 1;
        return {};
      },
      clearTimer: () => {},
      resolveText: () => ({ action: 'Scanning', detail: '1 root' }),
    });
    dyn.start();
    expect(dynCreated).toBe(1);
    dyn.suspend();
    const beforeResume = dynChunks.length;
    dyn.start();
    expect(dynCreated).toBe(2);
    expect(dynChunks.length).toBeGreaterThan(beforeResume);
    dyn.stop();
  });
});

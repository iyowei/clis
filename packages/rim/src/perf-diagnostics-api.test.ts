import { describe, expect, test } from 'bun:test';

import {
  extractConsoleErrors,
  extractDeprecations,
  extractLcpElement,
} from './index.ts';

describe('4b. 真实 Chrome 弃用与控制台错误 API 推断防误报回归', () => {
  test('不误提取 URL 域名或文件名作为 API, 并兼容中文 LCP 阶段标签', () => {
    const loc = (file: string, line = 6, column = 6) => ({
      type: 'source-location',
      url: `https://ui.example.test/${file}`,
      line,
      column,
    });

    const lcp = extractLcpElement({
      'largest-contentful-paint-element': {
        details: {
          type: 'list',
          items: [
            {
              type: 'table',
              items: [
                { phase: '第一字节时间 (Time to First Byte)', timing: 32 },
                { phase: '元素渲染延迟', timing: 145 },
              ],
            },
          ],
        },
      },
    });
    expect(lcp).toEqual({
      selector: null,
      nodeLabel: null,
      ttfbMs: 32,
      renderDelayMs: 145,
    });

    const deps = extractDeprecations({
      deprecations: {
        score: 0,
        details: {
          items: [
            {
              value:
                'Synchronous XMLHttpRequest on the main thread is deprecated. For more help, check https://xhr.spec.whatwg.org/.',
              source: loc('trigger.js'),
            },
            {
              value:
                '主线程上的同步 XMLHttpRequest 已被弃用。如需更多帮助，请访问 https://xhr.spec.whatwg.org/。',
              source: loc('trigger-zh.js'),
            },
            {
              value:
                'The Notification API may no longer be used from insecure origins. See https://www.chromium.org/Home/chromium-security/',
              source: loc('notify.js', 2, 0),
            },
            {
              value:
                'RTCPeerConnection.createDTMFSender() is deprecated and will be removed.',
              source: loc('rtc.js', 4, 1),
            },
            {
              value:
                'webkitRequestAnimationFrame is vendor-specific. Please use requestAnimationFrame.',
              source: loc('raf.js', 1, 0),
            },
          ],
        },
      },
    });
    expect(deps.map((d) => d.api)).toEqual([
      'XMLHttpRequest',
      'XMLHttpRequest',
      'Notification API',
      'RTCPeerConnection.createDTMFSender()',
      'webkitRequestAnimationFrame',
    ]);

    const cerrs = extractConsoleErrors({
      'errors-in-console': {
        score: 0,
        details: {
          items: [
            {
              source: 'console.error',
              description: 'Explicit console error from trigger.js',
              sourceLocation: loc('trigger.js', 10, 8),
            },
            {
              source: 'violation',
              description:
                'Permissions policy violation: unload is not allowed in this document.',
              sourceLocation: loc('trigger.js', 2, 13),
            },
            {
              source: 'exception',
              description:
                "Uncaught DOMException: Failed to execute 'postMessage' on 'Window' at https://ui.example.test/app.js:8:4",
              sourceLocation: loc('app.js', 8, 4),
            },
          ],
        },
      },
    });
    expect(cerrs.map((e) => e.api)).toEqual([
      null,
      'Permissions-Policy:unload',
      'DOMException',
    ]);
  });
});

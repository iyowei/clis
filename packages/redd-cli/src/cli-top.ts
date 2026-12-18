/**
 * `redd top` 子命令执行入口:
 * - `--once` / `--json` / 非 TTY 管道模式: 单次采集并输出结构化报告或 JSON;
 * - 交互终端模式: 全屏备用缓冲区 TUI (`1-3` 页签切换、`p` 暂停、`r` 刷新、`q`/`Ctrl+C` 干净复原终端)。
 */
import { stdin, stdout } from 'node:process';

import type { Locale } from '@iyowei/cli-i18n';
import { stripAnsi } from '@iyowei/cli-tty';
import {
  type RedisTopSampler,
  type RedisTopSnapshot,
  createRedisTopSampler,
  loadRedisTopTarget,
} from '@iyowei/redd';

import { scanLocalInventory } from './cli-list.ts';
import { parseReddTopArgs, printReddTopUsage } from './top-args.ts';
import { renderRedisTopFrame } from './top-render.ts';
import { getTermCols, isInteractive } from './ui/ansi.ts';
import { resolveCliWorkspace, resolveManifestLookupPath } from './workspace.ts';

const capturePlainTopUsage = (locale: Locale): string => {
  const lines: string[] = [];
  const origLog = console.log;
  console.log = (...args: unknown[]) => {
    lines.push(stripAnsi(args.map((a) => String(a)).join(' ')));
  };
  try {
    printReddTopUsage(locale);
  } finally {
    console.log = origLog;
  }
  return lines.join('\n');
};

const resolveTopManifestPath = (
  explicitPath: string | undefined,
  locale: Locale,
): string | undefined => {
  const ws = resolveCliWorkspace({ local: false, globalOnly: false, locale });
  if (explicitPath !== undefined) {
    return resolveManifestLookupPath(explicitPath, {
      localDir: ws.localDir,
      globalIndexFile: ws.globalIndexFile,
      locale,
    });
  }
  const inv = scanLocalInventory({
    localDir: ws.localDir,
    stateDir: ws.globalStateDir,
    indexFile: ws.globalIndexFile,
    locale,
  });
  const valid = inv.instances.filter((item) => item.manifestPath !== null);
  if (valid.length === 1) {
    return valid[0]!.manifestPath!;
  }
  return undefined;
};

const runLiveTui = async (opts: {
  sampler: RedisTopSampler;
  initialTab: 1 | 2 | 3;
  intervalSec: number;
  locale: Locale;
}): Promise<number> => {
  const { sampler, intervalSec, locale } = opts;
  let tab: 1 | 2 | 3 = opts.initialTab;
  let paused = false;
  let lastError: string | undefined;
  let latest: RedisTopSnapshot | undefined;
  let exiting = false;
  const controller = new AbortController();

  const draw = (): void => {
    if (!latest || exiting) return;
    const frame = renderRedisTopFrame({
      snapshot: latest,
      tab,
      paused,
      intervalSec,
      locale,
      cols: getTermCols(),
      isLive: true,
      lastError,
    });
    stdout.write(`\x1b[H${frame}\x1b[0J`);
  };

  let inFlight = false;
  const runTick = async (): Promise<void> => {
    if (inFlight || exiting) return;
    inFlight = true;
    try {
      latest = await sampler.sample({ signal: controller.signal });
      lastError = undefined;
    } catch (err) {
      if (!exiting) {
        lastError = err instanceof Error ? err.message : String(err);
      }
    } finally {
      inFlight = false;
      draw();
    }
  };

  latest = await sampler.sample({ signal: controller.signal });

  return await new Promise<number>((resolve) => {
    const wasRaw = Boolean(stdin.isRaw);
    stdout.write('\x1b[?1049h\x1b[?25l');
    if (typeof stdin.setRawMode === 'function') stdin.setRawMode(true);
    stdin.resume();

    const finish = (code: number): void => {
      if (exiting) return;
      exiting = true;
      controller.abort();
      clearInterval(timer);
      stdin.off('data', onData);
      stdout.off('resize', onResize);
      process.off('SIGINT', onSigInt);
      process.off('SIGTERM', onSigTerm);
      if (typeof stdin.setRawMode === 'function') stdin.setRawMode(wasRaw);
      stdin.pause();
      stdout.write('\x1b[?25h\x1b[?1049l');
      resolve(code);
    };

    const onResize = (): void => {
      draw();
    };
    const onSigInt = (): void => {
      finish(130);
    };
    const onSigTerm = (): void => {
      finish(130);
    };
    const onData = (buf: Buffer): void => {
      const ch = buf.toString('utf8');
      if (ch === '\x03') {
        finish(130);
        return;
      }
      if (ch === 'q' || ch === 'Q' || ch === '\x1b') {
        finish(0);
        return;
      }
      if (ch === '1') {
        tab = 1;
        draw();
      } else if (ch === '2') {
        tab = 2;
        draw();
      } else if (ch === '3') {
        tab = 3;
        draw();
      } else if (ch === 'p' || ch === 'P' || ch === ' ') {
        paused = !paused;
        draw();
      } else if (ch === 'r' || ch === 'R') {
        void runTick();
      }
    };

    stdin.on('data', onData);
    stdout.on('resize', onResize);
    process.on('SIGINT', onSigInt);
    process.on('SIGTERM', onSigTerm);

    draw();
    const timer = setInterval(
      () => {
        if (!paused) void runTick();
      },
      Math.round(intervalSec * 1000),
    );
  });
};

export const runReddTopCommand = async (opts: {
  argv: string[];
  locale: Locale;
  json: boolean;
}): Promise<number> => {
  const flags = parseReddTopArgs(opts.argv, opts.locale, opts.json);
  if (flags.help) {
    if (flags.json) {
      stdout.write(
        `${JSON.stringify({ ok: true, help: capturePlainTopUsage(opts.locale) }, null, 2)}\n`,
      );
    } else {
      printReddTopUsage(opts.locale);
    }
    return 0;
  }

  const manifestPath = flags.uri
    ? undefined
    : resolveTopManifestPath(flags.manifestPath, opts.locale);
  const target = loadRedisTopTarget({
    ...(manifestPath !== undefined ? { manifestPath } : {}),
    ...(flags.uri !== undefined ? { uri: flags.uri } : {}),
    ...(flags.ssh !== undefined ? { sshTargetOverride: flags.ssh } : {}),
    ...(flags.node !== undefined ? { nodeName: flags.node } : {}),
    locale: opts.locale,
  });

  const sampler = createRedisTopSampler(target, { locale: opts.locale });
  try {
    const singleShot = flags.once || flags.json || !isInteractive();
    if (singleShot) {
      const snapshot = await sampler.sample();
      if (flags.json) {
        stdout.write(`${JSON.stringify({ ok: true, snapshot }, null, 2)}\n`);
      } else {
        stdout.write(
          renderRedisTopFrame({
            snapshot,
            tab: flags.tab,
            paused: false,
            intervalSec: flags.intervalSec,
            locale: opts.locale,
            cols: getTermCols(),
            isLive: false,
          }),
        );
      }
      return 0;
    }

    return await runLiveTui({
      sampler,
      initialTab: flags.tab,
      intervalSec: flags.intervalSec,
      locale: opts.locale,
    });
  } finally {
    await sampler.close();
  }
};

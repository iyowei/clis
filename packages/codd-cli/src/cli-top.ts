/**
 * `codd top` 子命令执行入口:
 * - `--once` / `--json` / 非 TTY 管道模式: 单次采集并输出结构化报告或 JSON;
 * - 交互终端模式: 全屏备用缓冲区 TUI (`1-3` 页签切换、`i` 按需扫描 `$indexStats`、`p` 暂停、`r` 刷新、`q`/`Ctrl+C` 干净复原终端)。
 */
import { stdin, stdout } from 'node:process';

import type { Locale } from '@iyowei/cli-i18n';
import { stripAnsi } from '@iyowei/cli-tty';
import {
  type MongoTopSampler,
  type MongoTopSnapshot,
  createMongoTopSampler,
  loadMongoTopTarget,
} from '@iyowei/codd';

import { scanLocalInventory } from './cli-list.ts';
import { parseCoddTopArgs, printCoddTopUsage } from './top-args.ts';
import { renderMongoTopFrame } from './top-render.ts';
import { getTermCols, isInteractive } from './ui/ansi.ts';
import { resolveCliWorkspace, resolveManifestLookupPath } from './workspace.ts';

const capturePlainTopUsage = (locale: Locale): string => {
  const lines: string[] = [];
  const origLog = console.log;
  console.log = (...args: unknown[]) => {
    lines.push(stripAnsi(args.map((a) => String(a)).join(' ')));
  };
  try {
    printCoddTopUsage(locale);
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
  sampler: MongoTopSampler;
  initialTab: 1 | 2 | 3;
  intervalSec: number;
  indexIntervalSec: number;
  includeIndexes: boolean;
  locale: Locale;
  registerIndexCallbacks?: (cb: {
    onUpdated: () => void;
    onError: (err: unknown) => void;
  }) => void;
}): Promise<number> => {
  const { sampler, intervalSec, indexIntervalSec, locale } = opts;
  let tab: 1 | 2 | 3 = opts.initialTab;
  let paused = false;
  let indexScanning = false;
  let pendingIndexRefresh = false;
  let lastError: string | undefined;
  let latest: MongoTopSnapshot | undefined;
  let lastIndexAt = 0;
  let exiting = false;
  let exitCode = 0;
  const controller = new AbortController();

  const draw = (): void => {
    if (!latest || exiting) return;
    const frame = renderMongoTopFrame({
      snapshot: latest,
      tab,
      paused,
      intervalSec,
      locale,
      cols: getTermCols(),
      isLive: true,
      indexScanning,
      lastError,
    });
    stdout.write(`\x1b[H${frame}\x1b[0J`);
  };

  let tickInFlight = false;
  const runTick = async (forceIndex = false): Promise<void> => {
    if (tickInFlight || exiting) return;
    tickInFlight = true;
    const needAutoIndex =
      opts.includeIndexes &&
      (lastIndexAt === 0 ||
        Date.now() - lastIndexAt >= indexIntervalSec * 1000);
    const doIndex = forceIndex || needAutoIndex;
    if (doIndex) {
      indexScanning = true;
      draw();
    }
    try {
      latest = await sampler.sample({
        includeIndexes: doIndex,
        signal: controller.signal,
      });
      if (doIndex) lastIndexAt = Date.now();
      lastError = undefined;
    } catch (err) {
      if (!exiting) {
        lastError = err instanceof Error ? err.message : String(err);
      }
    } finally {
      if (!doIndex) indexScanning = false;
      tickInFlight = false;
      draw();
      if (pendingIndexRefresh && !exiting) {
        pendingIndexRefresh = false;
        void runTick(false);
      }
    }
  };

  opts.registerIndexCallbacks?.({
    onUpdated: () => {
      if (exiting) return;
      indexScanning = false;
      if (tickInFlight) {
        pendingIndexRefresh = true;
      } else {
        void runTick(false);
      }
    },
    onError: (err) => {
      if (exiting) return;
      indexScanning = false;
      lastError = err instanceof Error ? err.message : String(err);
      draw();
    },
  });

  // 进入全屏备用缓冲区前先采首帧, 若凭据或连接失败则以清晰错误退出而非闪烁清屏
  latest = await sampler.sample({
    includeIndexes: opts.includeIndexes || tab === 3,
    signal: controller.signal,
  });
  if (opts.includeIndexes || tab === 3) lastIndexAt = Date.now();

  return await new Promise<number>((resolve) => {
    const wasRaw = Boolean(stdin.isRaw);
    stdout.write('\x1b[?1049h\x1b[?25l');
    if (typeof stdin.setRawMode === 'function') stdin.setRawMode(true);
    stdin.resume();

    const finish = (code: number): void => {
      if (exiting) return;
      exiting = true;
      exitCode = code;
      controller.abort();
      clearInterval(timer);
      stdin.off('data', onData);
      stdout.off('resize', onResize);
      process.off('SIGINT', onSigInt);
      process.off('SIGTERM', onSigTerm);
      if (typeof stdin.setRawMode === 'function') stdin.setRawMode(wasRaw);
      stdin.pause();
      stdout.write('\x1b[?25h\x1b[?1049l');
      resolve(exitCode);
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
        if (!latest?.indexAudit && !indexScanning) {
          void runTick(true);
        }
      } else if (ch === 'p' || ch === 'P' || ch === ' ') {
        paused = !paused;
        draw();
      } else if (ch === 'r' || ch === 'R') {
        void runTick(false);
      } else if (ch === 'i' || ch === 'I') {
        tab = 3;
        void runTick(true);
      }
    };

    stdin.on('data', onData);
    stdout.on('resize', onResize);
    process.on('SIGINT', onSigInt);
    process.on('SIGTERM', onSigTerm);

    draw();
    const timer = setInterval(
      () => {
        if (!paused) void runTick(false);
      },
      Math.round(intervalSec * 1000),
    );
  });
};

export const runTopCommand = async (opts: {
  argv: string[];
  locale: Locale;
  json: boolean;
}): Promise<number> => {
  const flags = parseCoddTopArgs(opts.argv, opts.locale, opts.json);
  if (flags.help) {
    if (flags.json) {
      stdout.write(
        `${JSON.stringify({ ok: true, help: capturePlainTopUsage(opts.locale) }, null, 2)}\n`,
      );
    } else {
      printCoddTopUsage(opts.locale);
    }
    return 0;
  }

  const manifestPath = flags.uri
    ? undefined
    : resolveTopManifestPath(flags.manifestPath, opts.locale);
  const target = loadMongoTopTarget({
    ...(manifestPath !== undefined ? { manifestPath } : {}),
    ...(flags.uri !== undefined ? { uri: flags.uri } : {}),
    ...(flags.ssh !== undefined ? { sshTargetOverride: flags.ssh } : {}),
    ...(flags.node !== undefined ? { nodeName: flags.node } : {}),
    locale: opts.locale,
  });

  let indexCallbacks:
    { onUpdated: () => void; onError: (err: unknown) => void } | undefined;
  const sampler = createMongoTopSampler(target, {
    locale: opts.locale,
    onIndexAuditUpdated: () => indexCallbacks?.onUpdated(),
    onIndexAuditError: (err) => indexCallbacks?.onError(err),
  });
  try {
    const singleShot = flags.once || flags.json || !isInteractive();
    if (singleShot) {
      const snapshot = await sampler.sample({
        includeIndexes: flags.includeIndexes,
      });
      if (flags.json) {
        stdout.write(`${JSON.stringify({ ok: true, snapshot }, null, 2)}\n`);
      } else {
        stdout.write(
          renderMongoTopFrame({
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
      indexIntervalSec: flags.indexIntervalSec,
      includeIndexes: flags.includeIndexes,
      locale: opts.locale,
      registerIndexCallbacks: (cb) => {
        indexCallbacks = cb;
      },
    });
  } finally {
    await sampler.close();
  }
};

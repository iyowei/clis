/**
 * `codd top` 子命令参数解析与双语帮助渲染 (<= 80 显示列, 零折行, 英文零 CJK)。
 */
import {
  type Locale,
  alignHelpRow,
  computeHelpDescColumn,
  t,
} from '@iyowei/cli-i18n';

import { CliArgError } from './args.ts';
import { palette } from './ui/ansi.ts';
import { printHeader } from './ui/index.ts';

export interface CoddTopFlags {
  manifestPath?: string;
  uri?: string;
  ssh?: string;
  node?: string;
  intervalSec: number;
  indexIntervalSec: number;
  once: boolean;
  includeIndexes: boolean;
  tab: 1 | 2 | 3;
  help: boolean;
  json: boolean;
}

const takeVal = (
  argv: readonly string[],
  idx: number,
  flag: string,
  locale: Locale,
): string => {
  const next = argv[idx + 1];
  if (next === undefined || next.trim() === '' || next.startsWith('-')) {
    throw new CliArgError(
      t(
        locale,
        `参数 ${flag} 缺少取值, 请运行 codd top --help 查看说明`,
        `Option ${flag} requires a value; run 'codd top --help' for usage`,
      ),
    );
  }
  return next;
};

const parseBoundedNumber = (
  raw: string,
  flag: string,
  min: number,
  max: number,
  locale: Locale,
): number => {
  const val = Number(raw);
  if (!Number.isFinite(val) || val < min || val > max) {
    throw new CliArgError(
      t(
        locale,
        `参数 ${flag} 取值非法 '${raw}' (须在 ${min}..${max} 之间)`,
        `Invalid value '${raw}' for ${flag} (expected ${min}..${max})`,
      ),
    );
  }
  return val;
};

const parseTab = (raw: string, locale: Locale): 1 | 2 | 3 => {
  if (raw === '1' || raw === '2' || raw === '3') {
    return Number(raw) as 1 | 2 | 3;
  }
  throw new CliArgError(
    t(
      locale,
      `参数 --tab 仅支持 1 | 2 | 3 (当前收到 '${raw}')`,
      `Invalid --tab value '${raw}' (expected 1 | 2 | 3)`,
    ),
  );
};

export const parseCoddTopArgs = (
  argv: readonly string[],
  locale: Locale,
  json: boolean,
): CoddTopFlags => {
  const flags: CoddTopFlags = {
    intervalSec: 2,
    indexIntervalSec: 300,
    once: false,
    includeIndexes: false,
    tab: 1,
    help: false,
    json,
  };
  let afterDash = false;
  let i = 0;
  while (i < argv.length) {
    const arg = argv[i]!;
    if (afterDash) {
      if (flags.manifestPath !== undefined) {
        throw new CliArgError(
          t(
            locale,
            `重复指定清单路径 '${arg}'`,
            `Duplicate manifest path '${arg}'`,
          ),
        );
      }
      flags.manifestPath = arg;
      i += 1;
      continue;
    }
    if (arg === '--') {
      afterDash = true;
      i += 1;
      continue;
    }
    if (arg === '-h' || arg === '--help') {
      flags.help = true;
    } else if (arg === '--once') {
      flags.once = true;
    } else if (arg === '--include-indexes') {
      flags.includeIndexes = true;
    } else if (arg === '--json') {
      flags.json = true;
    } else if (arg === '--interval' || arg === '-n') {
      flags.intervalSec = parseBoundedNumber(
        takeVal(argv, i, arg, locale),
        arg,
        0.5,
        300,
        locale,
      );
      i += 1;
    } else if (arg.startsWith('--interval=')) {
      flags.intervalSec = parseBoundedNumber(
        arg.slice('--interval='.length),
        '--interval',
        0.5,
        300,
        locale,
      );
    } else if (arg === '--index-interval') {
      flags.indexIntervalSec = parseBoundedNumber(
        takeVal(argv, i, arg, locale),
        arg,
        10,
        86_400,
        locale,
      );
      i += 1;
    } else if (arg.startsWith('--index-interval=')) {
      flags.indexIntervalSec = parseBoundedNumber(
        arg.slice('--index-interval='.length),
        '--index-interval',
        10,
        86_400,
        locale,
      );
    } else if (arg === '--ssh') {
      flags.ssh = takeVal(argv, i, arg, locale);
      i += 1;
    } else if (arg.startsWith('--ssh=')) {
      flags.ssh = arg.slice('--ssh='.length);
    } else if (arg === '--node') {
      flags.node = takeVal(argv, i, arg, locale);
      i += 1;
    } else if (arg.startsWith('--node=')) {
      flags.node = arg.slice('--node='.length);
    } else if (arg === '--uri') {
      flags.uri = takeVal(argv, i, arg, locale);
      i += 1;
    } else if (arg.startsWith('--uri=')) {
      flags.uri = arg.slice('--uri='.length);
    } else if (arg === '--tab') {
      flags.tab = parseTab(takeVal(argv, i, arg, locale), locale);
      i += 1;
    } else if (arg.startsWith('--tab=')) {
      flags.tab = parseTab(arg.slice('--tab='.length), locale);
    } else if (arg.startsWith('-')) {
      throw new CliArgError(
        t(
          locale,
          `codd top 未知选项 '${arg}', 请运行 codd top --help 查看说明`,
          `Unknown option '${arg}' for 'codd top'; run 'codd top --help' for usage`,
        ),
      );
    } else {
      if (flags.manifestPath !== undefined) {
        throw new CliArgError(
          t(
            locale,
            `重复指定清单路径 '${arg}' (已指定 '${flags.manifestPath}')`,
            `Duplicate manifest path '${arg}' (already set to '${flags.manifestPath}')`,
          ),
        );
      }
      flags.manifestPath = arg;
    }
    i += 1;
  }

  if (flags.uri !== undefined && flags.manifestPath !== undefined) {
    throw new CliArgError(
      t(
        locale,
        '--uri 与清单路径互斥, 请仅指定其中之一',
        '--uri cannot be combined with a manifest path; specify only one',
      ),
    );
  }
  return flags;
};

type Row = readonly [token: string, desc: string, arg?: string];

const printRows = (rows: ReadonlyArray<Row>, descCol: number): void => {
  for (const [token, desc, arg] of rows) {
    const plainLeft = arg === undefined ? token : `${token} ${arg}`;
    const styledLeft =
      arg === undefined
        ? palette.mono(token)
        : `${palette.mono(token)} ${palette.dim(arg)}`;
    console.log(
      alignHelpRow(styledLeft, plainLeft, palette.muted(desc), descCol),
    );
  }
};

/** 渲染 `codd top --help` (中英双语, <= 80 显示列, 无折行) */
export const printCoddTopUsage = (locale: Locale): void => {
  const isEn = locale === 'en';
  const options: ReadonlyArray<Row> = isEn
    ? [
        ['-n, --interval', 'Refresh interval in seconds (default: 2)', '<sec>'],
        ['--once', 'Collect one snapshot and exit (non-TTY safe)'],
        ['--json', 'Output single snapshot as structured JSON'],
        ['--include-indexes', 'Run $indexStats dead-index & bloat scan'],
        [
          '--index-interval',
          'Index scan refresh seconds (default: 300)',
          '<sec>',
        ],
        ['--ssh', 'Override SSH target from manifest/lock', '<target>'],
        ['--node', 'Select node name in replica-set manifest', '<name>'],
        ['--uri', 'Connect directly via MongoDB URI (mongosh)', '<uri>'],
        ['--tab', 'Initial TUI tab (1:Apps 2:Slow 3:Indexes)', '<1-3>'],
        ['--lang', 'Override display language (system|en|zh)', '<lang>'],
        ['-h, --help', 'Show this help message'],
      ]
    : [
        ['-n, --interval', '刷新间隔秒数 (默认 2 秒, 范围 0.5..300)', '<秒>'],
        ['--once', '单次采集并打印快照后退出 (适合脚本/管道)'],
        ['--json', '以结构化 JSON 输出单次快照 (供脚本消费)'],
        ['--include-indexes', '附带扫描各库 $indexStats 死索引与膨胀比'],
        ['--index-interval', '索引扫描刷新周期秒数 (默认 300 秒)', '<秒>'],
        ['--ssh', '覆盖清单/锁中的 SSH 目标地址', '<目标>'],
        ['--node', '副本集清单下指定采集的节点名', '<节点>'],
        ['--uri', '跳过清单直接通过 MongoDB URI 采集', '<uri>'],
        ['--tab', '初始页签 (1:应用 2:慢查询 3:索引体检)', '<1-3>'],
        ['--lang', '单次覆盖显示语言 (system|en|zh)', '<语言>'],
        ['-h, --help', '打印本帮助说明'],
      ];

  const examples: ReadonlyArray<Row> = isEn
    ? [
        ['codd top app.json', 'Launch live MongoDB TUI monitor'],
        ['codd top app.json --once', 'Print one-shot status snapshot'],
        ['codd top --include-indexes', 'Auto-detect manifest + index audit'],
        ['codd top app.json --json', 'Emit JSON snapshot for scripts'],
      ]
    : [
        ['codd top app.json', '打开实时终端监控面板 (2s 刷新)'],
        ['codd top app.json --once', '采集并打印一次完整运行快照'],
        ['codd top --include-indexes', '自动识别清单并附带死索引扫描'],
        ['codd top app.json --json', '输出结构化 JSON 快照'],
      ];

  const exitCodes: ReadonlyArray<Row> = isEn
    ? [
        ['0', 'Success (TUI exited or snapshot printed)'],
        ['1', 'Error (bad flags, target, or probe failed)'],
        ['130', 'Cancelled (interrupted via Ctrl+C)'],
      ]
    : [
        ['0', '成功 (面板正常退出或快照采集完成)'],
        ['1', '错误 (参数非法、目标或探针采集失败)'],
        ['130', '取消 (用户通过 Ctrl+C 中断)'],
      ];

  const lefts = [...options, ...examples, ...exitCodes].map(([tok, , arg]) =>
    arg === undefined ? tok : `${tok} ${arg}`,
  );
  const descCol = computeHelpDescColumn(lefts, 2);

  printHeader(
    isEn
      ? 'MongoDB Live Monitor (codd top)'
      : 'MongoDB 实时监控面板 (codd top)',
    isEn
      ? 'Connections, WiredTiger, tickets, oplog, app budgets & dead indexes.'
      : '实时观测连接池水位、WiredTiger、Ticket、Oplog、应用预算与死索引。',
  );

  console.log('');
  console.log(`  ${palette.blue(isEn ? 'Usage' : '用法', true)}`);
  console.log(
    `    ${palette.title('codd top')} ${palette.dim(isEn ? '[manifest.json] [options]' : '[配置文件.json] [选项]')}`,
  );

  console.log('');
  console.log(`  ${palette.blue(isEn ? 'Options' : '选项', true)}`);
  printRows(options, descCol);

  console.log('');
  console.log(`  ${palette.blue(isEn ? 'Examples' : '示例', true)}`);
  printRows(examples, descCol);

  console.log('');
  console.log(`  ${palette.blue(isEn ? 'Exit Codes' : '退出码', true)}`);
  printRows(exitCodes, descCol);
  console.log('');
};

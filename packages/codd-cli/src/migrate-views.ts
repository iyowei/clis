/**
 * `codd migrate` 双语帮助页 (严格 <= 80 显示列、零 ANSI 降级、英文零 CJK)
 * 与 Apple HIG 风格 Preflight / 迁移结果 / 对账卡片渲染视图。
 */
import {
  type Locale,
  alignHelpRow,
  computeHelpDescColumn,
  sanitizeCliText,
} from '@iyowei/cli-i18n';
import { stripAnsi } from '@iyowei/cli-tty';
import type { MigratePreflightReport, MigrateResult } from '@iyowei/codd';

import { ct } from './i18n.ts';
import { displayWidth, getTermCols } from './ui/ansi.ts';
import {
  palette,
  printAlert,
  printHeader,
  printSummaryCard,
  wrapMultiline,
} from './ui/index.ts';

type HelpLeftTone = 'title' | 'mono' | 'green' | 'red' | 'amber';
type HelpRow = readonly [
  token: string,
  desc: string,
  arg?: string,
  tone?: HelpLeftTone,
];

const GITHUB_URL =
  'https://github.com/iyowei/clis/blob/main/packages/codd/docs/designs/migration.md';

const styleToken = (token: string, tone: HelpLeftTone): string => {
  if (tone === 'title') return palette.title(token);
  if (tone === 'green') return palette.green(token, true);
  if (tone === 'red') return palette.red(token, true);
  if (tone === 'amber') return palette.amber(token, true);
  return palette.mono(token);
};

const printHelpSection = (title: string): void => {
  console.log('');
  console.log(`  ${palette.blue(title, true)}`);
};

const printHelpRows = (
  rows: ReadonlyArray<HelpRow>,
  descCol: number,
  defaultTone: HelpLeftTone = 'mono',
): void => {
  const maxWidth = Math.min(80, Math.max(52, getTermCols()));
  const descWidth = Math.max(22, maxWidth - descCol - 4);
  for (const [token, desc, arg, tone] of rows) {
    const plainLeft = arg === undefined ? token : `${token} ${arg}`;
    const styledLeft =
      arg === undefined
        ? styleToken(token, tone ?? defaultTone)
        : `${styleToken(token, tone ?? defaultTone)} ${palette.dim(arg)}`;
    const wrapped = wrapMultiline(desc, descWidth);
    console.log(
      alignHelpRow(
        styledLeft,
        plainLeft,
        palette.muted(wrapped[0] ?? ''),
        descCol,
      ),
    );
    const contIndent = ' '.repeat(
      4 + Math.max(descCol, displayWidth(plainLeft) + 2),
    );
    for (let i = 1; i < wrapped.length; i += 1) {
      console.log(`${contIndent}${palette.muted(wrapped[i]!)}`);
    }
  }
};

const collectLefts = (rows: ReadonlyArray<HelpRow>): string[] =>
  rows.map(([token, , arg]) => (arg === undefined ? token : `${token} ${arg}`));

/** 渲染 `codd migrate --help` (中英双语, 严格 <= 80 显示列, 含统一退出码分区) */
export const printMigrateUsage = (locale: Locale): void => {
  const isEn = locale === 'en';
  const sourceOpts: ReadonlyArray<HelpRow> = isEn
    ? [
        ['--from', 'Source MongoDB URI (no inline password)', '<uri>'],
        ['--from-archive', 'Offline mongodump archive path', '<path>'],
        ['--from-ssh', 'Optional SSH tunnel target for source', '<ssh>'],
        ['--from-user', 'Source user (pwd via CODD_FROM_PASSWORD)', '<user>'],
        ['--from-auth-source', 'Source authSource database', '<db>'],
        [
          '--from-auth-mechanism',
          'Source authMechanism (auto by default)',
          '<m>',
        ],
      ]
    : [
        ['--from', '源端标准 MongoDB URI (严禁内联密码)', '<uri>'],
        ['--from-archive', '本地离线 mongodump 归档路径', '<路径>'],
        ['--from-ssh', '源端可选 SSH 隧道目标 (别名或 ssh 命令)', '<ssh>'],
        ['--from-user', '源端用户名 (密码走 CODD_FROM_PASSWORD)', '<用户>'],
        [
          '--from-auth-source',
          '源端认证库 authSource (默认库名/admin)',
          '<db>',
        ],
        [
          '--from-auth-mechanism',
          '源端认证机制 (默认兼容 SCRAM-1/256)',
          '<机制>',
        ],
      ];

  const targetOpts: ReadonlyArray<HelpRow> = isEn
    ? [
        ['--to', 'Target codd manifest or MongoDB URI', '<dst>'],
        ['--to-ssh', 'Optional SSH tunnel (overrides manifest)', '<ssh>'],
        ['--to-user', 'Target user (pwd via CODD_TO_PASSWORD)', '<user>'],
        ['--to-auth-source', 'Target authSource database (URI mode)', '<db>'],
        ['--to-host', 'Override target host:port (e.g. K8s PF)', '<h:p>'],
        ['--from-db', 'Source DB name (single-DB mode)', '<db>'],
        ['--to-db', 'Target DB name (defaults to --from-db)', '<db>'],
        ['--map', 'Repeatable multi-DB mapping', '<s=d>'],
        ['--include', 'Include collection (repeatable)', '<coll>'],
        ['--exclude', 'Exclude collection (repeatable)', '<coll>'],
      ]
    : [
        ['--to', '目标 codd 清单 (mongodb-*.json) 或 URI', '<目标>'],
        ['--to-ssh', '目标端 SSH 隧道 (覆盖清单 sshTarget)', '<ssh>'],
        ['--to-user', '目标用户名 (密码走 CODD_TO_PASSWORD)', '<用户>'],
        ['--to-auth-source', '目标认证库 authSource (URI 模式)', '<db>'],
        ['--to-host', '覆盖目标连接地址 (如 K8s 端口转发)', '<h:p>'],
        ['--from-db', '单库源库名 (可从 --from URI 推断)', '<db>'],
        ['--to-db', '单库目标库名 (缺省同 --from-db)', '<db>'],
        ['--map', '多库显式映射 (可重复传入)', '<s=d>'],
        ['--include', '仅迁指定集合 (可重复, 保留空格)', '<集合>'],
        ['--exclude', '排除指定集合 (可重复, 保留空格)', '<集合>'],
      ];

  const modeOpts: ReadonlyArray<HelpRow> = isEn
    ? [
        ['-i, --wizard', 'Interactive 4-step migration wizard'],
        ['--dry-run', 'Preflight checks & risk plan only (no writes)'],
        ['--stream', 'Stream dump | restore without staging archive'],
        ['--oplog', 'Consistent RS snapshot (no rename / filters)'],
        ['--drop', 'Drop matching collections (never dropDatabase)'],
        ['--strip-deprecated-index-options', 'Rebuild sanitized v:2 indexes'],
        ['--no-index-restore', 'Skip restoring secondary indexes'],
        ['--keep-archive', 'Keep local temp archive for troubleshooting'],
        ['--post-backup', 'Run make backup on target codd stack'],
        ['--tools', 'Toolchain mode (auto | local | container)', '<mode>'],
        ['--tools-image', 'Container image override for tools', '<img>'],
        ['--local', 'Resolve --to manifest from current directory'],
        ['-y, --yes', 'Skip interactive confirmation prompts'],
        ['--json', 'Structured JSON to stdout, logs to stderr'],
        ['--lang', 'Override language (system | en | zh)', '<lang>'],
        ['-h, --help', 'Show this help message'],
      ]
    : [
        ['-i, --wizard', '打开 4 步交互式迁移向导 (无回显输密)'],
        ['--dry-run', '仅执行 Preflight 体检与风险预览, 零写入'],
        ['--stream', '流式 dump | restore 免占双倍磁盘'],
        ['--oplog', '副本集一致快照 (禁用于单机或改库名)'],
        ['--drop', '覆写同名集合 (绝不执行 dropDatabase)'],
        ['--strip-deprecated-index-options', '剥离旧索引选项并重建 v:2 索引'],
        ['--no-index-restore', '跳过恢复二级索引, 迁后人工重建'],
        ['--keep-archive', '保留本地临时归档以便排障 (凭据必删)'],
        ['--post-backup', '验真后在目标 codd 栈触发 make backup'],
        ['--tools', '工具链策略 (auto | local | container)', '<策略>'],
        ['--tools-image', '容器工具后端镜像覆写', '<镜像>'],
        ['--local', '从当前目录解析 --to 清单与状态锁'],
        ['-y, --yes', '跳过交互确认 (--drop 非交互必填)'],
        ['--json', '结构化 JSON 输出至 stdout, 禁用交互'],
        ['--lang', '单次覆盖显示语言 (system | en | zh)', '<语言>'],
        ['-h, --help', '显示本帮助说明'],
      ];

  const exitCodes: ReadonlyArray<HelpRow> = isEn
    ? [
        ['0', 'Migration or --dry-run preflight succeeded', undefined, 'green'],
        [
          '1',
          'Validation, preflight block, or runtime error',
          undefined,
          'red',
        ],
        ['130', 'Cancelled via Ctrl+C, SIGTERM, or EOF', undefined, 'amber'],
      ]
    : [
        ['0', '迁移或 --dry-run Preflight 体检成功', undefined, 'green'],
        ['1', '参数/凭据校验、Preflight 拦截或执行失败', undefined, 'red'],
        ['130', '用户通过 Ctrl+C / SIGTERM / EOF 取消', undefined, 'amber'],
      ];

  const descCol = Math.min(
    36,
    computeHelpDescColumn([
      ...collectLefts(sourceOpts),
      ...collectLefts(targetOpts),
      ...collectLefts(modeOpts),
      ...collectLefts(exitCodes),
    ]),
  );

  printHeader(
    isEn ? 'MongoDB Database Migration' : 'MongoDB 数据库安全迁移',
    isEn
      ? 'Cross-host, cross-major-version migration with orthogonal SSH tunnels, namespace renaming, SHA-256 verification, and app-account reconciliation.'
      : '跨形态、跨主机、跨大版本安全迁移: 通道解耦、命名空间改名、SHA-256 验真与业务账号全量对账。',
  );

  printHelpSection(isEn ? 'Usage' : '用法');
  console.log(
    `    ${palette.title('codd migrate')} ${palette.dim(isEn ? '[options]' : '[选项]')}`,
  );

  printHelpSection(isEn ? 'Source Options' : '源端选项');
  printHelpRows(sourceOpts, descCol);

  printHelpSection(isEn ? 'Target & Mapping Options' : '目标与映射选项');
  printHelpRows(targetOpts, descCol);

  printHelpSection(isEn ? 'Execution & Safety Options' : '执行与安全选项');
  printHelpRows(modeOpts, descCol);

  printHelpSection(isEn ? 'Environment' : '环境变量');
  console.log(
    `    ${palette.mono('CODD_FROM_PASSWORD')}   ${palette.muted(isEn ? 'Source password (never on CLI)' : '源库密码 (严禁进命令行)')}`,
  );
  console.log(
    `    ${palette.mono('CODD_TO_PASSWORD')}     ${palette.muted(isEn ? 'Target password (URI or manifest)' : '目标库密码 (URI 或清单)')}`,
  );
  console.log(
    `    ${palette.mono('CODD_TO_APP_PASSWORD')} ${palette.muted(isEn ? 'Optional target app password' : '可选目标业务库验真密码')}`,
  );

  printHelpSection(isEn ? 'Exit Codes' : '退出码');
  printHelpRows(exitCodes, descCol);

  printHelpSection(isEn ? 'Docs & Source' : '文档与源码');
  console.log(`    ${palette.mono(GITHUB_URL)}`);
  console.log('');
};

export const capturePlainMigrateUsage = (locale: Locale): string => {
  const lines: string[] = [];
  const origLog = console.log;
  console.log = (...args: unknown[]) => {
    lines.push(stripAnsi(args.map((a) => String(a)).join(' ')));
  };
  try {
    printMigrateUsage(locale);
  } finally {
    console.log = origLog;
  }
  return lines.join('\n');
};

const formatSizeHuman = (bytes: number): string => {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
};

/** 渲染 Preflight 体检摘要与风险项 (供成功预览与 Preflight 拦截路径复用) */
export const printMigratePreflightSummary = (
  pre: MigratePreflightReport,
): void => {
  const mappingText = pre.mappings
    .map((m) => (m.fromDb === m.toDb ? m.fromDb : `${m.fromDb} -> ${m.toDb}`))
    .join(', ');
  const versionSpan = pre.sourceVersion
    ? `${pre.sourceVersion} (${pre.sourceTopology ?? 'unknown'}) -> ${pre.targetVersion} (${pre.targetTopology})`
    : `archive -> ${pre.targetVersion} (${pre.targetTopology})`;
  const toolsText = pre.tools.toolsImage
    ? `${pre.tools.backend} (${pre.tools.toolsImage})`
    : `${pre.tools.backend}${pre.tools.mongodumpVersion ? ` · tools ${pre.tools.mongodumpVersion}` : ''}`;

  const preRows: Array<[string, string]> = [
    [
      ct('源端', 'Source'),
      `${sanitizeCliText(pre.sourceDisplay)}${pre.sourceTunnelUsed ? ' [SSH]' : ''}`,
    ],
    [
      ct('目标端', 'Target'),
      `${sanitizeCliText(pre.targetDisplay)}${pre.targetTunnelUsed ? ' [SSH]' : ''}`,
    ],
    [ct('库映射', 'Mappings'), mappingText],
    [ct('版本与拓扑', 'Versions'), versionSpan],
    [ct('工具链', 'Toolchain'), toolsText],
  ];

  for (const m of pre.mappings) {
    const colls = pre.sourceCollections[m.fromDb];
    if (colls !== undefined) {
      const totalDocs = colls.reduce((acc, c) => acc + (c.docCount ?? 0), 0);
      const totalIdx = colls.reduce((acc, c) => acc + c.indexes.length, 0);
      preRows.push([
        ct(`源库 ${m.fromDb}`, `Source ${m.fromDb}`),
        ct(
          `${colls.length} 个集合 · ${totalDocs} 文档 · ${totalIdx} 个索引`,
          `${colls.length} collections · ${totalDocs} docs · ${totalIdx} indexes`,
        ),
      ]);
    }
  }

  printSummaryCard(
    ct('Preflight 体检概览', 'Preflight Summary'),
    pre.crossMajorVersion
      ? ct('跨大版本迁移', 'Cross-Major Upgrade')
      : ct('同主版本迁移', 'Same-Major Migration'),
    preRows,
  );
};

/** 渲染 Preflight 预览或正式迁移完成的终端 HIG 摘要面板 */
export const printMigrateOutcome = (res: MigrateResult): void => {
  const pre = res.preflight;
  printHeader(
    res.dryRun
      ? ct(
          '迁移 Preflight 体检计划 (Dry Run · 零写入)',
          'Migration Preflight Plan (Dry Run · Zero Writes)',
        )
      : ct('数据库迁移完成并验真通过', 'Database Migration Verified'),
    res.dryRun
      ? ct(
          '已完成源/目标版本、拓扑、索引兼容性、目标非空与磁盘空间检查。',
          'Verified versions, topology, index compatibility, target state, and disk headroom.',
        )
      : ct(
          `耗时 ${(res.durationMs / 1000).toFixed(2)}s · 全量集合文档数、索引与目标业务账号权限验真通过。`,
          `Completed in ${(res.durationMs / 1000).toFixed(2)}s · collections, doc counts, indexes & app credentials verified.`,
        ),
  );

  printMigratePreflightSummary(pre);

  for (const w of res.warnings) {
    console.log('');
    printAlert('warn', sanitizeCliText(w));
  }

  if (res.crossVersionWarnings.length > 0) {
    console.log('');
    printAlert(
      'ok',
      ct(
        `已识别并放行 ${res.crossVersionWarnings.length} 条预期跨版本 mongorestore Warning (成败以退出码与后置全量对账为准)`,
        `Recognized ${res.crossVersionWarnings.length} expected cross-version mongorestore warning(s) (verified via exit code & reconciliation)`,
      ),
    );
  }

  if (!res.dryRun && res.reconciled.length > 0) {
    const verifyRows: Array<[string, string]> = [];
    for (const tr of res.transfers) {
      verifyRows.push([
        ct(`传输 [${tr.fromDb}]`, `Transfer [${tr.fromDb}]`),
        `${tr.mode} · ${formatSizeHuman(tr.sizeBytes)} · sha256=${tr.localSha256.slice(0, 16)}...`,
      ]);
    }
    for (const rec of res.reconciled) {
      const docs = rec.collections.reduce((s, c) => s + (c.actualDocs ?? 0), 0);
      const idxs = rec.collections.reduce((s, c) => s + c.actualIndexCount, 0);
      verifyRows.push([
        ct(`验真 [${rec.toDb}]`, `Verified [${rec.toDb}]`),
        ct(
          `✓ ${rec.collections.length} 集合 · ${docs} 文档 · ${idxs} 索引 (业务账号: ${rec.verifiedWithUser})`,
          `✓ ${rec.collections.length} collections · ${docs} docs · ${idxs} indexes (app user: ${rec.verifiedWithUser})`,
        ),
      ]);
    }
    if (res.postBackup?.executed) {
      verifyRows.push([
        ct('首份原生备份', 'Post Backup'),
        ct(
          `✓ 已在 ${res.postBackup.stackDir ?? ''} 完成 make backup`,
          `✓ Completed make backup in ${res.postBackup.stackDir ?? ''}`,
        ),
      ]);
    }
    for (const kept of res.preservedArchives) {
      verifyRows.push([ct('保留归档', 'Kept Archive'), kept]);
    }
    printSummaryCard(
      ct('对账与权限验真报告', 'Reconciliation & Auth Report'),
      ct('全部通过', 'ALL PASSED'),
      verifyRows,
    );
  }
  console.log('');
};

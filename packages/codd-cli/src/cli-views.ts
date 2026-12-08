/**
 * codd CLI 帮助页、`codd init` 模板导出与部署包结果面板渲染视图 (中英双语)。
 */
import {
  type Locale,
  alignHelpRow,
  computeHelpDescColumn,
  sanitizeCliText,
} from '@iyowei/cli-i18n';
import { type GenerateResult } from '@iyowei/codd';
import { formatEphemeralCredentialsCard } from '@iyowei/db-state';

import { type InitExportResult, exportSchemaAndSample } from './cli-init.ts';
import { ct, getCoddLocale } from './i18n.ts';
import { displayWidth, getTermCols } from './ui/ansi.ts';
import {
  palette,
  printAlert,
  printHeader,
  printSummaryCard,
  wrapMultiline,
} from './ui/index.ts';
import type { WorkspaceScope } from './workspace.ts';

export { type InitExportResult, exportSchemaAndSample };

const printHelpSection = (title: string): void => {
  console.log('');
  console.log(`  ${palette.blue(title, true)}`);
};

type HelpLeftTone = 'title' | 'mono' | 'green' | 'red' | 'amber';

type HelpRowInput = readonly [
  token: string,
  desc: string,
  arg?: string,
  tone?: HelpLeftTone,
];

const styleHelpToken = (token: string, tone: HelpLeftTone): string => {
  if (tone === 'title') return palette.title(token);
  if (tone === 'green') return palette.green(token, true);
  if (tone === 'red') return palette.red(token, true);
  if (tone === 'amber') return palette.amber(token, true);
  return palette.mono(token);
};

/**
 * 渲染帮助两栏行。
 * 遵循全仓「单轴线右栏左对齐」规范: 调用方须把全页所有两栏区 (子命令/选项/示例/退出码)
 * 汇总到同一个 `descCol`, 换行续行同样对齐到 `4 + descCol`。
 */
const printHelpRows = (
  rows: ReadonlyArray<HelpRowInput>,
  descCol: number,
  defaultTone: HelpLeftTone = 'mono',
): void => {
  const maxWidth = Math.min(80, Math.max(52, getTermCols()));
  const descWidth = Math.max(24, maxWidth - descCol - 4);
  for (const [token, desc, arg, tone] of rows) {
    const plainLeft = arg === undefined ? token : `${token} ${arg}`;
    const styledToken = styleHelpToken(token, tone ?? defaultTone);
    const styledLeft =
      arg === undefined ? styledToken : `${styledToken} ${palette.dim(arg)}`;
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

const collectHelpRowLefts = (rows: ReadonlyArray<HelpRowInput>): string[] =>
  rows.map(([token, , arg]) => (arg === undefined ? token : `${token} ${arg}`));

const GITHUB_URL = 'https://github.com/iyowei/clis/tree/main/packages/codd-cli';

/** 渲染双语 CLI 帮助页 (全页所有两栏区共用同一右栏列线) */
export const printUsage = (locale: Locale): void => {
  const isEn = locale === 'en';
  const commands: ReadonlyArray<HelpRowInput> = isEn
    ? [
        ['wizard', 'Interactive 4-step setup wizard (-i, --wizard)'],
        ['migrate', 'Safely migrate MongoDB across hosts & versions'],
        ['init', 'Export schema, 2C2G example & .gitignore'],
        ['list', 'List global instances & conflicts (alias: ls)'],
        ['lang', 'Show or save display language (system | en | zh)'],
        ['update', 'Upgrade CLI via detected installer (--check only)'],
        ['uninstall', 'Remove CLI and config (--dry-run / --keep-config)'],
      ]
    : [
        ['wizard', '启动 4 步交互式向导生成安装包 (同 -i / --wizard)'],
        ['migrate', '跨主机/跨版本安全迁移 MongoDB (支持改名与验真)'],
        ['init', '导出 deploy.schema.json、示例清单与 .gitignore'],
        ['list', '查看全局索引与跨实例端口冲突 (同 ls, 支持 --local)'],
        ['lang', '查看/设置显示语言 (system | en | zh, 默认 system)'],
        ['update', '自动识别安装器升级到最新版 (--check 仅检查)'],
        ['uninstall', '彻底卸载 CLI 与配置 (--dry-run 预览 / --keep-config)'],
      ];

  const options: ReadonlyArray<HelpRowInput> = isEn
    ? [
        ['-c, --config', 'JSON manifest path (cwd or global index)', '<path>'],
        ['-o, --out', 'Bundle output dir (default: <manifest>/dist)', '<dir>'],
        ['--local', 'Limit codd ls to current directory only'],
        [
          '--global-only',
          'Store lock & bundle in global XDG dir (no cwd writes)',
        ],
        ['--rotate', 'Rotate app and backup user passwords'],
        ['--rotate-all', 'Rotate all credentials & keyFile including root'],
        [
          '--new-fingerprint',
          'Mint a fresh fingerprint for side-by-side deploys',
        ],
        ['--dry-run', 'Validate manifest and preview sizing (no writes)'],
        ['--json', 'Emit structured JSON output (for scripts & agents)'],
        ['--init-schema', 'Alias for codd init (export schema & example)'],
        [
          '--lang',
          'Override language for this run (system | en | zh)',
          '<lang>',
        ],
        ['--', 'Stop flag parsing; treat next token as file path'],
      ]
    : [
        ['-c, --config', '指定 JSON 清单路径 (当前目录或全局索引)', '<路径>'],
        ['-o, --out', '指定安装包导出目录 (默认 <清单目录>/dist)', '<目录>'],
        ['--local', '仅限 codd ls 只扫描当前目录 (不看全局索引)'],
        ['--global-only', '仅落全局 XDG 状态与数据目录 (零当前目录写入)'],
        ['--rotate', '轮换业务库与备份账号密码 (线上同步后生效)'],
        ['--rotate-all', '轮换含 root 在内的全部密码与密钥 (全新部署前)'],
        ['--new-fingerprint', '生成全新的实例唯一指纹 (同机并行部署新一套库)'],
        ['--dry-run', '只检查配置并预览参数配比, 不写入任何磁盘文件'],
        ['--json', '以结构化 JSON 格式输出结果 (便于脚本与 AI 集成)'],
        ['--init-schema', '与 codd init 等效, 导出 Schema 与参考清单'],
        ['--lang', '单次覆盖显示语言 (system | en | zh)', '<语言>'],
        ['--', '终止选项解析, 其后按清单路径处理 (如 -- -a.json)'],
      ];

  const metaOptions: ReadonlyArray<HelpRowInput> = isEn
    ? [
        ['-V, -v, --version', 'Print current codd version'],
        ['-h, --help', 'Show this help message'],
      ]
    : [
        ['-V, -v, --version', '打印当前 codd 版本号'],
        ['-h, --help', '打印本帮助说明'],
      ];

  const examples: ReadonlyArray<HelpRowInput> = isEn
    ? [
        ['codd wizard', 'Open interactive provisioning wizard'],
        ['codd migrate -i', 'Open interactive database migration wizard'],
        ['codd ls', 'List all tracked instances & port conflicts'],
        ['codd init', 'Export schema, 2C2G example & .gitignore'],
        ['codd mongodb-shared.json --dry-run', 'Preview sizing (no writes)'],
        ['codd lang en', 'Pin display language to English'],
      ]
    : [
        ['codd wizard', '打开交互式配置向导'],
        ['codd migrate -i', '打开交互式数据库迁移向导'],
        ['codd ls', '查看全局所有实例状态与端口冲突'],
        ['codd init', '导出 Schema、示例清单与 .gitignore'],
        ['codd mongodb-shared.json --dry-run', '预览参数配比 (零写入)'],
      ];

  const exitCodes: ReadonlyArray<HelpRowInput> = isEn
    ? [
        [
          '0',
          'Success (--help, --version, init, --dry-run, lang, update, uninstall, bundle)',
          undefined,
          'green',
        ],
        [
          '1',
          'Error (bad flags, manifest/state, update/uninstall, or I/O failure)',
          undefined,
          'red',
        ],
        [
          '130',
          'Cancelled (interactive wizard interrupted via Ctrl+C or EOF)',
          undefined,
          'amber',
        ],
      ]
    : [
        [
          '0',
          '成功 (--help, --version, init, --dry-run, lang, update, uninstall, bundle)',
          undefined,
          'green',
        ],
        [
          '1',
          '错误 (参数错, 清单/状态异常, update/uninstall 或 I/O 失败)',
          undefined,
          'red',
        ],
        [
          '130',
          '取消 (交互式向导被 Ctrl+C 或输入流关闭中断)',
          undefined,
          'amber',
        ],
      ];

  // 全页五组两栏区统一汇总左侧列宽, 保证右侧说明垂直左对齐
  const descCol = computeHelpDescColumn([
    ...collectHelpRowLefts(commands),
    ...collectHelpRowLefts(options),
    ...collectHelpRowLefts(metaOptions),
    ...collectHelpRowLefts(examples),
    ...collectHelpRowLefts(exitCodes),
  ]);

  printHeader(
    isEn ? 'MongoDB 9.0 Provisioning Generator' : 'MongoDB 部署配置生成器',
    isEn
      ? 'Derives WiredTiger cache, compression, and security parameters from your server specs and emits ready-to-ship Podman or Helm bundles.'
      : '根据你的服务器硬件自动推导缓存、压缩与安全参数, 一键导出可直接上线的 MongoDB 9.0 安装包。',
  );

  printHelpSection(isEn ? 'Usage' : '用法');
  console.log(
    `    ${palette.title('codd')} ${palette.dim(isEn ? '[manifest.json] [options]' : '[配置文件.json] [选项]')}`,
  );
  console.log(
    `    ${palette.title('codd')} ${palette.dim(isEn ? '<command> [options]' : '<子命令> [选项]')}`,
  );

  printHelpSection(isEn ? 'Commands' : '子命令');
  printHelpRows(commands, descCol, 'title');

  printHelpSection(isEn ? 'Options' : '选项');
  printHelpRows(options, descCol);
  console.log('');
  printHelpRows(metaOptions, descCol);

  printHelpSection(isEn ? 'Examples' : '示例');
  printHelpRows(examples, descCol, 'title');

  printHelpSection(isEn ? 'Exit Codes' : '退出码');
  printHelpRows(exitCodes, descCol);

  printHelpSection(isEn ? 'Docs & Source' : '文档与源码');
  console.log(`    ${palette.mono(GITHUB_URL)}`);
  console.log('');
};

export const printBundleOutcome = (
  res: GenerateResult,
  dryRun: boolean,
  workspace?: { workDir: string; scope: WorkspaceScope },
): void => {
  for (const w of res.warnings) {
    console.log('');
    printAlert('warn', w);
  }

  const summaryTitle = dryRun
    ? ct(
        '配置校验与参数预览 (Dry Run · 未写入磁盘)',
        'Dry-Run Preview (No Files Written)',
      )
    : ct('安装包已准备就绪', 'Deployment Bundle Ready');
  const lockRow: [string, string] = dryRun
    ? [
        ct('计划无敏伴生锁 (未落盘)', 'Companion Lock (planned)'),
        ct(
          `${res.lockFile} (纯无敏, 可安全纳入 Git)`,
          `${res.lockFile} (zero-secret, safe for Git)`,
        ),
      ]
    : [
        ct('无敏伴生锁文件', 'Companion Lock File'),
        ct(
          `${res.lockFile} (纯无敏, 可安全纳入 Git)`,
          `${res.lockFile} (zero-secret, safe for Git)`,
        ),
      ];
  const indexRow: [string, string] = dryRun
    ? [
        ct('计划全局索引 (未落盘)', 'Global Index (planned)'),
        res.globalIndexFile,
      ]
    : [ct('全局只读索引', 'Global Index'), res.globalIndexFile];

  printSummaryCard(
    summaryTitle,
    ct(
      `${res.deployId} · 指纹 ${res.fingerprint}`,
      `${res.deployId} · fp ${res.fingerprint}`,
    ),
    [
      ...(workspace
        ? [
            [
              ct('工作模式', 'Storage Mode'),
              workspace.scope === 'global-only'
                ? ct(
                    `${workspace.workDir} (全局托管 --global-only, 零当前目录落盘)`,
                    `${workspace.workDir} (--global-only, zero cwd writes)`,
                  )
                : ct(
                    `${workspace.workDir} (清单同目录伴生锁 + 全局自动索引)`,
                    `${workspace.workDir} (companion lock + global index)`,
                  ),
            ] as [string, string],
          ]
        : []),
      [
        ct('唯一实例指纹', 'Instance Fingerprint'),
        ct(
          `${res.fingerprint} (已自动嵌入目录、卷与网络防重名)`,
          `${res.fingerprint} (isolates dirs, volumes, & networks)`,
        ),
      ],
      lockRow,
      indexRow,
      ...res.bundleDirs.map(
        (d, i) =>
          [
            res.bundleDirs.length > 1
              ? ct(`节点安装包 ${i + 1}`, `Node Bundle ${i + 1}`)
              : ct('生成的安装包目录', 'Bundle Directory'),
            d,
          ] as [string, string],
      ),
      ...res.backupDirs.map(
        (b, i) =>
          [
            res.backupDirs.length > 1
              ? ct(`服务器备份路径 ${i + 1}`, `Server Backup ${i + 1}`)
              : ct('服务器备份文件夹', 'Server Backup Dir'),
            b,
          ] as [string, string],
      ),
    ],
  );

  if (!dryRun && res.ephemeralCredentials !== undefined) {
    const lines = formatEphemeralCredentialsCard(res.ephemeralCredentials, {
      locale: getCoddLocale(),
    });
    for (const line of lines) {
      console.log(line);
    }
  }

  console.log('');
  console.log(
    `  ${palette.title(
      dryRun
        ? ct('预览结论:', 'Preview Summary:')
        : ct('接下来只需按顺序执行:', 'Next steps:'),
    )}`,
  );
  for (let idx = 0; idx < res.nextSteps.length; idx += 1) {
    console.log(
      `    ${palette.blue(`${idx + 1}.`, true)}  ${palette.mono(sanitizeCliText(res.nextSteps[idx]!))}`,
    );
  }
  console.log('');
};

/**
 * `scripts/homebrew-formula.ts` 命令行参数解析与帮助文本。
 */
import {
  DEFAULT_NPM_REGISTRY,
  DEFAULT_RELEASE_REPO,
  DEFAULT_TAP_REPO,
} from './homebrew-formula-core.ts';
import { DEFAULT_WAIT_TIMEOUT_MS } from './homebrew-npm-fetch.ts';

export type HomebrewSubcommand =
  'list' | 'generate' | 'bundle' | 'sync' | 'help';

export interface HomebrewCliFlags {
  subcommand: HomebrewSubcommand;
  outDir?: string;
  tool?: string;
  registry: string;
  tapRepo: string;
  releaseRepo: string;
  branch: string;
  waitSeconds: number;
  allowStale: boolean;
  fromLocal: boolean;
  offlineWorkspaceDeps: boolean;
  withReadme: boolean;
  verifyRuby: boolean;
  dryRun: boolean;
  ssh: boolean;
}

export const HOMEBREW_CLI_HELP = [
  'Homebrew Formula 生成、离线捆绑包装配与 Tap 同步工具',
  '',
  '用法:',
  '  bun scripts/homebrew-formula.ts list',
  '  bun scripts/homebrew-formula.ts generate [--out-dir <dir>] [--tool <name>] [--registry <url>] [--release-repo <o/r>] [--from-local] [--with-readme] [--verify-ruby]',
  '  bun scripts/homebrew-formula.ts bundle --tool <name> --out-dir <dir> [--from-local] [--offline-workspace-deps] [--registry <url>]',
  '  bun scripts/homebrew-formula.ts sync [--tap-repo <o/r>] [--release-repo <o/r>] [--branch <name>] [--tool <name>] [--registry <url>] [--dry-run] [--verify-ruby]',
  '',
  '选项:',
  '  --out-dir <dir>            输出目录 (generate 写入 Formula/<name>.rb; bundle 写入 <name>-homebrew-<ver>.tar.gz)',
  '  --tool <name>              仅处理指定单个工具 (如 fan / sweep / codd / wake / rim)',
  `  --registry <url>           npm registry 地址 (默认 ${DEFAULT_NPM_REGISTRY})`,
  `  --tap-repo <o/r>           Homebrew Tap GitHub 仓库 (默认 ${DEFAULT_TAP_REPO})`,
  `  --release-repo <o/r>       offline-bundle 资产托管 GitHub 仓库 (默认 ${DEFAULT_RELEASE_REPO})`,
  '  --branch <name>            Tap 目标分支 (默认 main)',
  `  --wait-seconds <sec>       等待 npm 可见 >= 工作区版本的最长秒数 (默认 ${DEFAULT_WAIT_TIMEOUT_MS / 1000})`,
  '  --allow-stale              允许 npm /latest 低于工作区版本 (跳过新版可见性屏障)',
  '  --from-local               离线模式: 使用工作区版本与占位 SHA-256 (bundle 时基于本地包构建)',
  '  --offline-workspace-deps   bundle --from-local 时从本仓 node_modules 复制运行期依赖 (零外网)',
  '  --with-readme              同步在输出目录根生成 Tap README.md',
  '  --verify-ruby              对生成的每个 .rb 文件调用 ruby -c 执行语法检查',
  '  --dry-run                  仅生成并显示 git diff 摘要, 不上传 Release 资产也不推送 Tap 仓库',
  '  --ssh                      sync 时使用 git@github.com SSH 协议克隆与推送',
  '  -h, --help                 显示本帮助',
  '',
].join('\n');

const VALID_SUBCOMMANDS: ReadonlySet<string> = new Set([
  'list',
  'generate',
  'bundle',
  'sync',
]);

const BOOL_MAP: Readonly<
  Record<
    string,
    | 'allowStale'
    | 'fromLocal'
    | 'offlineWorkspaceDeps'
    | 'withReadme'
    | 'verifyRuby'
    | 'dryRun'
    | 'ssh'
  >
> = {
  '--allow-stale': 'allowStale',
  '--from-local': 'fromLocal',
  '--offline-workspace-deps': 'offlineWorkspaceDeps',
  '--with-readme': 'withReadme',
  '--verify-ruby': 'verifyRuby',
  '--dry-run': 'dryRun',
  '--ssh': 'ssh',
};

const VAL_MAP: Readonly<
  Record<
    string,
    'outDir' | 'tool' | 'registry' | 'tapRepo' | 'releaseRepo' | 'branch'
  >
> = {
  '--out-dir': 'outDir',
  '--tool': 'tool',
  '--registry': 'registry',
  '--tap-repo': 'tapRepo',
  '--release-repo': 'releaseRepo',
  '--branch': 'branch',
};

export function parseHomebrewCliFlags(
  argv: readonly string[],
): HomebrewCliFlags {
  const flags: HomebrewCliFlags = {
    subcommand: 'help',
    registry: DEFAULT_NPM_REGISTRY,
    tapRepo: DEFAULT_TAP_REPO,
    releaseRepo: DEFAULT_RELEASE_REPO,
    branch: 'main',
    waitSeconds: DEFAULT_WAIT_TIMEOUT_MS / 1000,
    allowStale: false,
    fromLocal: false,
    offlineWorkspaceDeps: false,
    withReadme: false,
    verifyRuby: false,
    dryRun: false,
    ssh: false,
  };
  const first = argv[0];
  if (
    first === undefined ||
    first === '-h' ||
    first === '--help' ||
    first === 'help'
  ) {
    return flags;
  }
  if (!VALID_SUBCOMMANDS.has(first)) {
    throw new Error(
      `未知子命令: ${first} (支持 list | generate | bundle | sync)`,
    );
  }
  flags.subcommand = first as HomebrewSubcommand;

  for (let i = 1; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (arg === '-h' || arg === '--help') {
      flags.subcommand = 'help';
      return flags;
    }
    const boolKey = BOOL_MAP[arg];
    if (boolKey !== undefined) {
      flags[boolKey] = true;
      continue;
    }
    if (arg === '--wait-seconds') {
      const raw = argv[i + 1];
      const num = raw !== undefined ? Number(raw) : Number.NaN;
      if (!Number.isFinite(num) || num < 0) {
        throw new Error(`选项 --wait-seconds 需要非负数字: "${raw ?? ''}"`);
      }
      flags.waitSeconds = num;
      i += 1;
      continue;
    }
    const valKey = VAL_MAP[arg];
    if (valKey !== undefined) {
      const val = argv[i + 1];
      if (val === undefined || val.startsWith('-')) {
        throw new Error(`选项 ${arg} 缺少取值`);
      }
      flags[valKey] = val;
      i += 1;
      continue;
    }
    throw new Error(`未知参数: ${arg}`);
  }
  return flags;
}

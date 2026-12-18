/**
 * CLI Node/Bun 通用分发启动器 (`bin/<binName>.mjs`) 单源渲染器:
 * 由 `launcher-template.ts` 的 `LauncherSpec` 驱动, 供 `generate-launchers.ts` 与
 * `lint-cli-contracts.ts` 共用, 彻底消除五份独立复制的 `.mjs` 启动器。
 */
import type { LauncherSpec } from './launcher-template.ts';

function renderPreamble(spec: LauncherSpec): string {
  const entrySummary = spec.sourceFallback
    ? `npm 分发 \`dist/${spec.cliFile}\` / 仓内开发回退 \`src/cli.ts\` / 单测直导导出函数`
    : `npm 分发 \`dist/${spec.cliFile}\` (仅认构建产物) / 单测直导导出函数`;
  return [
    '#!/usr/bin/env node',
    `/**\n * CLI 启动器 (${spec.pkgName}): 承接 ${entrySummary},\n * 挑选运行时 (Bun 优先, 其次 Node >= 22.18) 后启动真实入口。\n *`,
    ' * 安全防线与进程模型:\n * 1. 防 cwd 劫持: win32 与 POSIX 均只从 PATH 绝对路径解析可执行文件 (win32 严判盘符或 UNC 绝对路径并仅认\n *    `.com`/`.exe`, 拦截 Git Bash 注入的 `/usr/bin` 盘根相对路径), 绝不从当前工作目录解析同名 bun/node;',
    ` * 2. Bun 工作目录配置隔离: 选中 Bun 时强制附加 \`--config=<pkg>/bin/bunfig.toml\` 与 \`--no-env-file\`\n *    (隔离配置缺失即报错拒绝, 不静默退回无隔离态), 并透传 \`CLIS_BUN_ISOLATED=1\`;\n * 3. 产物自证: \`dist/${spec.cliFile}\` 与 \`dist/manifest.json\` 校验 \`schemaVersion === 1\` 与 SHA-256,\n *    不符即拒执行;`,
    ' * 4. 零多余派生 + 信号收口: 当前已是隔离 Bun 或合格 Node (且无 Bun 可切) 时直接同进程 `import` 入口;\n *    跨运行时切换以异步 `spawn` 派发: Windows 忽略 SIGINT 交由控制台原生 CTRL_C_EVENT 收口,\n *    POSIX 透传 SIGTERM/SIGHUP 并按 TTY 防重发策略转发 SIGINT (防挂死与孤儿), 子进程退出后解挂并透传信号或退出码。\n */',
    "import { spawn, spawnSync } from 'node:child_process';\nimport { createHash } from 'node:crypto';\nimport { existsSync, readFileSync, realpathSync, statSync } from 'node:fs';\nimport { basename, dirname, join, posix, resolve, win32 } from 'node:path';\nimport { fileURLToPath, pathToFileURL } from 'node:url';",
    '',
    `const CLI_FILE = '${spec.cliFile}';\nconst MANIFEST_FILE = 'manifest.json';\nconst WIN32_EXEC_EXTS = ['.com', '.exe'];\nconst WIN32_ABS_DIR_RE =\n  /^(?:[A-Za-z]:[/\\\\]|\\\\\\\\(?![?.][/\\\\])[^\\\\/]+[/\\\\][^\\\\/]+)/;\nconst MIN_NODE_MAJOR = 22;\nconst MIN_NODE_MINOR = 18;`,
  ].join('\n');
}

function renderRuntimeResolvers(): string {
  return `/** 校验 Node.js 版本是否满足 >= 22.18.0 下限 */
export const isSupportedNodeVersion = (rawVersion) => {
  if (typeof rawVersion !== 'string') return false;
  const match = /^v?(\\d+)\\.(\\d+)/.exec(rawVersion.trim());
  if (match === null) return false;
  const major = Number(match[1]);
  const minor = Number(match[2]);
  return (
    major > MIN_NODE_MAJOR ||
    (major === MIN_NODE_MAJOR && minor >= MIN_NODE_MINOR)
  );
};

/** 判定解析出的运行时是否为 Bun */
const isBunRuntime = (runtime) => {
  const name = basename(runtime).toLowerCase();
  return name === 'bun' || name === 'bun.exe' || name === 'bun.com';
};

const UNSAFE_BUN_ENV_RE = /^(?:bun_options|bun_inspect_preload)$/i;
const stripUnsafeBunEnv = (baseEnv) =>
  Object.fromEntries(
    Object.entries(baseEnv).filter(
      ([k, v]) => v !== undefined && !UNSAFE_BUN_ENV_RE.test(k),
    ),
  );

/** 探测命令是否可执行 (Bun 看退出码 0, Node 另校验 >= 22.18.0; 带超时防异常 PATH 二进制挂死) */
export const available = (command, timeoutMs = 5_000) => {
  const isBun = isBunRuntime(command);
  const res = spawnSync(command, ['--version'], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'ignore'],
    timeout: timeoutMs,
    windowsHide: true,
    ...(isBun ? { env: stripUnsafeBunEnv(process.env) } : undefined),
  });
  return res.status === 0 && (isBun || isSupportedNodeVersion(res.stdout));
};

/** 路径处是否为普通文件 */
const isFileAt = (path) => {
  try {
    return statSync(path).isFile();
  } catch {
    return false;
  }
};

/** 在 PATH 中解析命令的全部候选绝对路径 (win32 语义), 严格拦截空、相对与盘根相对条目并去重 */
export const resolveWin32Executables = (name, pathEnv, fileProbe) => {
  const found = [];
  const seen = new Set();
  for (const raw of pathEnv.split(';')) {
    const trimmed = raw.trim();
    const unquoted =
      trimmed.length > 1 && trimmed.startsWith('"') && trimmed.endsWith('"')
        ? trimmed.slice(1, -1).trim()
        : trimmed;
    if (unquoted === '' || !WIN32_ABS_DIR_RE.test(unquoted)) continue;
    for (const ext of WIN32_EXEC_EXTS) {
      const candidate = win32.join(unquoted, name + ext);
      const key = candidate.toLowerCase();
      if (seen.has(key)) continue;
      if (fileProbe(candidate)) {
        seen.add(key);
        found.push(candidate);
      }
    }
  }
  return found;
};

/** 在 PATH 中解析命令的全部候选绝对路径 (POSIX 语义), 跳过空与相对条目并去重 */
export const resolvePosixExecutables = (name, pathEnv, fileProbe) => {
  const found = [];
  const seen = new Set();
  for (const dir of pathEnv.split(':')) {
    if (dir === '' || !dir.startsWith('/')) continue;
    const candidate = posix.join(dir, name);
    if (seen.has(candidate)) continue;
    if (fileProbe(candidate)) {
      seen.add(candidate);
      found.push(candidate);
    }
  }
  return found;
};

const defaultPathEnv = (platform) => {
  if (process.env.PATH !== undefined && process.env.PATH !== '') {
    return process.env.PATH;
  }
  if (platform === 'win32' && process.env.Path !== undefined) {
    return process.env.Path;
  }
  return '';
};

/** 挑选运行时: 缺省 Bun 优先、其次 Node (>= 22.18); 皆无则 null */
export const pickRuntime = ({
  platform = process.platform,
  pathEnv = defaultPathEnv(platform),
  fileProbe = isFileAt,
  probe = available,
  names = ['bun', 'node'],
} = {}) => {
  for (const name of names) {
    const candidates =
      platform === 'win32'
        ? resolveWin32Executables(name, pathEnv, fileProbe)
        : resolvePosixExecutables(name, pathEnv, fileProbe);
    for (const candidate of candidates) {
      if (probe(candidate)) return candidate;
    }
  }
  return null;
};`;
}

function renderArtifactAndEntry(spec: LauncherSpec): string {
  const { binName } = spec;
  return `/** 产物自证: 核对 dist/\${CLI_FILE} 与 dist/manifest.json 的摘要是否同源 */
const artifactProblem = (distDir) => {
  const manifestPath = join(distDir, MANIFEST_FILE);
  if (!existsSync(manifestPath)) return \`缺少产物清单 (dist/\${MANIFEST_FILE})\`;
  let manifest;
  try {
    manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
  } catch {
    return \`产物清单 (dist/\${MANIFEST_FILE}) 损坏, 不是合法 JSON\`;
  }
  if (manifest?.schemaVersion !== 1) {
    return \`产物清单 (dist/\${MANIFEST_FILE}) 的 schemaVersion 不是受支持的版本 (期望 1)\`;
  }
  const recorded = manifest?.cliSha256;
  if (typeof recorded !== 'string') {
    return \`产物清单 (dist/\${MANIFEST_FILE}) 缺少 cliSha256 字段\`;
  }
  let actual;
  try {
    actual = createHash('sha256')
      .update(readFileSync(join(distDir, CLI_FILE)))
      .digest('hex');
  } catch {
    return \`产物 (dist/\${CLI_FILE}) 读不出来, 摘要算不出\`;
  }
  if (recorded !== actual) {
    return \`产物 (dist/\${CLI_FILE}) 的摘要与清单记录不符\`;
  }
  return null;
};

const realpath = realpathSync.native ?? realpathSync;
const WIN32_PATH_RE = /^(?:[A-Za-z]:[/\\\\]|\\\\\\\\)/;

const stripWin32ExtendedPrefix = (p) => {
  if (p.startsWith('\\\\\\\\?\\\\UNC\\\\') || p.startsWith('\\\\\\\\?\\\\unc\\\\')) {
    return '\\\\\\\\' + p.slice(8);
  }
  if (p.startsWith('\\\\\\\\?\\\\')) return p.slice(4);
  return p;
};

const fileUrlToFsPath = (url, platform = process.platform) => {
  const isWinUrl =
    typeof url === 'string' &&
    (/^file:\\/\\/\\/[A-Za-z]:/.test(url) ||
      (platform === 'win32' &&
        url.startsWith('file://') &&
        !url.startsWith('file:///')));
  return fileURLToPath(url, { windows: isWinUrl });
};

const normalizeEntryPath = (p, platform = process.platform) => {
  const input = platform === 'win32' ? stripWin32ExtendedPrefix(p) : p;
  let normalized = resolve(input);
  if (platform !== 'win32' && input.startsWith('/')) {
    normalized = posix.resolve(input);
  } else if (WIN32_PATH_RE.test(input)) {
    normalized = win32.resolve(input);
  }
  if (platform === process.platform) {
    try {
      normalized = realpath(normalized);
    } catch {
      // realpath 不可用时保留规范绝对路径做字面比对
    }
  }
  const clean =
    platform === 'win32' ? stripWin32ExtendedPrefix(normalized) : normalized;
  return platform === 'win32' ? clean.toLowerCase() : clean;
};

/** 本文件是否作为入口被直接执行 (双端 resolve + realpath.native 归一 + win32 大小写折叠) */
export const isEntry = (
  entryArg = process.argv[1],
  selfUrl = import.meta.url,
  platform = process.platform,
) => {
  if (typeof entryArg !== 'string' || entryArg === '') return false;
  const self = fileUrlToFsPath(selfUrl, platform);
  return (
    normalizeEntryPath(entryArg, platform) ===
    normalizeEntryPath(self, platform)
  );
};

/** 跨运行时异步派生子进程: POSIX 转发 SIGTERM/SIGHUP 并按 TTY 防重发转发 SIGINT, Windows 交由控制台原生 CTRL_C_EVENT, settled 防重入 */
const runChild = (command, args, extraEnv) =>
  new Promise((resolveExit) => {
    // 透传入口路径供更新引擎识别源码软链装态; 派生 Bun 时清除 BUN_OPTIONS / BUN_INSPECT_PRELOAD
    const entryArgv1 = process.env.CLIS_ENTRY_ARGV1 || process.argv[1] || '';
    const isBunCmd = isBunRuntime(command);
    const baseEnv = isBunCmd ? stripUnsafeBunEnv(process.env) : process.env;
    const childEnv =
      isBunCmd || entryArgv1 !== '' || extraEnv
        ? {
            ...baseEnv,
            ...(entryArgv1 !== ''
              ? { CLIS_ENTRY_ARGV1: entryArgv1 }
              : undefined),
            ...extraEnv,
          }
        : process.env;
    const child = spawn(command, args, {
      stdio: 'inherit',
      env: childEnv,
    });
    let settled = false;
    let sigintTimer = null;
    const isWin32 = process.platform === 'win32';
    const clearSigintTimer = () => {
      if (sigintTimer !== null) {
        clearTimeout(sigintTimer);
        sigintTimer = null;
      }
    };
    const forwardSignal = (sig) => {
      if (settled) return;
      try {
        if (child.exitCode === null && child.signalCode === null) {
          child.kill(sig);
        }
      } catch {
        // 子进程已退出或当前平台不支持该信号时忽略, 等待 close 事件统一收口
      }
    };
    // Windows 上 child.kill('SIGINT') 会退化为 TerminateProcess 强杀, 改交由原生控制台 CTRL_C_EVENT;
    // POSIX 前台 TTY 单次 Ctrl+C 时内核已广播 SIGINT 至整个进程组, 延后 100ms 仅在子进程未退出 (如 raw-mode 外部 kill -INT) 时补发
    const onSigInt = () => {
      if (isWin32 || settled) return;
      if (process.stdin.isTTY !== true) {
        forwardSignal('SIGINT');
        return;
      }
      if (sigintTimer !== null) return;
      sigintTimer = setTimeout(() => {
        sigintTimer = null;
        forwardSignal('SIGINT');
      }, 100);
      sigintTimer.unref?.();
    };
    const onSigTerm = () => forwardSignal('SIGTERM');
    const onSigHup = () => forwardSignal('SIGHUP');
    process.on('SIGINT', onSigInt);
    if (!isWin32) {
      process.on('SIGTERM', onSigTerm);
      process.on('SIGHUP', onSigHup);
    }
    const finish = (cb) => {
      if (settled) return;
      settled = true;
      clearSigintTimer();
      process.off('SIGINT', onSigInt);
      if (!isWin32) {
        process.off('SIGTERM', onSigTerm);
        process.off('SIGHUP', onSigHup);
      }
      cb();
      resolveExit();
    };
    child.once('error', (error) => {
      finish(() => {
        const msg = \`${binName}: 启动运行时失败 (\${error.message})\\n\`;
        process.stderr.write(msg);
        process.exit(1);
      });
    });
    child.once('close', (code, signal) => {
      finish(() => {
        if (signal) {
          try {
            process.kill(process.pid, signal);
          } catch {
            process.exit(1);
          }
          return;
        }
        process.exit(code ?? 1);
      });
    });
  });`;
}

function renderEntryResolutionBlock(spec: LauncherSpec): string {
  const { binName, pkgName, pkgDir } = spec;
  if (spec.sourceFallback) {
    return `  const built = join(distDir, CLI_FILE);
  const source = join(root, 'src', 'cli.ts');
  const hasBuilt = existsSync(built);
  const hasSource = existsSync(source);

  if (!hasBuilt && !hasSource) {
    process.stderr.write(
      \`${binName}: 缺少可执行入口 (dist/\${CLI_FILE} 与 src/cli.ts 均不存在)。\\n\` +
        '  处置: 重装本包换一份完好分发 (npm install -g ${pkgName}); 本仓开发态请先执行 bun run build。\\n',
    );
    process.exit(1);
  }

  const problem = hasBuilt ? artifactProblem(distDir) : null;
  if (problem !== null) {
    const advice = hasSource
      ? '用源码入口跑 (bun ${pkgDir}/src/cli.ts 或 node ${pkgDir}/src/cli.ts), 或重新构建 (bun run build)'
      : '重装本包换一份完好分发 (npm install -g ${pkgName}); 重装无效则说明该版本包有缺陷, 需发布者重新构建后再发';
    process.stderr.write(
      \`${binName}: \${problem}, 已拒绝执行该产物 (无法证明它与构建清单同源)。\\n\` +
        \`  处置: \${advice}。\\n\`,
    );
    process.exit(1);
  }

  const entry = hasBuilt ? built : source;`;
  }
  return `  const entry = join(distDir, CLI_FILE);
  if (!existsSync(entry)) {
    process.stderr.write(
      \`${binName}: 缺少产物 (dist/\${CLI_FILE} 不存在), 本入口只认构建产物, 无源码回退。\\n\` +
        '  处置: 重装本包换一份完好分发 (npm install -g ${pkgName}); 本仓开发态请先执行 bun run build。\\n',
    );
    process.exit(1);
  }

  const problem = artifactProblem(distDir);
  if (problem !== null) {
    process.stderr.write(
      \`${binName}: \${problem}, 已拒绝执行该产物 (无法证明它与构建清单同源)。\\n\` +
        '  处置: 重装本包换一份完好分发 (npm install -g ${pkgName}); 重装无效则说明该版本包有缺陷, 需发布者重新构建后再发。\\n',
    );
    process.exit(1);
  }`;
}

function renderMain(spec: LauncherSpec): string {
  const { binName } = spec;
  return `/** 启动器主流程: 入口定位与产物自证 -> 运行时分流 (隔离 Bun / 合格 Node / 旧 Node 探 PATH) -> 执行真实入口 */
const main = async () => {
  const root = dirname(dirname(fileURLToPath(import.meta.url)));
  const distDir = join(root, 'dist');
${renderEntryResolutionBlock(spec)}
  const isolatedBunfig = join(root, 'bin', 'bunfig.toml');
  const ensureIsolatedBunfig = () => {
    if (existsSync(isolatedBunfig)) return;
    process.stderr.write(
      '${binName}: 缺少启动器隔离配置 (bin/bunfig.toml), 为防工作目录 bunfig.toml 劫持已拒绝执行。\\n',
    );
    process.exit(1);
  };

  const bunArgs = (extra) => (extra[0] === '--' ? ['--', ...extra] : extra);

  // 当前已是 Bun: 隔离态且无残留 Bun 劫持变量直接同进程 import, 否则用 process.execPath 重派隔离态 Bun (不扫 PATH)
  if (typeof process.versions.bun === 'string') {
    ensureIsolatedBunfig();
    const hasUnsafeBunEnv = Object.keys(process.env).some((k) =>
      UNSAFE_BUN_ENV_RE.test(k),
    );
    if (process.env.CLIS_BUN_ISOLATED === '1' && !hasUnsafeBunEnv) {
      await import(pathToFileURL(entry).href);
      return;
    }
    await runChild(
      process.execPath,
      [
        \`--config=\${isolatedBunfig}\`,
        '--no-env-file',
        entry,
        ...bunArgs(process.argv.slice(2)),
      ],
      { CLIS_BUN_ISOLATED: '1' },
    );
    return;
  }

  const isCurrentNodeSupported = isSupportedNodeVersion(process.versions.node);

  // 当前进程已是合格 Node 时仅探 Bun: 命中切 Bun, 未命中直接同进程 import (零额外派生)
  const runtime = pickRuntime(
    isCurrentNodeSupported ? { names: ['bun'] } : undefined,
  );
  if (runtime !== null && isBunRuntime(runtime)) {
    ensureIsolatedBunfig();
    await runChild(
      runtime,
      [
        \`--config=\${isolatedBunfig}\`,
        '--no-env-file',
        entry,
        ...bunArgs(process.argv.slice(2)),
      ],
      { CLIS_BUN_ISOLATED: '1' },
    );
    return;
  }

  if (isCurrentNodeSupported) {
    await import(pathToFileURL(entry).href);
    return;
  }

  if (runtime !== null) {
    await runChild(runtime, [entry, ...process.argv.slice(2)]);
    return;
  }

  process.stderr.write(
    \`${binName}: 未找到可用的 bun 或 node (>= \${MIN_NODE_MAJOR}.\${MIN_NODE_MINOR}.0; 当前 node 为 \${process.versions.node ?? '未知'})\\n\`,
  );
  process.exit(1);
};

if (isEntry()) {
  await main();
}
`;
}

/** 从唯一单源模板渲染 `bin/<binName>.mjs` */
export function renderNodeMjsLauncher(spec: LauncherSpec): string {
  return [
    renderPreamble(spec),
    renderRuntimeResolvers(),
    renderArtifactAndEntry(spec),
    renderMain(spec),
  ].join('\n\n');
}

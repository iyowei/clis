import { type ChildProcess, spawn } from 'node:child_process';
import { createReadStream, existsSync, readFileSync, rmSync } from 'node:fs';
import {
  chmod,
  copyFile,
  link,
  mkdtemp,
  readdir,
  rm,
  stat,
  statfs,
  writeFile,
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { Writable } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { fileURLToPath } from 'node:url';
import { createGunzip } from 'node:zlib';

/**
 * 工具脚本共用函数。全部配置来自环境变量 (由 compose 注入),
 * 语言解析按 CODD_LANG 环境变量 > CODD_LOCALE (环境变量或 .env) > zh 回退。
 */

export type ScriptLocale = 'zh' | 'en';

const parseLocaleTag = (raw: string | undefined): ScriptLocale | null => {
  if (!raw) return null;
  const v = raw.trim().toLowerCase();
  if (!v) return null;
  if (v === 'en' || v.startsWith('en-') || v.startsWith('en_')) return 'en';
  if (v === 'zh' || v.startsWith('zh-') || v.startsWith('zh_')) return 'zh';
  return null;
};

const readDotEnvLocale = (): ScriptLocale | null => {
  const scriptDir = dirname(fileURLToPath(import.meta.url));
  const candidates = [join(process.cwd(), '.env'), join(scriptDir, '.env')];
  for (const p of candidates) {
    try {
      if (!existsSync(p)) continue;
      const m = /^CODD_LOCALE\s*=\s*(.+)$/m.exec(readFileSync(p, 'utf8'));
      const parsed = parseLocaleTag(m?.[1]?.replace(/^['"]|['"]$/g, ''));
      if (parsed) return parsed;
    } catch {
      // 忽略不可读 .env
    }
  }
  return null;
};

export const resolveLocale = (): ScriptLocale =>
  parseLocaleTag(process.env.CODD_LANG) ??
  parseLocaleTag(process.env.CODD_LOCALE) ??
  readDotEnvLocale() ??
  'zh';

export const t = (zh: string, en: string): string =>
  resolveLocale() === 'en' ? en : zh;

export type AppDbSpec = {
  db: string;
  user: string;
  password: string;
};

const RESERVED_DBS = new Set(['admin', 'local', 'config']);
const BACKUP_NAME_RE = /^mongo-([A-Za-z0-9_-]+)-\d{8}_\d{6}\.archive\.gz$/;

export const log = (...args: unknown[]): void => {
  const ts = new Date().toLocaleString('sv-SE', {
    timeZone: process.env.TZ || 'Asia/Shanghai',
  });
  console.log(ts, ...args);
};

export class FatalError extends Error {}

export const need = (name: string): string => {
  const v = process.env[name];
  if (!v) {
    throw new FatalError(
      t(
        `缺少环境变量 ${name}`,
        `Missing required environment variable: ${name}`,
      ),
    );
  }
  return v;
};

export const validateAlnumSecret = (v: string, label: string): string => {
  if (!/^[A-Za-z0-9]+$/.test(v) || v === 'CHANGE_ME') {
    throw new FatalError(
      t(
        `${label} 只允许字母和数字, 且不能是模板值 CHANGE_ME`,
        `${label} must be alphanumeric and cannot be placeholder CHANGE_ME`,
      ),
    );
  }
  return v;
};

/** 凭据会拼进连接串, 限定字母数字, 避免需要转义而拼错 */
export const needAlnum = (name: string): string =>
  validateAlnumSecret(need(name), name);

export const validateDbName = (v: string, label: string): string => {
  if (!v || v.length > 63 || !/^[A-Za-z0-9_-]+$/.test(v)) {
    throw new FatalError(
      t(
        `${label} 只允许字母, 数字, 下划线, 连字符, 且长度须为 1-63`,
        `${label} must be 1-63 chars containing only letters, digits, '_', or '-'`,
      ),
    );
  }
  if (RESERVED_DBS.has(v)) {
    throw new FatalError(
      t(
        `${label} 不能使用保留系统库名 ${v}`,
        `${label} cannot use reserved system database name: ${v}`,
      ),
    );
  }
  return v;
};

export const needDbName = (name: string): string =>
  validateDbName(need(name), name);

/** 解析可选附加业务库 MONGO_EXTRA_APPS (格式: db:user:password, 逗号分隔) */
export const parseExtraApps = (
  raw: string | undefined,
  primaryDb: string,
): AppDbSpec[] => {
  if (!raw || !raw.trim()) return [];
  const seen = new Set([primaryDb]);
  const specs: AppDbSpec[] = [];

  let entryIdx = 0;
  for (const entry of raw.split(',')) {
    const trimmed = entry.trim();
    if (!trimmed) continue;
    entryIdx += 1;
    const parts = trimmed.split(':');
    if (parts.length !== 3) {
      throw new FatalError(
        t(
          `MONGO_EXTRA_APPS 第 ${entryIdx} 项格式必须为 库名:用户名:密码 (且均不含冒号)`,
          `MONGO_EXTRA_APPS entry #${entryIdx} must use format db:user:password (no extra colons)`,
        ),
      );
    }
    const [rawDb, rawUser, rawPwd] = parts as [string, string, string];
    const db = validateDbName(
      rawDb,
      t(
        `MONGO_EXTRA_APPS 第 ${entryIdx} 项库名`,
        `MONGO_EXTRA_APPS entry #${entryIdx} database`,
      ),
    );
    if (seen.has(db)) {
      throw new FatalError(
        t(
          `MONGO_EXTRA_APPS 存在重复业务库名: ${db}`,
          `Duplicate database name in MONGO_EXTRA_APPS: ${db}`,
        ),
      );
    }
    seen.add(db);
    const user = validateAlnumSecret(
      rawUser,
      t(`MONGO_EXTRA_APPS 用户名(${db})`, `MONGO_EXTRA_APPS username (${db})`),
    );
    const password = validateAlnumSecret(
      rawPwd,
      t(`MONGO_EXTRA_APPS 密码(${db})`, `MONGO_EXTRA_APPS password (${db})`),
    );
    specs.push({ db, user, password });
  }
  return specs;
};

/** 返回主库与附加库的全部业务库定义, 供初始化与全库备份/演练共用 */
export const getConfiguredApps = (): AppDbSpec[] => {
  const primary: AppDbSpec = {
    db: needDbName('MONGO_APP_DATABASE'),
    user: needAlnum('MONGO_APP_USER'),
    password: needAlnum('MONGO_APP_PASSWORD'),
  };
  return [primary, ...parseExtraApps(process.env.MONGO_EXTRA_APPS, primary.db)];
};

export const intEnv = (name: string, fallback: number, min = 1): number => {
  const raw = process.env[name];
  if (raw === undefined || raw === '') return fallback;
  const n = Number(raw);
  if (!Number.isInteger(n) || n < min) {
    throw new FatalError(
      min === 0
        ? t(
            `${name} 必须是非负整数 (>= 0), 当前为 ${raw}`,
            `${name} must be a non-negative integer (>= 0), got ${raw}`,
          )
        : t(
            `${name} 必须是 >= ${min} 的整数, 当前为 ${raw}`,
            `${name} must be an integer >= ${min}, got ${raw}`,
          ),
    );
  }
  return n;
};

const SAFE_HOST_OR_RS_RE = /^[A-Za-z0-9._-]+$/;

export const mongoTarget = () => {
  const host = (process.env.MONGO_HOST || 'mongo').trim() || 'mongo';
  if (!SAFE_HOST_OR_RS_RE.test(host)) {
    throw new FatalError(
      t(
        `MONGO_HOST 格式不合法 (仅允许字母/数字/._-): ${host}`,
        `Invalid MONGO_HOST format (only letters, digits, '.', '_', '-' allowed): ${host}`,
      ),
    );
  }
  const portRaw = (process.env.MONGO_PORT || '27117').trim() || '27117';
  const portNum = Number(portRaw);
  if (
    !/^\d{1,5}$/.test(portRaw) ||
    !Number.isInteger(portNum) ||
    portNum < 1 ||
    portNum > 65535
  ) {
    throw new FatalError(
      t(
        `MONGO_PORT 必须是 1~65535 的整数, 当前为 ${portRaw}`,
        `MONGO_PORT must be an integer between 1 and 65535, got ${portRaw}`,
      ),
    );
  }
  return { host, port: String(portNum) };
};

/** 解析多节点副本集成员列表 (RS_MEMBERS=host1:port,host2:port,...) */
export const parseRsMembersList = (raw = process.env.RS_MEMBERS): string[] => {
  if (!raw || !raw.trim()) return [];
  const list: string[] = [];
  for (const item of raw.split(',')) {
    const trimmed = item.trim();
    if (!trimmed) continue;
    if (!/^[A-Za-z0-9._-]+:\d{1,5}$/.test(trimmed)) {
      throw new FatalError(
        t(
          `RS_MEMBERS 条目格式不合法 (须为 主机:端口): ${trimmed}`,
          `Invalid RS_MEMBERS entry (expected host:port): ${trimmed}`,
        ),
      );
    }
    list.push(trimmed);
  }
  return list;
};

/**
 * 构建线上 MongoDB 连接 URI:
 * - 多节点副本集 (RS_MEMBERS >= 2): 走标准 replicaSet 拓扑发现 (不加 directConnection=true),
 *   确保 secondaryPreferred 真正命中从节点热备, 且切主后 restore 自动路由至新主节点;
 * - 单节点副本集: 走 directConnection=true 直连当前容器, 避免容器别名解析歧义。
 */
export const buildMongoUri = (
  user: string,
  password: string,
  readPreference?: 'primaryPreferred' | 'secondaryPreferred',
): string => {
  const members = parseRsMembersList();
  const rp = readPreference ? `&readPreference=${readPreference}` : '';
  if (members.length >= 2) {
    const rsName = (process.env.RS_NAME || 'rs0').trim() || 'rs0';
    if (!SAFE_HOST_OR_RS_RE.test(rsName)) {
      throw new FatalError(
        t(
          `RS_NAME 格式不合法 (仅允许字母/数字/._-): ${rsName}`,
          `Invalid RS_NAME format (only letters, digits, '.', '_', '-' allowed): ${rsName}`,
        ),
      );
    }
    return `mongodb://${user}:${password}@${members.join(',')}/?authSource=admin&replicaSet=${rsName}${rp}`;
  }
  const { host, port } = mongoTarget();
  return `mongodb://${user}:${password}@${host}:${port}/?authSource=admin&directConnection=true${rp}`;
};

/**
 * 生成 mongodump / mongorestore 的 --config 文件内容。
 * 凭据只出现在容器内的临时文件里, 不出现在进程参数和镜像元数据中。
 */
export const toolConfigYaml = (
  user: string,
  password: string,
  readPreference?: 'primaryPreferred' | 'secondaryPreferred',
): string => `uri: ${buildMongoUri(user, password, readPreference)}\n`;

const activeChildren = new Set<ChildProcess>();

/** 向当前存活子进程发送 SIGTERM (信号中断清理期间调用, 防止孤儿子进程遗留) */
export const terminateActiveChildren = (): void => {
  for (const child of activeChildren) {
    try {
      if (child.exitCode === null && child.signalCode === null) {
        child.kill('SIGTERM');
      }
    } catch {
      // 进程已退出时忽略
    }
  }
  activeChildren.clear();
};

type SignalCleanupHook = () => void | Promise<void>;
const signalCleanupStack: SignalCleanupHook[] = [];
let signalHandlersInstalled = false;
let exitingOnSignal = false;

const terminateAndWaitActiveChildren = async (
  maxWaitMs = 250,
): Promise<void> => {
  const pending = [...activeChildren].filter(
    (child) => child.exitCode === null && child.signalCode === null,
  );
  terminateActiveChildren();
  if (pending.length === 0) return;
  await Promise.race([
    Promise.all(
      pending.map(
        (child) =>
          new Promise<void>((resolve) => {
            if (child.exitCode !== null || child.signalCode !== null) {
              resolve();
              return;
            }
            child.once('exit', () => resolve());
          }),
      ),
    ),
    new Promise<void>((resolve) => setTimeout(resolve, maxWaitMs)),
  ]);
  for (const child of pending) {
    if (child.exitCode === null && child.signalCode === null) {
      try {
        child.kill('SIGKILL');
      } catch {
        // 进程已退出时忽略
      }
    }
  }
};

const runSignalCleanupsAndExit = async (code: number): Promise<void> => {
  if (exitingOnSignal) return;
  exitingOnSignal = true;
  // 先锁定当前全部 LIFO 清理钩子, 避免等待子进程退出期间业务 finally 同步抽空栈
  const hooks = signalCleanupStack.splice(0).reverse();
  await terminateAndWaitActiveChildren(250);
  // 合并等待子进程期间极窄窗口内新登记的后置钩子 (仍按 LIFO 优先执行)
  const lateHooks = signalCleanupStack.splice(0).reverse();
  for (const hook of [...lateHooks, ...hooks]) {
    try {
      await Promise.race([
        Promise.resolve(hook()),
        new Promise<void>((resolve) => setTimeout(resolve, 400)),
      ]);
    } catch {
      // 单个清理失败不阻断其余 LIFO 清理钩子
    }
  }
  process.exit(code);
};

const onGlobalSigInt = (): void => {
  void runSignalCleanupsAndExit(130);
};
const onGlobalSigTerm = (): void => {
  void runSignalCleanupsAndExit(143);
};

const syncSignalHandlers = (): void => {
  if (signalCleanupStack.length > 0 && !signalHandlersInstalled) {
    signalHandlersInstalled = true;
    process.on('SIGINT', onGlobalSigInt);
    process.on('SIGTERM', onGlobalSigTerm);
  } else if (signalCleanupStack.length === 0 && signalHandlersInstalled) {
    signalHandlersInstalled = false;
    process.off('SIGINT', onGlobalSigInt);
    process.off('SIGTERM', onGlobalSigTerm);
  }
};

/**
 * 注册进程信号清理钩子 (按 LIFO 逆序执行, 支持嵌套与异步短等待), 返回幂等注销函数。
 * 统一托管 SIGINT(130) / SIGTERM(143), 避免多处各自 `process.exit` 跳过内层清理或遗留 `.partial` / 明文凭据。
 */
export const registerSignalCleanup = (
  hook: SignalCleanupHook,
): (() => void) => {
  signalCleanupStack.push(hook);
  syncSignalHandlers();
  let removed = false;
  return () => {
    if (removed || exitingOnSignal) return;
    removed = true;
    const idx = signalCleanupStack.lastIndexOf(hook);
    if (idx !== -1) signalCleanupStack.splice(idx, 1);
    syncSignalHandlers();
  };
};

/**
 * 在每次调用独享的 0700 临时目录下写入 0600 凭据配置文件并在结束或收到中断信号时彻底删除,
 * 避免手动与定时备份/恢复并发运行共用固定 /tmp/*.yml 时互相覆盖或异常中断后遗留明文凭据。
 */
export const withTempToolConfig = async <T>(
  prefix: string,
  yamlContent: string,
  fn: (confFile: string) => Promise<T>,
): Promise<T> => {
  if (exitingOnSignal) return await new Promise<never>(() => {});
  const dir = await mkdtemp(join(tmpdir(), `${prefix}-${process.pid}-`));
  const unregisterCleanup = registerSignalCleanup(() => {
    rmSync(dir, { recursive: true, force: true });
  });
  try {
    await chmod(dir, 0o700);
    const confFile = join(dir, 'tool.yml');
    await writeFile(confFile, yamlContent, { mode: 0o600 });
    return await fn(confFile);
  } finally {
    unregisterCleanup();
    await rm(dir, { recursive: true, force: true }).catch(() => undefined);
  }
};

/** 运行子进程, stdout 和 stderr 直通, 非零退出码时抛错 */
export const run = (cmd: string, args: string[]): Promise<void> =>
  new Promise((resolve, reject) => {
    if (exitingOnSignal) return;
    const child = spawn(cmd, args, { stdio: 'inherit' });
    activeChildren.add(child);
    const detach = (): void => {
      activeChildren.delete(child);
    };
    child.on('error', (err) => {
      detach();
      if (exitingOnSignal) return;
      reject(err);
    });
    child.on('close', (code) => {
      detach();
      if (exitingOnSignal) return;
      if (code === 0) {
        resolve();
        return;
      }
      reject(
        new FatalError(
          t(`${cmd} 退出码 ${code}`, `${cmd} exited with code ${code}`),
        ),
      );
    });
  });

/** 统一的入口包装: 出错时打印原因并以非零退出码结束 (信号收尾期间让权给 LIFO 清理栈) */
export const main = (fn: () => Promise<void>): void => {
  fn().catch((err: unknown) => {
    if (exitingOnSignal) return;
    const msg = err instanceof Error ? err.message : String(err);
    log(t(`错误: ${msg}`, `Error: ${msg}`));
    process.exit(1);
  });
};

export const BACKUP_DIR = '/backup';

/** 从规范归档文件名里还原业务库名, 不合法则返回 null */
export const parseBackupDb = (name: string): string | null => {
  const m = BACKUP_NAME_RE.exec(name);
  return m && m[1] ? m[1] : null;
};

export const isBackupName = (name: string): boolean =>
  parseBackupDb(name) !== null;

const isRegularFile = async (filePath: string): Promise<boolean> => {
  try {
    return (await stat(filePath)).isFile();
  } catch {
    return false;
  }
};

/**
 * 安全解析备份归档路径 (白名单仅放行根目录与 weekly/ 子目录, 严禁路径穿越):
 * - 显式传入 weekly/<文件名>: 直接定位 <backupDir>/weekly/<文件名>;
 * - 仅传入纯 <文件名>: 优先查找根目录, 若根目录无则自动回退查找 weekly/;
 * - 拒绝绝对路径、..、多层目录与非法文件名。
 */
export const resolveBackupArchivePath = async (
  rawArg: string,
  backupDir = BACKUP_DIR,
): Promise<{ file: string; relPath: string; db: string }> => {
  const normalized = rawArg.trim().replaceAll('\\', '/').replace(/^\.\//, '');
  if (!normalized || normalized.startsWith('/') || normalized.includes('\0')) {
    throw new FatalError(
      t(`非法的备份文件路径: ${rawArg}`, `Invalid backup file path: ${rawArg}`),
    );
  }
  const parts = normalized.split('/');
  let scope: 'auto' | 'weekly' = 'auto';
  let name: string;
  if (parts.length === 1) {
    name = parts[0]!;
  } else if (parts.length === 2 && parts[0] === 'weekly') {
    scope = 'weekly';
    name = parts[1]!;
  } else {
    throw new FatalError(
      t(
        `只允许指定备份根目录文件名或 weekly/<文件名>, 拒绝路径: ${rawArg}`,
        `Only root backup filenames or weekly/<filename> are allowed; rejected: ${rawArg}`,
      ),
    );
  }
  const parsedDb = parseBackupDb(name);
  if (!parsedDb) {
    throw new FatalError(
      t(
        `不是合法的备份文件名: ${name}`,
        `Invalid backup archive filename: ${name}`,
      ),
    );
  }
  const db = validateDbName(parsedDb, t('归档库名', 'archive database name'));

  if (scope === 'weekly') {
    const weeklyFile = join(backupDir, 'weekly', name);
    if (await isRegularFile(weeklyFile)) {
      return { file: weeklyFile, relPath: `weekly/${name}`, db };
    }
    throw new FatalError(
      t(
        `找不到周备份文件 ${weeklyFile}`,
        `Weekly backup file not found: ${weeklyFile}`,
      ),
    );
  }

  const rootFile = join(backupDir, name);
  if (await isRegularFile(rootFile)) {
    return { file: rootFile, relPath: name, db };
  }
  const fallbackWeekly = join(backupDir, 'weekly', name);
  if (await isRegularFile(fallbackWeekly)) {
    return { file: fallbackWeekly, relPath: `weekly/${name}`, db };
  }
  throw new FatalError(
    t(
      `找不到备份文件 ${rootFile} (在 weekly/ 下也未找到同名归档)`,
      `Backup file not found: ${rootFile} (also not found under weekly/)`,
    ),
  );
};

/** 按修改时间从新到旧列出目录下的备份文件 (可选按业务库名过滤) */
export const listBackups = async (
  dir: string,
  db?: string,
): Promise<string[]> => {
  const names = (await readdir(dir)).filter((n) => {
    const parsedDb = parseBackupDb(n);
    if (!parsedDb) return false;
    return db ? parsedDb === db : true;
  });
  const withTime = await Promise.all(
    names.map(async (n) => ({ n, t: (await stat(join(dir, n))).mtimeMs })),
  );
  return withTime.sort((a, b) => b.t - a.t).map((x) => x.n);
};

/** 校验 gzip 流可完整解压, 不把内容落盘 */
export const verifyGzip = async (file: string): Promise<void> => {
  const sink = new Writable({
    write(_chunk, _enc, cb) {
      cb();
    },
  });
  await pipeline(createReadStream(file), createGunzip(), sink);
};

/** 构造演练沙箱临时库名, 严格控制在 MongoDB 63 字节上限以内 */
export const buildDrillDbName = (
  targetDb: string,
  nowMs = Date.now(),
): string => {
  const tsTag = nowMs.toString(36);
  const prefix = 'd_';
  const maxDbPart = Math.max(1, 63 - prefix.length - 1 - tsTag.length);
  return `${prefix}${targetDb.slice(0, maxDbPart)}_${tsTag}`;
};

/** 用于文件名的时间戳, 形如 20261118_114500, 按 TZ 取本地时间 */
export const stamp = (d = new Date()): string =>
  d
    .toLocaleString('sv-SE', { timeZone: process.env.TZ || 'Asia/Shanghai' })
    .replace(/[-:]/g, '')
    .replace(' ', '_');

/** 按 TZ 判断今天是否周日 */
export const isSunday = (d = new Date()): boolean =>
  d.toLocaleString('en-US', {
    timeZone: process.env.TZ || 'Asia/Shanghai',
    weekday: 'short',
  }) === 'Sun';

const STALE_PARTIAL_RE =
  /^mongo-[A-Za-z0-9_-]+-\d{8}_\d{6}\.archive\.gz\.partial$/;

/** 格式化字节数为人类可读单位 (B / KiB / MiB / GiB) */
export const formatBytes = (bytes: number): string => {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
};

/** 清理超过 maxAgeMs 未修改的异常中断残留 .partial 半成品归档 (默认 6 小时) */
export const cleanStalePartials = async (
  dir: string,
  maxAgeMs = 6 * 3600 * 1000,
  nowMs = Date.now(),
): Promise<string[]> => {
  let names: string[];
  try {
    names = await readdir(dir);
  } catch {
    return [];
  }
  const removed: string[] = [];
  for (const name of names) {
    if (!STALE_PARTIAL_RE.test(name)) continue;
    const full = join(dir, name);
    try {
      const st = await stat(full);
      if (nowMs - st.mtimeMs >= maxAgeMs) {
        await rm(full, { force: true });
        removed.push(name);
      }
    } catch {
      // 文件已被并发清理时跳过
    }
  }
  return removed;
};

export interface FsStatLike {
  bavail: number | bigint;
  bsize: number | bigint;
  frsize?: number | bigint;
}

/** 校验备份目标挂载点可用空间是否满足安全底线 + 预估新增归档体积; minFreeMb<=0 时跳过 */
export const assertEnoughDiskSpace = async (opts: {
  dir: string;
  minFreeMb: number;
  estimatedNewBytes?: number;
  readFs?: (path: string) => Promise<FsStatLike>;
}): Promise<number> => {
  const { dir, minFreeMb, estimatedNewBytes = 0, readFs = statfs } = opts;
  if (minFreeMb <= 0) return -1;
  const info = await readFs(dir);
  const frsize = Number(info.frsize ?? 0);
  const unit = frsize > 0 ? frsize : Number(info.bsize);
  const availBytes = Number(info.bavail) * unit;
  const minFreeBytes = minFreeMb * 1024 * 1024;
  const estBytes = Math.max(0, Math.ceil(estimatedNewBytes));
  const requiredBytes = minFreeBytes + estBytes;
  if (availBytes < requiredBytes) {
    throw new FatalError(
      t(
        `备份目录 ${dir} 可用磁盘空间不足: 当前剩余 ${formatBytes(availBytes)}, 低于安全下限 ${formatBytes(requiredBytes)} (底线 ${minFreeMb} MiB + 预估新增 ${formatBytes(estBytes)}), 已中止本次备份以防写满磁盘并保留既有历史备份`,
        `Insufficient free disk space in backup directory ${dir}: ${formatBytes(availBytes)} available, below required ${formatBytes(requiredBytes)} (floor ${minFreeMb} MiB + estimated ${formatBytes(estBytes)}); aborted to protect disk and preserve existing backups`,
      ),
    );
  }
  return availBytes;
};

/** 周日归档优先创建硬链接零复制复用物理块; 不支持硬链接的文件系统自动降级拷贝 */
export const linkOrCopyFile = async (
  src: string,
  dst: string,
  linkFn: (existingPath: string, newPath: string) => Promise<void> = link,
  copyFn: (source: string, dest: string) => Promise<void> = copyFile,
): Promise<'link' | 'copy'> => {
  try {
    await linkFn(src, dst);
    return 'link';
  } catch {
    await copyFn(src, dst);
    return 'copy';
  }
};

interface BackupEntry {
  fullPath: string;
  relPath: string;
  db: string;
  isWeekly: boolean;
  size: number;
  mtimeMs: number;
  inodeKey: string;
}

const collectBackupEntries = async (
  dir: string,
  isWeekly: boolean,
): Promise<BackupEntry[]> => {
  let names: string[];
  try {
    names = await readdir(dir);
  } catch {
    return [];
  }
  const out: BackupEntry[] = [];
  for (const name of names) {
    const db = parseBackupDb(name);
    if (!db) continue;
    const fullPath = join(dir, name);
    try {
      const st = await stat(fullPath);
      const inodeKey = st.ino > 0 ? `${st.dev}:${st.ino}` : fullPath;
      out.push({
        fullPath,
        relPath: isWeekly ? `weekly/${name}` : name,
        db,
        isWeekly,
        size: st.size,
        mtimeMs: st.mtimeMs,
        inodeKey,
      });
    } catch {
      // 忽略已移除条目
    }
  }
  return out;
};

const pickProtectedEntries = (entries: BackupEntry[]): Set<string> => {
  const latestDaily = new Map<string, BackupEntry>();
  const latestAny = new Map<string, BackupEntry>();
  for (const e of entries) {
    const prevAny = latestAny.get(e.db);
    if (!prevAny || e.mtimeMs > prevAny.mtimeMs) latestAny.set(e.db, e);
    if (!e.isWeekly) {
      const prevDaily = latestDaily.get(e.db);
      if (!prevDaily || e.mtimeMs > prevDaily.mtimeMs) latestDaily.set(e.db, e);
    }
  }
  const protectedPaths = new Set<string>();
  for (const [db, anyEntry] of latestAny) {
    protectedPaths.add((latestDaily.get(db) ?? anyEntry).fullPath);
  }
  return protectedPaths;
};

/**
 * 总物理容量硬上限裁剪 (inode 去重计算, 防硬链接重复计费):
 * 超过 maxTotalMb 时按修改时间从最旧起淘汰旧归档, 死守每个业务库至少保留最新 1 份备份。
 */
export const pruneByTotalBudget = async (opts: {
  rootDir: string;
  weeklyDir: string;
  maxTotalMb: number;
  onDelete?: (relPath: string, size: number) => void;
}): Promise<{ deleted: string[]; totalBytes: number; overBudget: boolean }> => {
  const { rootDir, weeklyDir, maxTotalMb, onDelete } = opts;
  const entries = [
    ...(await collectBackupEntries(rootDir, false)),
    ...(await collectBackupEntries(weeklyDir, true)),
  ];
  const inodeRefCount = new Map<string, number>();
  const inodeSize = new Map<string, number>();
  for (const e of entries) {
    inodeRefCount.set(e.inodeKey, (inodeRefCount.get(e.inodeKey) ?? 0) + 1);
    if (!inodeSize.has(e.inodeKey)) inodeSize.set(e.inodeKey, e.size);
  }
  let totalBytes = 0;
  for (const sz of inodeSize.values()) totalBytes += sz;
  if (maxTotalMb <= 0) {
    return { deleted: [], totalBytes, overBudget: false };
  }
  const maxBytes = maxTotalMb * 1024 * 1024;
  if (totalBytes <= maxBytes) {
    return { deleted: [], totalBytes, overBudget: false };
  }

  const protectedPaths = pickProtectedEntries(entries);
  const protectedInodes = new Set<string>();
  for (const e of entries) {
    if (protectedPaths.has(e.fullPath)) protectedInodes.add(e.inodeKey);
  }

  const candidates = entries
    .filter(
      (e) =>
        !protectedPaths.has(e.fullPath) && !protectedInodes.has(e.inodeKey),
    )
    .sort((a, b) => {
      if (a.mtimeMs !== b.mtimeMs) return a.mtimeMs - b.mtimeMs;
      return a.isWeekly === b.isWeekly ? 0 : a.isWeekly ? -1 : 1;
    });

  const deleted: string[] = [];
  for (const e of candidates) {
    if (totalBytes <= maxBytes) break;
    await rm(e.fullPath, { force: true });
    deleted.push(e.relPath);
    onDelete?.(e.relPath, e.size);
    const nextRef = (inodeRefCount.get(e.inodeKey) ?? 1) - 1;
    inodeRefCount.set(e.inodeKey, nextRef);
    if (nextRef <= 0) totalBytes -= e.size;
  }

  return { deleted, totalBytes, overBudget: totalBytes > maxBytes };
};

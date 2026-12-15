/**
 * `@iyowei/redd` 核心数据契约与配置异常定义 (`ConfigError`)。
 * 供本包校验、公式推导、ACL 渲染、状态机与 Podman/K8s 渲染器共用, 同时对外导出给 `@iyowei/redd-cli`。
 * 关键约束: 清单中的 `fingerprint` 与 `overrides` 禁止手写 (前者由无敏伴生锁锁存, 后者由硬件公式推导);
 * 公开类型均在本模块独立声明结构兼容接口, 绝不向公开发行 `.d.ts` 泄漏仓内私有共享库名。
 */
import type { ComputedSizing, HardwareSpec } from './formulas.ts';
import type { ReddLocale } from './locale.ts';

export type DeployMode = 'single' | 'sentinel' | 'k8s-single' | 'k8s-sentinel';
export type PersistenceMode = 'memory-only' | 'rdb' | 'aof' | 'hybrid';
export type MaxmemoryPolicy =
  | 'allkeys-lru'
  | 'allkeys-lfu'
  | 'volatile-lru'
  | 'volatile-lfu'
  | 'allkeys-random'
  | 'volatile-random'
  | 'volatile-ttl'
  | 'noeviction';
export type NodeOs = 'linux' | 'macos' | 'windows';
export type NetworkMode = 'bridge' | 'host';
export type RotateMode = 'none' | 'apps' | 'all';

/** 业务应用 Redis 8 ACL 账号配置 */
export interface AppInput {
  /** 业务角色逻辑名 (用于凭证索引与状态键, 不可与系统保留账号同名) */
  name: string;
  /** Redis 8 ACL 用户名 */
  user: string;
  /** 可选显式字母数字密码 (缺省首次生成 24 位 hex 并仅写入首次 `.env.secrets` 与一次性终端卡片, 绝不落盘伴生锁) */
  password?: string;
  /** 可选键与 Pub/Sub 频道命名空间前缀 (如 `shop:` 同时约束键 `~shop:*` 与频道 `&shop:*`; 省略或空串等价不限前缀 `~*` / `&*`, 尾部 `*` 自动去重) */
  keyPrefix?: string;
  /** 可选只读角色开关 (true 仅授予 `+@read` 类权限, 禁用写与危险命令) */
  readOnly?: boolean;
  /** 可选跨应用只读 Pub/Sub 订阅频道白名单 (如 `["users:auth:revoked"]`, 严格精确频道名禁止通配符, 经 Redis 8 ACL 选择器 `(+subscribe +unsubscribe &<channel>)` 仅授只读订阅且禁止跨命名空间 PUBLISH) */
  subscribeChannels?: string[];
}

/** Podman 目标节点配置 (`single` 需 1 个节点, `sentinel` 需 3 个节点) */
export interface NodeInput {
  /** 节点逻辑名 (缺省 `single` 取 `'main'`, `sentinel` 依次取 `'node1'`..`'node3'`, 清单内须唯一) */
  name?: string;
  /** 节点操作系统 (`'linux'`、`'macos'` 或 `'windows'`; `'macos'` 与 `'windows'` 不支持 `networkMode: 'host'`) */
  os: NodeOs;
  /** 容器宿主机端口绑定 IPv4 (`single` 缺省 `'127.0.0.1'`, `sentinel` 必填私网/WireGuard IP 且禁止 `127.0.0.1`/`0.0.0.0`) */
  bindIp?: string;
  /** 节点对外通告与复制连接地址 (`single` 缺省 `'127.0.0.1'`, `sentinel` 缺省回退 `bindIp`) */
  host?: string;
  /** 可选 SSH 目标地址或命令串 (用于生成上传与 `rsync` 指引, 由 `parseSshInput` 校验) */
  sshTarget?: string;
  /** 目标节点备份根目录绝对路径 (POSIX 以 `/` 开头, Windows 以盘符如 `C:\...` / `C:/...` 开头; 生成时自动隔离拼接实例指纹子目录) */
  backupDir: string;
  /** 可选目标节点部署栈根目录绝对路径 (缺省按 `backupDir` 推导家目录下的 `srv/stacks/<dirName>`) */
  stackDir?: string;
  /** 可选 Podman / Docker 可执行命令名或绝对路径 (缺省 `'podman'`, Windows 脚本在未装 `podman` 时可自动回退 `docker`) */
  podmanBin?: string;
}

/** 部署清单 (`redis.json` / `redis-<name>.json`): 描述拓扑模式、硬件规格、持久化策略、业务 ACL 账号及节点/K8s 目标参数 */
export interface DeployManifest {
  /** 可选 JSON Schema 路径或 URI (供编辑器补全与校验) */
  $schema?: string;
  /** 部署拓扑模式 (`'single'` / `'sentinel'` / `'k8s-single'` / `'k8s-sentinel'`) */
  mode: DeployMode;
  /** 实例逻辑名 (1-32 位 DNS-1123 标签, 与 `mode` 共同构成 `deployId`) */
  name: string;
  /** 资源与目录命名前缀 (1-32 位 DNS-1123 标签, 缺省 `'redis'`) */
  stackPrefix?: string;
  /** 节点硬件规格 (缺省回退 1C/2G/20G `cache` 起步基线并记告警) */
  hardware?: HardwareSpec;
  /** 持久化模式 (缺省 `'memory-only'`) */
  persistence?: PersistenceMode;
  /** 可选显式内存淘汰策略 (缺省由公式引擎按持久化模式与负载类型推导) */
  maxmemoryPolicy?: MaxmemoryPolicy;
  /** Redis 逻辑数据库数量 (范围 1-128, 缺省 `16`) */
  databases?: number;
  /** 容器镜像仓库名 (缺省 `'redis'`) */
  imageName?: string;
  /** 容器镜像标签或 `@sha256:` 摘要 (缺省 `'8.12.1'`) */
  imageTag?: string;
  /** 容器时区标识 (缺省 `'Asia/Shanghai'`) */
  tz?: string;
  /** Redis 服务端口 (范围 1024-65535, 缺省 `6479`) */
  port?: number;
  /** Podman 宿主机映射端口 (缺省等于 `port`; `sentinel` 或 `networkMode: 'host'` 时须与 `port` 一致) */
  hostPort?: number;
  /** Sentinel 监听端口 (范围 1024-65535 且须异于 `port`, 缺省 `26479`) */
  sentinelPort?: number;
  /** Sentinel 监控的主节点组名 (缺省 `'mymaster'`) */
  masterName?: string;
  /** Podman 容器网络模式 (`'bridge'` 默认或 `'host'`; macOS 与 Windows 节点仅支持 `'bridge'`) */
  networkMode?: NetworkMode;
  /** `single` + `bridge` 模式下是否移除通用 `redis` 网络别名, 仅保留带指纹别名防跨栈冲突 */
  multiNetAlias?: boolean;
  /** 每日备份保留份数 (`>= 1`, 缺省 `7`) */
  keepDaily?: number;
  /** 每周备份保留份数 (`>= 0`, 缺省 `4`) */
  keepWeekly?: number;
  /** 覆盖公式推导的备份最小剩余磁盘空间阈值, 单位 MiB (`>= 0`) */
  backupMinFreeMb?: number;
  /** 覆盖公式推导的备份目录总占用软上限, 单位 MiB (`>= 0`) */
  backupMaxTotalMb?: number;
  /** 业务应用 ACL 账号列表 (至少 1 项, 角色名与用户名全局唯一) */
  apps: AppInput[];
  /** 可选系统保留 ACL 账号名/显式密码覆盖与 K8s `existingSecret` 引用 */
  auth?: {
    /** 运维管理员 ACL 用户名 (缺省 `'admin'`) */
    adminUsername?: string;
    /** 运维管理员显式字母数字密码 */
    adminPassword?: string;
    /** 备份专用 ACL 用户名 (缺省 `'backup'`) */
    backupUsername?: string;
    /** 备份专用显式字母数字密码 */
    backupPassword?: string;
    /** 探活专用 ACL 用户名 (缺省 `'probe'`) */
    probeUsername?: string;
    /** 探活专用显式字母数字密码 */
    probePassword?: string;
    /** 主从复制专用 ACL 用户名 (缺省 `'repl'`) */
    replUsername?: string;
    /** 主从复制专用显式字母数字密码 */
    replPassword?: string;
    /** Sentinel 监控专用 ACL 用户名 (缺省 `'sentinel'`) */
    sentinelUsername?: string;
    /** Sentinel 监控专用显式字母数字密码 */
    sentinelPassword?: string;
    /** 已有 K8s Secret 名称 (与 `k8s.existingSecret` 同设时须保持一致) */
    existingSecret?: string;
  };
  /** Podman 目标节点列表 (`single` 须 1 项, `sentinel` 须 3 项; K8s 模式可选) */
  nodes?: NodeInput[];
  /** Kubernetes Helm 部署覆盖项 */
  k8s?: {
    /** 目标命名空间 (1-63 位 DNS-1123 标签) */
    namespace?: string;
    /** Helm Release 名称 (1-43 位 DNS-1123 标签, 为 `<fullname>-sentinel` 留足 63 字符上限) */
    releaseName?: string;
    /** PVC 使用的 StorageClass 名称 */
    storageClass?: string;
    /** Service 暴露类型 (`'ClusterIP'` 或 `'NodePort'`) */
    serviceType?: 'ClusterIP' | 'NodePort';
    /** Redis NodePort 端口 (范围 30000-32767) */
    nodePort?: number;
    /** Sentinel NodePort 端口 (范围 30000-32767, `k8s-sentinel` 下须异于 `nodePort`) */
    sentinelNodePort?: number;
    /** Pod 反亲和策略 (`'hard'` 强制分散节点或 `'soft'` 优先分散) */
    podAntiAffinity?: 'hard' | 'soft';
    /** 已有 K8s Secret 名称 (显式指定时 `deploy.sh` 不覆写外部 Secret) */
    existingSecret?: string;
    /** 是否渲染 Kubernetes NetworkPolicy 最小入站白名单 */
    enableNetworkPolicy?: boolean;
  };
}

/** 伴生锁记录的 Podman 单节点无敏部署目标摘要 */
export interface PodmanTargetSummary {
  kind: 'podman';
  nodeName: string;
  os: NodeOs;
  sshTarget?: string;
  host: string;
  bindIp: string;
  networkMode: NetworkMode;
  port: number;
  hostPort: number;
  sentinelPort?: number;
  bundleDirName: string;
  stackDir: string;
  backupDir: string;
}

/** 伴生锁记录的 Kubernetes 无敏部署目标摘要 */
export interface K8sTargetSummary {
  kind: 'k8s';
  namespace: string;
  releaseName: string;
  secretName: string;
  usesExternalSecret: boolean;
  port: number;
  hostPort?: number;
  nodePort?: number;
  sentinelPort?: number;
  sentinelNodePort?: number;
}

export type TargetSummary = PodmanTargetSummary | K8sTargetSummary;

/** 伴生锁记录的已下发业务 ACL 账号无敏结构 */
export interface ReddProvisionedApp {
  name: string;
  user: string;
  keyPrefix?: string;
  readOnly?: boolean;
  subscribeChannels?: string[];
}

/** 持久化于 `<stem>.lock.json` (或 `--global-only` 全局锁) 的 v2 无敏实例伴生锁 (零密码) */
export interface InstanceLock {
  schemaVersion: 2;
  tool: 'redd';
  mode: DeployMode;
  name: string;
  stackPrefix: string;
  fingerprint: string;
  persistence: PersistenceMode;
  targets: TargetSummary[];
  adminUsername: string;
  backupUsername: string;
  probeUsername: string;
  replUsername: string;
  sentinelUsername: string;
  provisionedApps: ReddProvisionedApp[];
  updatedAt: string;
}

export type EphemeralCredentialReason =
  'initial' | 'incremental' | 'rotate' | 'rotate-all';

export interface EphemeralSystemAccount {
  user: string;
  password: string;
}

export interface EphemeralAppCredential {
  id: string;
  user: string;
  password: string;
  uris: string[];
  keyPrefix?: string;
  readOnly?: boolean;
}

/** 仅随本次新生成凭据瞬态返回的卡片载荷 (二次无敏更新严格省略; 绝不落盘伴生锁或全局索引) */
export interface EphemeralCredentials {
  notice: string;
  reason: EphemeralCredentialReason;
  system?: Record<string, EphemeralSystemAccount>;
  apps?: EphemeralAppCredential[];
  cleanupHint?: string;
}

/** `generateBundle` 调用选项 */
export interface GenerateOptions {
  /** 用户工作目录 (解析清单与默认输出路径的基准目录, 默认为 `process.cwd()`) */
  workDir?: string;
  /** 兼容旧版调用方的目录别名 (若未传 `workDir` 则回退使用 `rootDir`) */
  rootDir?: string;
  /** 覆盖内置模板目录路径 (供测试注入) */
  templateDir?: string;
  /** 直接传入内存清单对象 (传入后跳过磁盘 `manifestPath` 读取) */
  manifest?: DeployManifest;
  /** 清单文件路径, 相对 `workDir` 解析 (缺省 `'redis.json'`) */
  manifestPath?: string;
  /** 生成产物输出目录, 相对 `workDir` 解析 (缺省为清单同目录 `dist/` 或 `<workDir>/dist`) */
  outDir?: string;
  /** 显式指定伴生锁路径 (缺省自动推导为清单同目录 `<stem>.lock.json`) */
  lockFile?: string;
  /** 覆盖全局 XDG 状态目录 (供测试隔离宿主 `~/.local/state/redd`) */
  globalStateDir?: string;
  /** 覆盖对端工具 (`codd`) 全局状态目录 (供跨工具冲突测试注入; 传 `null` 禁用跨工具扫描) */
  peerStateDir?: string | null;
  /** 全局单机模式: 不在工作目录写伴生锁, 锁存至 `<globalStateDir>/instances/<fp>.lock.json` */
  globalOnly?: boolean;
  /** 凭证轮换策略 (`'none'` 默认保留, `'apps'` 轮换业务与 backup/probe 且绝不动 admin/repl/sentinel, `'all'` 轮换全部账号) */
  rotate?: RotateMode;
  /** 是否保留当前指纹并重新生成含 `.env.secrets` / `create-secret.sh` 的首次安装包 (仅适用于尚未部署的实例; 与 `rotate` 互斥) */
  bootstrap?: boolean;
  /** 是否强制生成新实例指纹 (缺省 `false`, 复用伴生锁已有指纹) */
  newFingerprint?: boolean;
  /** 仅校验清单、测算公式与冲突检测, 不加锁、不落盘 (缺省 `false`) */
  dryRun?: boolean;
  /** 输出消息与推导说明语言 (`'zh'` 默认, `'en'` 原生英文) */
  locale?: ReddLocale;
}

/** `generateBundle` 的汇总返回契约 (含推导公式、无敏锁路径、产物目录、瞬态凭据、告警与后续步骤) */
export interface GenerateResult {
  tool: 'redd';
  /** 实例部署标识 (`<mode>-<name>`) */
  deployId: string;
  /** 生效的部署拓扑模式 */
  mode: DeployMode;
  /** 实例逻辑名 */
  name: string;
  /** 生效的持久化模式 */
  persistence: PersistenceMode;
  /** 本次生效的实例指纹 */
  fingerprint: string;
  /** 推导得到的资源配额与内核调优结果 */
  sizing: ComputedSizing;
  /** 无敏伴生锁 (或 `--global-only` 全局锁) 绝对路径 */
  lockFile: string;
  /** 全局 XDG 实例索引文件绝对路径 */
  globalIndexFile: string;
  /** 已写盘的部署产物目录绝对路径列表 (`dryRun` 时为空数组) */
  bundleDirs: string[];
  /** 推导得到的各节点隔离备份目录路径列表 (K8s 模式为空数组) */
  backupDirs: string[];
  /** 本次瞬态新生成凭据 (仅首次 / 增量新增 / `--rotate` / `--rotate-all` 出现; 二次无敏更新严格省略) */
  ephemeralCredentials?: EphemeralCredentials;
  /** 校验、推导、冲突与轮换产生的非阻断告警列表 */
  warnings: string[];
  /** 本地化的后续上传与部署指引步骤 */
  nextSteps: string[];
}

/** `parseSshInput` 解析后的规范 SSH 连接目标与 `rsync` 参数片段 */
export interface ParsedSshTarget {
  /** 规范化 `[user@]host` 目标地址 */
  target: string;
  /** 非默认 SSH 端口号 (仅显式指定且非 `22` 时填充) */
  port?: number;
  /** 显式 `-i` 指定的私钥文件路径 */
  identityFile?: string;
  /** 附带非默认端口/私钥选项的规范 SSH 表达 (无附加选项时等于 `target`) */
  normalized: string;
  /** 供 `rsync` 命令拼接的 `-e "ssh ..."` 参数片段 (无附加选项时为空串) */
  rsyncRshFlag: string;
}

/** 清单校验失败、路径安全守卫拦截或伴生锁文件损坏时抛出的配置异常 */
export class ConfigError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'ConfigError';
  }
}

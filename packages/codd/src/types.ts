/**
 * `@iyowei/codd` 核心数据契约与配置异常定义 (`ConfigError`)。
 * 供本包校验、公式推导、无敏伴生锁状态机与 Podman/K8s 渲染器共用, 同时对外导出给 `@iyowei/codd-cli`。
 * 关键约束: 独立声明结构兼容的公开接口 (严禁向 `.d.ts` 泄漏仓内私有库 `@iyowei/db-state`);
 * 清单中的 `fingerprint` 与 `overrides` 禁止手写。
 */
import type {
  AppPoolBudget,
  ComputedSizing,
  HardwareSpec,
} from './formulas.ts';
import type { CoddLocale } from './locale.ts';

export type DeployMode = 'single' | 'replica-set' | 'k8s-single' | 'k8s-rs';
export type NodeOs = 'linux' | 'macos';
export type NetworkMode = 'bridge' | 'host';
export type RotateMode = 'none' | 'apps' | 'all';

export interface AppInput {
  db: string;
  user: string;
  password?: string;
}

export interface NodeInput {
  name?: string;
  os: NodeOs;
  bindIp?: string;
  host?: string;
  sshTarget?: string;
  backupDir: string;
  stackDir?: string;
  podmanBin?: string;
}

/** 部署清单 (`mongodb-<name>.json`): 描述拓扑模式、硬件规格、业务库及节点/K8s 目标参数 */
export interface DeployManifest {
  $schema?: string;
  mode: DeployMode;
  name: string;
  stackPrefix?: string;
  hardware?: HardwareSpec;
  imageName?: string;
  imageTag?: string;
  bunImage?: string;
  tz?: string;
  port?: number;
  hostPort?: number;
  rsName?: string;
  networkMode?: NetworkMode;
  multiNetAlias?: boolean;
  keepDaily?: number;
  keepWeekly?: number;
  backupMinFreeMb?: number;
  backupMaxTotalMb?: number;
  apps: AppInput[];
  auth?: {
    rootUsername?: string;
    rootPassword?: string;
    backupUsername?: string;
    backupPassword?: string;
    keyFile?: string;
    existingSecret?: string;
  };
  nodes?: NodeInput[];
  k8s?: {
    namespace?: string;
    releaseName?: string;
    storageClass?: string;
    serviceType?: 'ClusterIP' | 'NodePort';
    nodePort?: number;
    podAntiAffinity?: 'hard' | 'soft';
    existingSecret?: string;
  };
}

export interface PodmanTargetSummary {
  kind: 'podman';
  nodeName: string;
  os: 'linux' | 'macos' | 'windows';
  sshTarget?: string;
  host: string;
  bindIp: string;
  networkMode: 'bridge' | 'host';
  port: number;
  hostPort: number;
  sentinelPort?: number;
  bundleDirName: string;
  stackDir: string;
  backupDir: string;
}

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

export interface CoddProvisionedApp {
  db: string;
  user: string;
}

/** 持久化于 `<stem>.lock.json` (或 `--global-only` 全局锁) 的纯无敏伴生锁 (Schema v2, 零密码、零 keyFile) */
export interface InstanceLock {
  schemaVersion: 2;
  tool: 'codd';
  mode: DeployMode;
  name: string;
  stackPrefix: string;
  fingerprint: string;
  targets: TargetSummary[];
  rootUsername: string;
  backupUsername: string;
  primaryAppDb: string;
  provisionedApps: CoddProvisionedApp[];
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
}

/** 一次性终端/JSON 凭据载荷 (仅首次/增量新增/显式轮换且非 dryRun 时返回, 绝不落盘) */
export interface EphemeralCredentials {
  notice: string;
  reason: EphemeralCredentialReason;
  system?: Record<string, EphemeralSystemAccount>;
  keyFile?: string;
  apps?: EphemeralAppCredential[];
  cleanupHint?: string;
}

export interface GenerateOptions {
  /** 用户工作目录 (解析清单与默认输出 `dist/` 的基准路径, 默认为 `process.cwd()`) */
  workDir?: string;
  /** 兼容旧版调用方的目录别名 (若未传 `workDir` 则回退使用 `rootDir`) */
  rootDir?: string;
  /** 覆盖内置模板目录路径 (供测试注入) */
  templateDir?: string;
  manifest?: DeployManifest;
  manifestPath?: string;
  outDir?: string;
  /** 显式覆盖无敏伴生锁路径 (缺省锚定清单同目录 `<stem>.lock.json`) */
  lockFile?: string;
  /** 覆盖全局非敏感 XDG 状态目录 (`index.json` 与 `--global-only` 锁根, 供测试隔离) */
  globalStateDir?: string;
  /** 覆盖对端工具 (`redd`) 全局 XDG 状态目录 (供跨工具冲突检测测试注入; 传 `null` 禁用跨工具探测) */
  peerStateDir?: string | null;
  /** 纯全局托管模式: 不在当前目录写任何清单或 `.lock.json`, 锁落 `<globalStateDir>/instances/<fp>.lock.json` */
  globalOnly?: boolean;
  rotate?: RotateMode;
  /** 是否保留当前指纹并重新生成含 `.env.secrets` / `create-secret.sh` 的首次安装包 (仅适用于尚未部署的实例; 与 `rotate` 互斥) */
  bootstrap?: boolean;
  newFingerprint?: boolean;
  dryRun?: boolean;
  /** 输出消息与推导说明语言 (`'zh'` 默认, `'en'` 原生英文) */
  locale?: CoddLocale;
}

/** `generateBundle` 的汇总返回契约 (零明文状态路径, 新凭据仅通过 `ephemeralCredentials` 一次性返回) */
export interface GenerateResult {
  tool: 'codd';
  deployId: string;
  mode: DeployMode;
  name: string;
  fingerprint: string;
  sizing: ComputedSizing;
  appPoolBudget?: AppPoolBudget;
  lockFile: string;
  globalIndexFile: string;
  bundleDirs: string[];
  backupDirs: string[];
  ephemeralCredentials?: EphemeralCredentials;
  warnings: string[];
  nextSteps: string[];
}

export interface ParsedSshTarget {
  target: string;
  port?: number;
  identityFile?: string;
  normalized: string;
  rsyncRshFlag: string;
}

export class ConfigError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'ConfigError';
  }
}

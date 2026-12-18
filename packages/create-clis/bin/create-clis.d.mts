/**
 * bin/create-clis.mjs 的类型投影: 分发入口是纯 JS (node 直跑, 不进 tsc 编译面),
 * 此声明供单测带类型地导入导出函数; 签名与单源启动器模板保持同步。
 */
export declare const isSupportedNodeVersion: (rawVersion: unknown) => boolean;

export declare const available: (
  command: string,
  timeoutMs?: number,
) => boolean;

export declare const resolveWin32Executables: (
  name: string,
  pathEnv: string,
  fileProbe: (candidate: string) => boolean,
) => string[];

export declare const resolvePosixExecutables: (
  name: string,
  pathEnv: string,
  fileProbe: (candidate: string) => boolean,
) => string[];

export declare const pickRuntime: (options?: {
  platform?: NodeJS.Platform;
  pathEnv?: string;
  fileProbe?: (candidate: string) => boolean;
  probe?: (command: string) => boolean;
  names?: readonly string[];
}) => string | null;

export declare const isEntry: (
  entryArg?: string,
  selfUrl?: string,
  platform?: NodeJS.Platform,
) => boolean;

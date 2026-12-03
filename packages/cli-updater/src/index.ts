/**
 * `@iyowei/cli-updater` 公开入口: 跨包管理器 CLI 自更新与自卸载共享引擎。
 * 消费方: 仓内全部 CLI 包 (`@iyowei/sweep-cli` / `@iyowei/codd-cli` / `@iyowei/fan-cli` / `@iyowei/wake-cli` / `create-clis`)。
 * 仅暴露跨包稳定契约 (编排入口、参数旗标常量、路径判定与公开类型); 内部算法与渲染实现不通过顶层 barrel 泄漏。
 */
export { UPDATE_VALUE_FLAGS } from './args.ts';
export { isWithinDir } from './detect.ts';
export {
  type PackageMeta,
  type SelfUpdateRunOptions,
  type UpdateIO,
  type UpgradePlanExecutor,
  readPackageMeta,
  runSelfUpdate,
} from './update.ts';
export {
  UNINSTALL_VALUE_FLAGS,
  type UninstallKeepFlagSpec,
} from './uninstall-args.ts';
export {
  type SelfUninstallRunOptions,
  type UninstallConfirmResult,
  type UninstallExtraHooks,
  type UninstallHookCleanupResult,
  type UninstallHookPlanItem,
  runSelfUninstall,
} from './uninstall.ts';

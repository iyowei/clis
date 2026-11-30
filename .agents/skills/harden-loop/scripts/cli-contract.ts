/**
 * harden-loop CLI 唯一权威命令注册表 (驱动严格参数校验、--help 渲染与文档双向一致断言)。
 */

export interface CliCommandSpec {
  required: readonly string[];
  optional: readonly string[];
  summary: string;
}

export const CLI_BOOLEAN_FLAGS: ReadonlySet<string> = new Set([
  '--help',
  '-h',
  '--no-coverage',
  '--no-cli-fuzz',
  '--no-commit',
  '--allow-no-red-test',
  '--auto-revert',
]);

export const CLI_COMMAND_SPECS: Readonly<Record<string, CliCommandSpec>> = {
  status: {
    required: ['--target'],
    optional: ['--repo', '--max-rounds'],
    summary: '只读查看目标切片地图、活跃轮次、收敛进度、历史锁定与解封清单',
  },
  scan: {
    required: ['--target'],
    optional: ['--repo', '--slice', '--no-coverage', '--no-cli-fuzz'],
    summary: '执行确定性攻击面扫描 (静态红线 + LCOV 未覆盖区间 + CLI 模糊边界)',
  },
  'begin-round': {
    required: ['--target'],
    optional: [
      '--repo',
      '--slice',
      '--max-rounds',
      '--no-coverage',
      '--no-cli-fuzz',
    ],
    summary: '按严格轮转开启新轮次、抓取基线快照并冻结本切片必检攻击面清单',
  },
  'record-probe': {
    required: ['--target', '--round', '--surface'],
    optional: ['--repo', '--cmd', '--script', '--expect-exit', '--note'],
    summary: '在隔离家目录实际执行对抗探针并落盘不可伪造执行回执',
  },
  'dispose-surface': {
    required: ['--target', '--round', '--surface', '--verdict', '--reason'],
    optional: ['--repo', '--probe', '--upgrade-trigger', '--counter-evidence'],
    summary:
      '对单条攻击面登记裁决 (VERIFIED_SAFE 强绑定实跑探针, DEFERRED/WONTFIX 绑哈希锁)',
  },
  evaluate: {
    required: ['--target', '--round', '--summary'],
    optional: [
      '--repo',
      '--surfaces',
      '--allow-no-red-test',
      '--no-commit',
      '--commit-message',
      '--auto-revert',
    ],
    summary:
      '执行范围围栏、先红后绿双跑物理验真、全套门禁校验、失败回滚与可选原子本地提交',
  },
  'close-round': {
    required: ['--target', '--round', '--note'],
    optional: ['--repo'],
    summary:
      '关闭零改动复核轮 (强验零未决攻击面且至少实跑 1 条对抗探针才递增 cleanStreak)',
  },
  recover: {
    required: ['--target'],
    optional: ['--repo', '--round'],
    summary: '从基线快照精确无损回滚当前/指定活跃轮次并释放轮次锁',
  },
  report: {
    required: ['--target'],
    optional: ['--repo'],
    summary: '汇总全周期收敛状态、已修项、暂缓池、排除表与探针凭证报告 JSON',
  },
};

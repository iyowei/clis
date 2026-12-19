/**
 * `rig` 运行态资源预算与 OCI HEALTHCHECK 扩展规则 (从 `rules.ts` 拆分保持单文件精简)。
 */
import type { RigRuleMeta } from './types.ts';

export const RUNTIME_AND_OCI_RULES: readonly RigRuleMeta[] = [
  {
    id: 'container:oci-healthcheck',
    probe: 'container',
    defaultSeverity: 'WARN',
    owner: 'container-file',
    titleZh: 'OCI 镜像格式下 Containerfile HEALTHCHECK 会被忽略',
    titleEn: 'Containerfile HEALTHCHECK is ignored in OCI image format',
    summaryZh:
      'Podman 默认 OCI 镜像格式不落盘 HEALTHCHECK，请将健康检查定义在 compose.yaml 或改用 docker 格式构建',
    summaryEn:
      'Podman OCI format drops HEALTHCHECK; define healthcheck in compose.yaml or build with docker format',
  },
  {
    id: '12f:runtime-memory-budget',
    probe: 'twelve-factor',
    defaultSeverity: 'FAIL',
    owner: 'container-file',
    titleZh: '运行态实测：容器内存占用须在预算内',
    titleEn: 'Runtime check: container memory usage stays within budget',
    summaryZh: '配置 runtime.memoryLimitMb 后校验容器运行态内存不超过上限',
    summaryEn:
      'Samples container MemUsage and fails when it exceeds runtime.memoryLimitMb',
  },
  {
    id: '12f:runtime-memory-growth',
    probe: 'twelve-factor',
    defaultSeverity: 'FAIL',
    owner: 'app-code',
    titleZh: '运行态实测：采样窗口内内存增长须保持稳态',
    titleEn: 'Runtime check: container memory growth stays steady in window',
    summaryZh:
      '配置 runtime.memoryGrowthLimitMb 后二次采样并校验内存增长不超限',
    summaryEn:
      'Samples MemUsage twice and fails when growth exceeds runtime.memoryGrowthLimitMb',
  },
  {
    id: '12f:runtime-cpu-budget',
    probe: 'twelve-factor',
    defaultSeverity: 'FAIL',
    owner: 'app-code',
    titleZh: '运行态实测：容器 CPU 占用须在预算内',
    titleEn: 'Runtime check: container CPU usage stays within budget',
    summaryZh: '配置 runtime.cpuLimitPct 后校验容器运行态 CPU 百分比不超过上限',
    summaryEn:
      'Samples container CPUPerc and fails when it exceeds runtime.cpuLimitPct',
  },
];

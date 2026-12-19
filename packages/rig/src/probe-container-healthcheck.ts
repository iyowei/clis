/**
 * `container:oci-healthcheck` 独立探针: OCI 镜像格式会丢弃 Containerfile 的 HEALTHCHECK 指令。
 */
import type { ParsedContainerfile } from './parsers.ts';
import { buildReproCommand, getRuleTitle, pickText } from './rules.ts';
import type { ProbeFinding, RigLocale } from './types.ts';

export function checkOciHealthcheck(input: {
  readonly parsed: ParsedContainerfile;
  readonly relFile: string;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
}): ProbeFinding | null {
  const { parsed, relFile, locale, allowedRules } = input;
  if (
    allowedRules !== undefined &&
    !allowedRules.has('container:oci-healthcheck')
  ) {
    return null;
  }
  const healthcheck = parsed.instructions.find(
    (i) => i.keyword === 'HEALTHCHECK',
  );
  return {
    id: 'container:oci-healthcheck',
    probe: 'container',
    status: healthcheck === undefined ? 'PASS' : 'WARN',
    title: getRuleTitle('container:oci-healthcheck', locale),
    detail:
      healthcheck === undefined
        ? pickText(
            locale,
            '未发现会被 OCI 镜像格式忽略的 HEALTHCHECK 指令',
            'No HEALTHCHECK instruction that OCI image format would drop',
          )
        : pickText(
            locale,
            'Containerfile 使用了 HEALTHCHECK；Podman 默认 OCI 格式会忽略该指令，建议在 compose.yaml 中定义健康检查或显式使用 docker 镜像格式',
            'Containerfile defines HEALTHCHECK; Podman OCI format ignores it — declare healthcheck in compose.yaml or use docker format',
          ),
    file: relFile,
    ...(healthcheck !== undefined ? { line: healthcheck.line } : {}),
    owner: 'container-file',
    repro: buildReproCommand('container', 'container:oci-healthcheck'),
  };
}

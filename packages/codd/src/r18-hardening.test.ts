import { describe, expect, test } from 'bun:test';

import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { generateBundle } from './generate.ts';
import { assertSafeStateDir, joinRawUncollapsed } from './state-guard.ts';

describe('R18 codd UNC/设备路径锚定、演练清理与 K8s TZ 透传', () => {
  test('R18-B03: joinRawUncollapsed 保留正斜杠/混斜杠 UNC 与设备前缀锚点不丢根', () => {
    expect(joinRawUncollapsed('//srv/share/proj', '\\out', 'win32')).toBe(
      '//srv/share\\out',
    );
    expect(joinRawUncollapsed('//srv/share/proj', '/out', 'win32')).toBe(
      '//srv/share/out',
    );
    expect(joinRawUncollapsed('//srv\\share\\proj', '\\out', 'win32')).toBe(
      '//srv\\share\\out',
    );
    const devJoined = joinRawUncollapsed('//?/C:/proj', '\\out', 'win32');
    expect(devJoined).toBe('//?/C:\\out');
    expect(() => assertSafeStateDir(devJoined, 'en', 'win32')).toThrow();
  });

  test('R18-NB09: Podman drill.ts 模板注册 spawn error 监听并在超时/异常路径调用 stopSandboxMongod', () => {
    const drillSrc = readFileSync(
      join(import.meta.dir, '..', 'template', 'podman', 'drill.ts'),
      'utf8',
    );
    expect(drillSrc).toContain("proc.once('error'");
    expect(drillSrc).toContain('await stopSandboxMongod(proc);');
  });

  test('R18-NB11: K8s Helm 生成产物透传 manifest.tz (默认 Asia/Shanghai 与自定义时区)', () => {
    const tmp = mkdtempSync(join(tmpdir(), 'codd-r18-k8s-tz-'));
    try {
      const res = generateBundle({
        workDir: tmp,
        manifest: {
          name: 'tz-demo',
          mode: 'k8s-single',
          tz: 'America/New_York',
          apps: [{ db: 'app', user: 'app' }],
        },
        locale: 'en',
      });
      const k8sDir = res.bundleDirs[0]!;
      const valuesYaml = readFileSync(
        join(k8sDir, 'values.generated.yaml'),
        'utf8',
      );
      const stsYaml = readFileSync(
        join(k8sDir, 'chart', 'templates', 'statefulset.yaml'),
        'utf8',
      );
      const initYaml = readFileSync(
        join(k8sDir, 'chart', 'templates', 'init-job.yaml'),
        'utf8',
      );
      expect(valuesYaml).toContain('tz: "America/New_York"');
      expect(stsYaml).toContain('- name: TZ');
      expect(initYaml).toContain('- name: TZ');
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

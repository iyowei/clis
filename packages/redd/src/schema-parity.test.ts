import { describe, expect, test } from 'bun:test';

import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { type DeployManifest, validateManifest } from './index.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

interface SchemaProp {
  description?: string;
  default?: unknown;
  pattern?: string;
  maxLength?: number;
  not?: { enum?: string[]; pattern?: string };
  properties?: Record<string, SchemaProp>;
  items?: SchemaProp;
}

interface DeploySchemaDoc {
  $id?: string;
  additionalProperties?: boolean;
  required?: string[];
  properties?: Record<string, SchemaProp>;
  allOf?: Array<{
    if?: { properties?: { mode?: { const?: string } } };
    then?: {
      required?: string[];
      properties?: {
        nodes?: {
          minItems?: number;
          maxItems?: number;
          items?: {
            required?: string[];
            properties?: { bindIp?: { not?: { enum?: string[] } } };
          };
        };
      };
    };
  }>;
}

const readSchema = (): DeploySchemaDoc =>
  JSON.parse(
    readFileSync(join(PKG_ROOT, 'template/schema/deploy.schema.json'), 'utf8'),
  ) as DeploySchemaDoc;

describe('schema parity', () => {
  test('redis-1c2g.example.json passes validateManifest with zero warnings', () => {
    const sample = JSON.parse(
      readFileSync(
        join(PKG_ROOT, 'template/schema/redis-1c2g.example.json'),
        'utf8',
      ),
    ) as DeployManifest;
    const warnings = validateManifest(sample, 'en');
    expect(warnings).toEqual([]);
  });

  test('deploy.schema.json declares all 25 manifest keys with descriptions and valid $id', () => {
    const schema = readSchema();
    expect(schema.$id).toContain(
      'packages/redd/template/schema/deploy.schema.json',
    );
    expect(schema.additionalProperties).toBe(false);
    expect(schema.required).toEqual(['mode', 'name', 'apps']);
    const expectedKeys = [
      '$schema',
      'mode',
      'name',
      'stackPrefix',
      'hardware',
      'persistence',
      'maxmemoryPolicy',
      'databases',
      'imageName',
      'imageTag',
      'tz',
      'port',
      'hostPort',
      'sentinelPort',
      'masterName',
      'networkMode',
      'multiNetAlias',
      'keepDaily',
      'keepWeekly',
      'backupMinFreeMb',
      'backupMaxTotalMb',
      'apps',
      'auth',
      'nodes',
      'k8s',
    ];
    expect(Object.keys(schema.properties ?? {}).sort()).toEqual(
      [...expectedKeys].sort(),
    );
    for (const key of expectedKeys) {
      const prop = schema.properties?.[key];
      expect(prop).toBeDefined();
      expect(prop?.description?.trim().length ?? 0).toBeGreaterThan(0);
    }
  });

  test('deploy.schema.json aligns with runtime validator on keyPrefix, reserved users, releaseName, and allOf topology rules', () => {
    const schema = readSchema();
    const appProps = schema.properties?.apps?.items?.properties;
    const keyPrefixRe = new RegExp(appProps?.keyPrefix?.pattern ?? '');
    expect(keyPrefixRe.test('')).toBe(true);
    expect(keyPrefixRe.test('app:')).toBe(true);
    expect(keyPrefixRe.test('app:*')).toBe(true);
    expect(keyPrefixRe.test('bad prefix')).toBe(false);

    const subChanProp = appProps?.subscribeChannels;
    expect(subChanProp).toBeDefined();
    const subChanRe = new RegExp(subChanProp?.items?.pattern ?? '');
    const subChanNotRe = new RegExp(subChanProp?.items?.not?.pattern ?? '');
    expect(subChanRe.test('users:auth:revoked')).toBe(true);
    expect(subChanRe.test('users:*')).toBe(false);
    expect(subChanRe.test('users:auth +@all')).toBe(false);
    expect(subChanRe.test('')).toBe(false);
    expect(subChanNotRe.test('__sentinel__:hello')).toBe(true);
    expect(subChanNotRe.test('users:auth:revoked')).toBe(false);

    const reserved = [
      'default',
      'admin',
      'backup',
      'probe',
      'repl',
      'sentinel',
      'CHANGE_ME',
    ];
    expect(appProps?.name?.not?.enum).toEqual(reserved);
    expect(appProps?.user?.not?.enum).toEqual(reserved);

    expect(schema.properties?.k8s?.properties?.releaseName?.maxLength).toBe(43);

    const nodeProps = schema.properties?.nodes?.items?.properties;
    expect((nodeProps?.os as { enum?: string[] } | undefined)?.enum).toEqual([
      'linux',
      'macos',
      'windows',
    ]);
    const nodeBindIpRe = new RegExp(nodeProps?.bindIp?.pattern ?? '');
    expect(nodeBindIpRe.test('10.0.0.10')).toBe(true);
    expect(nodeBindIpRe.test('999.0.0.1')).toBe(false);

    const backupDirRe = new RegExp(nodeProps?.backupDir?.pattern ?? '');
    expect(backupDirRe.test('/srv/backups/redis')).toBe(true);
    expect(backupDirRe.test('C:/Users/dev/redd-backups')).toBe(true);
    expect(backupDirRe.test('D:\\backups\\redis')).toBe(true);
    expect(backupDirRe.test('/')).toBe(false);
    expect(backupDirRe.test('/a//b')).toBe(false);
    expect(backupDirRe.test('C:\\')).toBe(false);
    expect(backupDirRe.test('C:rel\\dir')).toBe(false);

    const stackDirRe = new RegExp(nodeProps?.stackDir?.pattern ?? '');
    expect(stackDirRe.test('/srv/stacks/redis')).toBe(true);
    expect(stackDirRe.test('D:\\srv\\stacks\\redis')).toBe(true);
    expect(stackDirRe.test('~/srv/stacks/redis')).toBe(false);

    const podmanBinRe = new RegExp(nodeProps?.podmanBin?.pattern ?? '');
    expect(podmanBinRe.test('podman')).toBe(true);
    expect(podmanBinRe.test('docker.exe')).toBe(true);
    expect(podmanBinRe.test('/opt/homebrew/opt/podman@5/bin/podman')).toBe(
      true,
    );
    expect(podmanBinRe.test('C:\\tools\\podman\\podman.exe')).toBe(true);
    expect(podmanBinRe.test('-rf')).toBe(false);
    expect(podmanBinRe.test('relative/podman')).toBe(false);

    const singleRule = schema.allOf?.find(
      (r) => r.if?.properties?.mode?.const === 'single',
    );
    expect(singleRule?.then?.required).toContain('nodes');
    expect(singleRule?.then?.properties?.nodes?.minItems).toBe(1);
    expect(singleRule?.then?.properties?.nodes?.maxItems).toBe(1);

    const sentinelRule = schema.allOf?.find(
      (r) => r.if?.properties?.mode?.const === 'sentinel',
    );
    expect(sentinelRule?.then?.required).toContain('nodes');
    expect(sentinelRule?.then?.properties?.nodes?.minItems).toBe(3);
    expect(sentinelRule?.then?.properties?.nodes?.maxItems).toBe(3);
    expect(sentinelRule?.then?.properties?.nodes?.items?.required).toContain(
      'bindIp',
    );
    expect(
      sentinelRule?.then?.properties?.nodes?.items?.properties?.bindIp?.not
        ?.enum,
    ).toEqual(['127.0.0.1', '0.0.0.0']);

    const emptyPrefixManifest: DeployManifest = {
      mode: 'k8s-single',
      name: 'schema-empty-prefix',
      apps: [{ name: 'api', user: 'apiuser', keyPrefix: '' }],
    };
    expect(() => validateManifest(emptyPrefixManifest, 'en')).not.toThrow();
    expect(schema.properties?.imageTag?.default).toBe('8.12.1');
    const chartYaml = readFileSync(
      join(PKG_ROOT, 'template/helm/Chart.yaml'),
      'utf8',
    );
    const helmValues = readFileSync(
      join(PKG_ROOT, 'template/helm/values.yaml'),
      'utf8',
    );
    const notesTxt = readFileSync(
      join(PKG_ROOT, 'template/helm/templates/NOTES.txt'),
      'utf8',
    );
    expect(chartYaml).toContain('appVersion: "8.12.1"');
    expect(helmValues).toContain('tag: "8.12.1"');
    expect(notesTxt).toContain('Redis 8');
  });
});

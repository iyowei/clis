import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { type DeployManifest, generateBundle } from './index.ts';

const tmpDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-rt-v2-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

const resolveMakeBin = (): string => {
  const cltMake = '/Library/Developer/CommandLineTools/usr/bin/make';
  return process.platform === 'darwin' && existsSync(cltMake)
    ? cltMake
    : 'make';
};

describe('§5.3 Podman Makefile secret ops (check-env, add-app, apply-secrets, host-side acl-reload)', () => {
  test('Makefile check-env rejects secret leaks in .env, enforces 0600, and add-app/apply-secrets/acl-reload work E2E', () => {
    if (process.platform === 'win32') return;
    const work = makeTmp();
    const gState = join(work, '.xdg-state');
    const binDir = join(work, 'fake-bin');
    const capturedDir = join(work, 'captured');
    mkdirSync(binDir, { recursive: true });
    mkdirSync(capturedDir, { recursive: true });

    const fakePodman = join(binDir, 'podman');
    const execLog = join(capturedDir, 'exec.log');
    const aclFileOut = join(capturedDir, 'users.acl');
    const probeFileOut = join(capturedDir, 'probe.pass');
    writeFileSync(
      fakePodman,
      `#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS:%s|AUTH:%s\\n' "$*" "\${REDISCLI_AUTH:-}" >> "${execLog}"
if [ "$1" = "exec" ] && [ "$2" = "-i" ]; then
  case "$*" in
    */run/redd/users.acl*) cat > "${aclFileOut}" ;;
    */run/redd/probe.pass*) cat > "${probeFileOut}" ;;
  esac
  exit 0
fi
exit 0
`,
    );
    chmodSync(fakePodman, 0o755);

    const manifestPath = join(work, 'redis-shared.json');
    const m1: DeployManifest = {
      mode: 'single',
      name: 'shared',
      apps: [{ name: 'orders', user: 'orderapp', keyPrefix: 'orders:' }],
      nodes: [
        {
          os: 'linux',
          bindIp: '127.0.0.1',
          backupDir: join(work, 'backups'),
          podmanBin: fakePodman,
        },
      ],
    };
    writeFileSync(manifestPath, JSON.stringify(m1));
    const r1 = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      locale: 'en',
    });
    const bundleDir = r1.bundleDirs[0]!;
    const makeBin = resolveMakeBin();

    // 1. Makefile has zero top-level SECRETS include and zero top-level export
    const makefile = readFileSync(join(bundleDir, 'Makefile'), 'utf8');
    expect(makefile).not.toMatch(/^\s*-?include\s+.*SECRETS/m);
    expect(makefile).not.toMatch(/^\s*export\b/m);

    // 2. check-env passes on valid split .env + .env.secrets and tightens 0600
    chmodSync(join(bundleDir, '.env.secrets'), 0o644);
    const okCheck = spawnSync(makeBin, ['-C', bundleDir, 'check-env'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(okCheck.status).toBe(0);
    expect(statSync(join(bundleDir, '.env.secrets')).mode % 0o1000).toBe(0o600);

    // 3. check-env rejects secret key placed in .env without echoing its value
    const envPath = join(bundleDir, '.env');
    const origEnv = readFileSync(envPath, 'utf8');
    const leakVal = 'SuperSecretLeakValue999';
    writeFileSync(envPath, `${origEnv}REDIS_ADMIN_PASSWORD=${leakVal}\n`);
    const badCheck = spawnSync(makeBin, ['-C', bundleDir, 'check-env'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(badCheck.status).not.toBe(0);
    expect(badCheck.stdout + badCheck.stderr).not.toContain(leakVal);
    writeFileSync(envPath, origEnv);

    // 4. Incremental app addition updates users.acl.tmpl; make add-app appends role:pass atomically
    const m2: DeployManifest = {
      ...m1,
      apps: [
        ...m1.apps,
        {
          name: 'analytics',
          user: 'analyticsro',
          keyPrefix: 'orders:',
          readOnly: true,
        },
      ],
    };
    writeFileSync(manifestPath, JSON.stringify(m2));
    // Simulate server preserving .env.secrets while syncing new users.acl.tmpl
    const savedSecrets = readFileSync(join(bundleDir, '.env.secrets'), 'utf8');
    const r2 = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(existsSync(join(bundleDir, '.env.secrets'))).toBe(false);
    writeFileSync(join(bundleDir, '.env.secrets'), savedSecrets, {
      mode: 0o600,
    });
    const newAppPass = r2.ephemeralCredentials!.apps![0]!.password;

    const addOk = spawnSync(makeBin, ['-C', bundleDir, 'add-app'], {
      input: `analytics:${newAppPass}\n`,
      encoding: 'utf8',
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(addOk.status).toBe(0);
    expect(addOk.stdout + addOk.stderr).not.toContain(newAppPass);
    expect(statSync(join(bundleDir, '.env.secrets')).mode % 0o1000).toBe(0o600);

    // Duplicate role and non-alnum password rejected without echoing secret
    const addDup = spawnSync(makeBin, ['-C', bundleDir, 'add-app'], {
      input: 'analytics:AnotherPass123\n',
      encoding: 'utf8',
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(addDup.status).not.toBe(0);

    const badPass = 'Bad!Pass#123';
    const addBad = spawnSync(makeBin, ['-C', bundleDir, 'add-app'], {
      input: `billing:${badPass}\n`,
      encoding: 'utf8',
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(addBad.status).not.toBe(0);
    expect(addBad.stdout + addBad.stderr).not.toContain(badPass);

    // 5. make apply-secrets rotates REDIS_PROBE_PASSWORD and rejects non-whitelisted keys
    const rotatedProbePass = 'NewRotatedProbePass987654';
    const applyOk = spawnSync(makeBin, ['-C', bundleDir, 'apply-secrets'], {
      input: `REDIS_PROBE_PASSWORD=${rotatedProbePass}\n`,
      encoding: 'utf8',
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(applyOk.status).toBe(0);
    expect(applyOk.stdout + applyOk.stderr).not.toContain(rotatedProbePass);

    const applyBad = spawnSync(makeBin, ['-C', bundleDir, 'apply-secrets'], {
      input: 'REDIS_PORT=9999\n',
      encoding: 'utf8',
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(applyBad.status).not.toBe(0);

    // 6. Host-side make acl-reload renders users.acl.tmpl + host .env.secrets -> pipes BOTH users.acl & probe.pass -> runs ACL LOAD!
    const reloadOk = spawnSync(makeBin, ['-C', bundleDir, 'acl-reload'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(reloadOk.status).toBe(0);

    const renderedAcl = readFileSync(aclFileOut, 'utf8');
    expect(renderedAcl).not.toContain('__REDD_SECRET_');
    expect(renderedAcl).toContain(
      `user analyticsro on >${newAppPass} resetkeys ~orders:* resetchannels &orders:* +@read`,
    );
    expect(renderedAcl).toContain(
      `user probe on >${rotatedProbePass} -@all +ping`,
    );
    expect(readFileSync(probeFileOut, 'utf8')).toBe(rotatedProbePass);

    const execEvents = readFileSync(execLog, 'utf8');
    expect(execEvents).toContain('ACL LOAD');
    expect(execEvents).toContain(
      `AUTH:${r1.ephemeralCredentials!.system!.admin!.password}`,
    );

    // apply-secrets rejects reserved roles, duplicate roles, and CHANGE_ME
    const dupApp = spawnSync(makeBin, ['-C', bundleDir, 'apply-secrets'], {
      input: 'REDIS_APP_PASSWORDS=api:ValidPass1,api:ValidPass2\n',
      encoding: 'utf8',
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 20_000,
    });
    expect(dupApp.status).not.toBe(0);

    const resRole = spawnSync(makeBin, ['-C', bundleDir, 'apply-secrets'], {
      input: 'REDIS_APP_PASSWORDS=admin:ValidPass1\n',
      encoding: 'utf8',
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 20_000,
    });
    expect(resRole.status).not.toBe(0);

    const placeholder = spawnSync(makeBin, ['-C', bundleDir, 'apply-secrets'], {
      input: 'REDIS_PROBE_PASSWORD=CHANGE_ME\n',
      encoding: 'utf8',
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 20_000,
    });
    expect(placeholder.status).not.toBe(0);
  }, 45_000);
});

describe('§5.3 K8s secondary zero-plaintext & incremental patch-secret-apps.sh', () => {
  test('omits create-secret.sh on secondary update and patch-secret-apps.sh patches Secret users.acl cleanly via fake kubectl', () => {
    if (process.platform === 'win32') return;
    const work = makeTmp();
    const gState = join(work, '.xdg-state');
    const manifestPath = join(work, 'redis-k8s.json');
    const m1: DeployManifest = {
      mode: 'k8s-single',
      name: 'shared',
      apps: [{ name: 'orders', user: 'orderapp', keyPrefix: 'orders:' }],
      k8s: { namespace: 'prod-redis' },
    };
    writeFileSync(manifestPath, JSON.stringify(m1));
    const r1 = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      locale: 'en',
    });
    const k8sDir = r1.bundleDirs[0]!;
    expect(existsSync(join(k8sDir, 'create-secret.sh'))).toBe(true);
    expect(readFileSync(join(k8sDir, 'deploy.sh'), 'utf8')).toContain(
      'NotFound',
    );
    const createSecretRaw = readFileSync(
      join(k8sDir, 'create-secret.sh'),
      'utf8',
    );
    const initialAclB64 = /printf '%s' '([^']+)'/.exec(createSecretRaw)![1]!;

    // Simulate post-deploy local dist/ cleanup; secondary update omits create-secret.sh & ephemeralCredentials
    rmSync(k8sDir, { recursive: true, force: true });
    const r2 = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(r2.ephemeralCredentials).toBeUndefined();
    expect(existsSync(join(r2.bundleDirs[0]!, 'create-secret.sh'))).toBe(false);

    // Incremental app addition emits zero-plaintext patch-secret-apps.sh
    const m3: DeployManifest = {
      ...m1,
      apps: [
        ...m1.apps,
        {
          name: 'analytics',
          user: 'analyticsro',
          keyPrefix: 'orders:',
          readOnly: true,
        },
      ],
    };
    writeFileSync(manifestPath, JSON.stringify(m3));
    const r3 = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(existsSync(join(r3.bundleDirs[0]!, 'create-secret.sh'))).toBe(false);
    const patchPath = join(r3.bundleDirs[0]!, 'patch-secret-apps.sh');
    expect(existsSync(patchPath)).toBe(true);
    const patchScript = readFileSync(patchPath, 'utf8');
    const newPass = r3.ephemeralCredentials!.apps![0]!.password;
    expect(patchScript).not.toContain(newPass);

    const syntax = spawnSync('bash', ['-n', patchPath], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 20_000,
    });
    expect(syntax.status).toBe(0);

    // Execute patch-secret-apps.sh with fake kubectl to verify base64 decode -> append -> JSON patch
    const binDir = join(work, 'k8s-bin');
    const capturedPatch = join(work, 'captured-patch.json');
    mkdirSync(binDir, { recursive: true });
    const fakeKubectl = join(binDir, 'kubectl');
    writeFileSync(
      fakeKubectl,
      `#!/usr/bin/env bash
set -euo pipefail
for arg in "$@"; do
  if [ "$arg" = "get" ]; then
    printf '%s' '${initialAclB64}'
    exit 0
  fi
done
prev=""
for arg in "$@"; do
  if [ "$prev" = "--patch-file" ]; then
    cp "$arg" "${capturedPatch}"
    exit 0
  fi
  prev="$arg"
done
`,
    );
    chmodSync(fakeKubectl, 0o755);

    const run = spawnSync('bash', [patchPath], {
      input: `analyticsro:${newPass}\n`,
      encoding: 'utf8',
      env: { ...process.env, PATH: `${binDir}:${process.env.PATH ?? ''}` },
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(run.status).toBe(0);
    const patchJson = JSON.parse(readFileSync(capturedPatch, 'utf8')) as {
      data: { 'users.acl': string };
    };
    const nextAcl = Buffer.from(patchJson.data['users.acl'], 'base64').toString(
      'utf8',
    );
    expect(nextAcl).toContain('user orderapp on >');
    expect(nextAcl).toContain(
      `user analyticsro on >${newPass} resetkeys ~orders:* resetchannels &orders:* +@read`,
    );
    // Reject unknown/typo ACL username (must NOT escalate to ~* +@all)
    const badUser = spawnSync('bash', [patchPath], {
      input: `typo_user:${newPass}\n`,
      encoding: 'utf8',
      env: { ...process.env, PATH: `${binDir}:${process.env.PATH ?? ''}` },
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(badUser.status).not.toBe(0);

    // Multi-app incremental patch reads multiple lines from stdin
    const m4: DeployManifest = {
      ...m3,
      apps: [
        ...m3.apps,
        { name: 'billing', user: 'billu', keyPrefix: 'bill:' },
        { name: 'metrics', user: 'metricro', keyPrefix: 'm:', readOnly: true },
      ],
    };
    writeFileSync(manifestPath, JSON.stringify(m4));
    const r4 = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      locale: 'en',
    });
    const patchPath4 = join(r4.bundleDirs[0]!, 'patch-secret-apps.sh');
    const billPass = r4.ephemeralCredentials!.apps!.find(
      (a) => a.id === 'billing',
    )!.password;
    const metPass = r4.ephemeralCredentials!.apps!.find(
      (a) => a.id === 'metrics',
    )!.password;
    const multiRun = spawnSync('bash', [patchPath4], {
      input: `billu:${billPass}\nmetricro:${metPass}\n`,
      encoding: 'utf8',
      env: { ...process.env, PATH: `${binDir}:${process.env.PATH ?? ''}` },
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 25_000,
    });
    expect(multiRun.status).toBe(0);
    const multiPatch = JSON.parse(readFileSync(capturedPatch, 'utf8')) as {
      data: { 'users.acl': string };
    };
    const multiAcl = Buffer.from(
      multiPatch.data['users.acl'],
      'base64',
    ).toString('utf8');
    expect(multiAcl).toContain(`user billu on >${billPass} resetkeys ~bill:*`);
    expect(multiAcl).toContain(
      `user metricro on >${metPass} resetkeys ~m:* resetchannels &m:* +@read`,
    );
  }, 45_000);
});

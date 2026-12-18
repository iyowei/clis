import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
if (
  !existsSync(join(root, 'dist/index.js')) ||
  !existsSync(join(root, 'dist/index.d.ts'))
) {
  process.stderr.write('Missing dist build outputs\n');
  process.exit(1);
}

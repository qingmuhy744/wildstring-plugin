import { createHash } from 'node:crypto';
import { copyFileSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';

const output = 'artifacts/source-plugins';
mkdirSync(output, { recursive: true });
const entries = readdirSync('plugins/wasm', { withFileTypes: true })
  .filter(d => d.isDirectory() && !d.name.startsWith('.'))
  .map(({ name }) => {
    const base = 'plugins/wasm/' + name;
    const { id, version, api_version, runtime } = JSON.parse(readFileSync(base + '/manifest.json'));
    const filename = 'wildstring-' + id + '-api' + api_version + '-' + version + '.zip';
    copyFileSync(base + '/dist/' + filename, output + '/' + filename);
    const sha256 = checksum(filename);
    return { id, api_version, runtime, version, filename, sha256 };
  }).sort((a,b) => a.id.localeCompare(b.id));

function checksum(file) {
  return createHash('sha256').update(readFileSync(output + '/' + file)).digest('hex');
}

writeFileSync(output + '/manifest-index.json', JSON.stringify(entries, null, 2) + '\n');
const checks = entries.map(p => p.sha256 + '  ' + p.filename);
checks.push(checksum('manifest-index.json') + '  manifest-index.json');
writeFileSync(output + '/SHA256SUMS', checks.join('\n') + '\n');

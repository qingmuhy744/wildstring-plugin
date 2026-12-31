import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { closeSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { WASI } from 'node:wasi';

// Exercise the published ZIP, including its manifest and WASI entrypoint.
// Only this in-memory callback services http_fetch. No sockets or mounts.
export function loadPlugin(t, id, wallTime) {
  const hosts = {
    netease: ['music.163.com', 'interface.music.163.com'],
    kugou: ['gateway.kugou.com', 'lyrics.kugou.com', 'login-user.kugou.com'],
    qqmusic: [
      'u.y.qq.com', 'ssl.ptlogin2.qq.com', 'ptlogin2.y.qq.com',
      'ssl.ptlogin2.graph.qq.com', 'graph.qq.com', 'y.qq.com',
    ],
  }[id];
  const root = fileURLToPath(new URL(`../plugins/wasm/${id}/`, import.meta.url));
  const source = JSON.parse(readFileSync(join(root, 'manifest.json'), 'utf8'));
  const zip = join(root, 'dist', `wildstring-${id}-api${source.api_version}-${source.version}.zip`);
  const entry = name => execFileSync('unzip', ['-p', zip, name], { maxBuffer: 32 << 20 });
  const manifest = JSON.parse(entry('manifest.json'));
  assert.deepEqual(manifest, source);
  assert.equal(manifest.id, id);
  assert.equal(manifest.api_version, 3);
  assert.equal(manifest.runtime, 'wasm');
  assert.equal(manifest.entrypoint, 'plugin.wasm');
  assert.deepEqual(manifest.network.allow_hosts.toSorted(), hosts.toSorted());
  assert.deepEqual(manifest.capabilities.toSorted(), ['lyrics', 'metadata', 'qr_login']);
  assert.equal(manifest.request_pacing, true);
  const module = new WebAssembly.Module(entry(manifest.entrypoint));
  const dir = mkdtempSync(join(tmpdir(), 'wildstring-wasi-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const input = join(dir, 'request');
  const output = join(dir, 'response');

  return function call(method, value, steps = [], secrets = { cookie: 'fixture=synthetic' }) {
    writeFileSync(input, JSON.stringify({ method, value, secrets }));
    const stdin = openSync(input, 'r');
    const stdout = openSync(output, 'w');
    let index = 0;
    try {
      const wasi = new WASI({ version: 'preview1', stdin, stdout, returnOnExit: true });
      function http_fetch(ptr, length, outPtr, outLen) {
        const { memory, ws_alloc } = instance.exports;
        const request = JSON.parse(Buffer.from(memory.buffer, ptr, length));
        const url = new URL(request.url);
        assert.equal(url.protocol, 'https:');
        assert.ok(hosts.includes(url.host), 'unexpected request host');
        const step = steps[index++];
        assert.ok(step, 'unexpected extra request');
        assert.equal(`${request.method} ${url.host}${url.pathname}`, step.route);
        assert.equal(request.no_redirect ?? false, step.noRedirect ?? false, 'unexpected redirect policy');
        if (method.startsWith('auth_qr_')) {
          assert.ok(!JSON.stringify(request).includes('fixture=synthetic'), 'login reused configured credentials');
        }
        if (step.error) return step.error;
        step.check?.(url, Buffer.from(request.body_base64, 'base64').toString(), request.headers);
        const bytes = Buffer.from(JSON.stringify({
          status: step.status ?? 200,
          headers: { 'content-type': 'application/json', ...step.headers },
          body_base64: Buffer.from(step.rawBody ?? JSON.stringify(step.body) ?? '').toString('base64'),
        }));
        const address = ws_alloc(bytes.length);
        assert.notEqual(address, 0);
        // Allocation can grow memory and detach a prior view.
        const view = new DataView(memory.buffer);
        new Uint8Array(memory.buffer, address, bytes.length).set(bytes);
        view.setUint32(outPtr, address, true);
        view.setUint32(outLen, bytes.length, true);
        return 0;
      }
      const imports = wasi.getImportObject();
      if (wallTime !== undefined) {
        const clock = imports.wasi_snapshot_preview1.clock_time_get;
        imports.wasi_snapshot_preview1.clock_time_get = (id, precision, ptr) => {
          if (id !== 0) return clock(id, precision, ptr);
          const memory = new DataView(instance.exports.memory.buffer);
          memory.setBigUint64(ptr, BigInt(wallTime) * 1_000_000_000n, true);
          return 0;
        };
      }
      const instance = new WebAssembly.Instance(module, {
        ...imports,
        wildstring: { http_fetch },
      });
      assert.equal(typeof instance.exports.ws_alloc, 'function');
      assert.equal(wasi.start(instance), 0);
      assert.ok(instance.exports.memory.buffer.byteLength <= 16 << 20, 'exceeded the host memory limit');
    } finally {
      closeSync(stdin);
      closeSync(stdout);
    }
    assert.equal(index, steps.length, 'missing upstream request');
    return JSON.parse(readFileSync(output, 'utf8'));
  };
}

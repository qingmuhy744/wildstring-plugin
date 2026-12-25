import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { closeSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { WASI } from 'node:wasi';

// Exercise the published ZIP, including its manifest and WASI entrypoint.
// Only this in-memory callback services http_fetch. No sockets or mounts.
function loadPlugin(t, id, hosts) {
  const root = fileURLToPath(new URL(`../plugins/wasm/${id}/`, import.meta.url));
  const source = JSON.parse(readFileSync(join(root, 'manifest.json'), 'utf8'));
  const zip = join(root, 'dist', `wildstring-${id}-${source.version}.zip`);
  const entry = name => execFileSync('unzip', ['-p', zip, name], { maxBuffer: 32 << 20 });
  const manifest = JSON.parse(entry('manifest.json'));
  assert.deepEqual(manifest, source);
  assert.equal(manifest.id, id);
  assert.equal(manifest.api_version, 3);
  assert.equal(manifest.runtime, 'wasm');
  assert.equal(manifest.entrypoint, 'plugin.wasm');
  assert.deepEqual(manifest.network.allow_hosts.toSorted(), hosts.toSorted());
  assert.deepEqual(manifest.capabilities.toSorted(), ['lyrics', 'metadata']);
  assert.equal(manifest.request_pacing, true);
  const module = new WebAssembly.Module(entry(manifest.entrypoint));
  const dir = mkdtempSync(join(tmpdir(), 'wildstring-wasi-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const input = join(dir, 'request');
  const output = join(dir, 'response');

  return function call(method, value, steps = []) {
    writeFileSync(input, JSON.stringify({ method, value, secrets: { cookie: 'fixture=synthetic' } }));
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
        if (step.error) return step.error;
        step.check?.(url, Buffer.from(request.body_base64, 'base64').toString());
        const bytes = Buffer.from(JSON.stringify({
          status: step.status ?? 200,
          headers: { 'content-type': 'application/json' },
          body_base64: Buffer.from(JSON.stringify(step.body)).toString('base64'),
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
      const instance = new WebAssembly.Instance(module, {
        ...wasi.getImportObject(),
        wildstring: { http_fetch },
      });
      assert.equal(typeof instance.exports.ws_alloc, 'function');
      assert.equal(wasi.start(instance), 0);
    } finally {
      closeSync(stdin);
      closeSync(stdout);
    }
    assert.equal(index, steps.length, 'missing upstream request');
    return JSON.parse(readFileSync(output, 'utf8'));
  };
}

function checkCommon(call, route) {
  assert.deepEqual(call('ping', null), { value: 'pong' });
  assert.deepEqual(call('search', '  '), { value: [] });
  assert.deepEqual(call('search', 'fixture', [{ route, error: -2 }]), {
    error: 'source_plugin_endpoint_rejected',
  });
  assert.deepEqual(call('search', 'fixture', [{ route, status: 429, body: {} }]), {
    error: 'source_plugin_rate_limited',
  });
}

test('NetEase WASM v3 returns candidates, release details and timed lyric layers', t => {
  const call = loadPlugin(t, 'netease', ['music.163.com', 'interface.music.163.com']);
  const search = 'POST interface.music.163.com/eapi/cloudsearch/pc';
  const lyrics = 'POST interface.music.163.com/eapi/song/lyric/v1';
  checkCommon(call, search);
  const song = {
    id: 123456, name: 'Scan fixture', ar: [{ name: 'Test Artist' }],
    al: { id: 999, name: 'Test Album' }, dt: 60000,
  };
  const { value: candidates } = call('search', 'Scan fixture Test Artist', [{
    route: search,
    check: (_, body) => assert.ok(body.startsWith('params=')),
    body: { code: 200, result: { songs: [{ ...song, name: '<b>Scan fixture</b>' }] } },
  }]);
  assert.deepEqual(candidates, [{
    id: '123456', title: 'Scan fixture', artists: ['Test Artist'], album: 'Test Album',
    duration_ms: 60000, release_id: '999', source_url: 'https://music.163.com/song?id=123456',
  }]);
  const checkForm = (_, body) => {
    const form = new URLSearchParams(body);
    assert.ok(form.get('params'));
    assert.ok(form.get('encSecKey'));
  };
  const cover = 'https://p1.music.126.net/cover.jpg';
  const { value: metadata } = call('metadata', { candidates, include_release: true }, [
    {
      route: 'POST music.163.com/weapi/v3/song/detail',
      check: checkForm,
      body: { code: 200, songs: [{ ...song, no: 2, cd: '1' }] },
    },
    {
      route: 'POST music.163.com/weapi/v1/album/999',
      check: checkForm,
      body: { code: 200, album: { id: 999, name: 'Test Album Deluxe', publishTime: 1704067200000, picUrl: cover } },
    },
  ]);
  assert.equal(metadata.length, 1);
  assert.equal(metadata[0].fields.album, 'Test Album Deluxe');
  assert.equal(metadata[0].fields.release_date, '2024-01-01');
  assert.equal(metadata[0].fields.track_number, 2);
  assert.equal(metadata[0].fields.disc_number, 1);
  assert.equal(metadata[0].cover_url, cover);

  const original = '[1000,2000](1000,500,0)可核对的(1500,500,0)合成歌词';
  const translation = '[00:01.00]Verifiable synthetic lyrics';
  const romanization = '[00:01.00]ke he dui de he cheng ge ci';
  assert.deepEqual(call('lyrics', candidates[0], [{
    route: lyrics,
    body: {
      code: 200, yrc: { lyric: original }, lrc: { lyric: '[00:01.00]合成歌词' },
      ytlrc: { lyric: translation }, yromalrc: { lyric: romanization },
    },
  }]), { value: { format: 'yrc', original, translation, romanization } });
  assert.deepEqual(call('lyrics', candidates[0], [{ route: lyrics, body: { code: 200 } }]), { value: null });
});

test('KuGou WASM v3 carries the selected song through metadata and lyric download', t => {
  const call = loadPlugin(t, 'kugou', ['gateway.kugou.com', 'lyrics.kugou.com']);
  const search = 'GET gateway.kugou.com/v2/search/song';
  const lyrics = 'GET lyrics.kugou.com/v1/search';
  const checkSigned = url => assert.ok(url.searchParams.get('signature'));
  checkCommon(call, search);
  const { value: candidates } = call('search', '合成歌曲', [{
    route: search,
    check: checkSigned,
    body: { error_code: 0, data: { lists: [{
      MixSongID: '555111', SongName: '合成歌曲', SingerName: '甲、乙', AlbumName: '测试专辑',
      AlbumID: '888', Duration: 180, FileHash: 'ABCD1234',
    }] } },
  }]);
  assert.equal(candidates.length, 1);
  assert.equal(candidates[0].id, '555111');
  assert.equal(candidates[0].duration_ms, 180000);
  assert.deepEqual(candidates[0].artists, ['甲', '乙']);
  const { value: metadata } = call('metadata', { candidates, include_release: true }, [{
    route: 'POST gateway.kugou.com/kmr/v2/audio',
    check: checkSigned,
    body: { error_code: 0, data: [{
      album_audio_id: 555111,
      base: { audio_name: '合成歌曲', duration: 180, hash: 'ABCD1234' },
      album_info: {
        album_id: 888, album_name: '测试专辑完整版', publish_date: '2024-02-03 00:00:00',
        sizable_cover: 'https://imge.kugou.com/stdmusic/{size}/c.jpg',
      },
      authors: [{ base: { author_name: '甲' } }, { base: { author_name: '乙' } }],
    }] },
  }]);
  assert.equal(metadata.length, 1);
  assert.equal(metadata[0].fields.release_date, '2024-02-03');
  assert.equal(metadata[0].cover_url, 'https://imge.kugou.com/stdmusic/500/c.jpg');
  const original = '[00:01.00]酷狗测试歌词';
  assert.deepEqual(call('lyrics', candidates[0], [
    {
      route: lyrics,
      check(url) {
        assert.equal(url.searchParams.get('hash'), 'ABCD1234');
        assert.equal(url.searchParams.get('duration'), '180000');
      },
      body: { candidates: [{ id: '777', accesskey: 'fixture' }] },
    },
    {
      route: 'GET lyrics.kugou.com/download',
      check: url => assert.equal(url.searchParams.get('id'), '777'),
      body: { contenttype: 1, content: Buffer.from(original).toString('base64') },
    },
  ]), { value: { format: 'lrc', original, translation: '', romanization: '' } });
  assert.deepEqual(call('lyrics', candidates[0], [{ route: lyrics, body: { candidates: [] } }]), { value: null });
});

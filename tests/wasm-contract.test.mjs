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
  const zip = join(root, 'dist', `wildstring-${id}-api${source.api_version}-${source.version}.zip`);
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
        step.check?.(url, Buffer.from(request.body_base64, 'base64').toString(), request.headers);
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

test('QQ Music WASM v3 preserves batch slots, shares album lookups and reads web lyrics', t => {
  const call = loadPlugin(t, 'qqmusic', ['u.y.qq.com']);
  const route = 'POST u.y.qq.com/cgi-bin/musicu.fcg';
  checkCommon(call, route);
  const song = {
    mid: 'fixtureA', title: '<b>合成</b>样本', singer: [{ singerName: '甲' }, { name: '乙' }],
    album: { albumMid: 'album1', albumName: '测试专辑' }, interval: '123',
  };
  const { value: candidates } = call('search', '  合成样本  ', [{
    route,
    check(_, body, headers) {
      assert.equal(headers.Cookie, 'fixture=synthetic');
      const { req_0: request } = JSON.parse(body);
      assert.equal(request.method, 'DoSearchForQQMusicDesktop');
      assert.equal(request.param.query, '合成样本');
      assert.equal(request.param.num_per_page, 3);
    },
    body: { code: 0, req_0: { code: 0, data: { body: { song: { list: [song] } } } } },
  }]);
  assert.deepEqual(candidates, [{
    id: 'fixtureA', title: '合成样本', artists: ['甲', '乙'], album: '测试专辑',
    duration_ms: 123000, release_id: 'album1', source_url: 'https://y.qq.com/n/ryqq/songDetail/fixtureA',
  }]);

  const batch = [...candidates, { id: 'missing' }, { id: '123' }];
  const detail = {
    route,
    check(_, body) {
      const { req_0: first, req_1: second, req_2: third } = JSON.parse(body);
      assert.equal(first.method, 'get_song_detail_yqq');
      assert.deepEqual(first.param, { song_mid: 'fixtureA' });
      assert.deepEqual(second.param, { song_mid: 'missing' });
      assert.deepEqual(third.param, { song_id: 123 });
    },
    body: {
      code: 0,
      req_0: { code: 0, data: { track_info: { ...song, index_cd: 1, index_album: '2' } } },
      req_1: { code: 404 },
      req_2: { code: 0, data: { track_info: { ...song, mid: 'fixtureB', title: '另一首样本' } } },
    },
  };
  const { value: shallow } = call('metadata', { candidates: batch, include_release: false }, [detail]);
  assert.deepEqual(shallow.map(item => item.id), ['fixtureA', '123']);
  assert.equal(shallow[1].title, '另一首样本');
  assert.equal(shallow[0].cover_url, null);
  const { value: full } = call('metadata', { candidates: batch, include_release: true }, [
    detail, {
      route,
      check(_, body) {
        const { req_0: request, req_1: duplicate } = JSON.parse(body);
        assert.equal(request.method, 'GetAlbumDetail');
        assert.deepEqual(request.param, { albumMId: 'album1' });
        assert.equal(duplicate, undefined);
      },
      body: { code: 0, req_0: { code: 0, data: {
        basicInfo: { albumName: '完整版本', publishDate: '2025-02-03', genre: '测试流派' },
        company: { name: '测试厂牌' },
      } } },
    },
  ]);
  assert.deepEqual(full[0].fields, {
    title: '合成样本', artists: ['甲', '乙'], album: '完整版本', release_date: '2025-02-03',
    genres: ['测试流派'], track_number: 2, disc_number: 1,
  });
  assert.equal(full[1].raw.album.company.name, '测试厂牌');
  assert.equal(full[1].cover_url, 'https://y.gtimg.cn/music/photo_new/T002R500x500M000album1.jpg');
  assert.deepEqual(call('metadata', { candidates: batch, include_release: false }, [{
    route, body: { ...detail.body, req_1: { code: 2001 } },
  }]), { error: 'source_plugin_rate_limited' });

  const original = '[00:01.00]合成测试';
  const translation = '[00:01.00]Synthetic test';
  const romanization = '[00:01.00]he cheng ce shi';
  const lyrics = data => call('lyrics', candidates[0], [{
    route,
    check(_, body) {
      const { req_0: request } = JSON.parse(body);
      assert.equal(request.method, 'GetPlayLyricInfo');
      assert.equal(request.param.songMid, 'fixtureA');
      assert.equal(request.param.trans, 1);
      assert.equal(request.param.roma, 1);
    },
    body: { code: 0, req_0: { code: 0, data } },
  }]);
  assert.deepEqual(lyrics({
    lyric: Buffer.from(original).toString('base64'), trans: translation, roma: romanization,
  }), { value: { format: 'lrc', original, translation, romanization } });
  const words = '[1000,1000]样(1000,500)本(1500,500)';
  assert.deepEqual(lyrics({ lyric: words }), {
    value: { format: 'qrc', original: words, translation: '', romanization: '' },
  });
  assert.deepEqual(lyrics({}), { value: null });
  assert.deepEqual(lyrics({ lyric: 'deadbeef'.repeat(8) }), { value: null });
});

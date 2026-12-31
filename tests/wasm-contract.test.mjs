import assert from 'node:assert/strict';
import { test } from 'node:test';
import { loadPlugin } from './helpers.mjs';
import './kugou-auth.mjs';
import './qqmusic-auth.mjs';

test('NetEase WASM v3 returns candidates, release details and timed lyric layers', t => {
  const call = loadPlugin(t, 'netease');
  const search = 'POST interface.music.163.com/eapi/cloudsearch/pc';
  const lyrics = 'POST interface.music.163.com/eapi/song/lyric/v1';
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
  assert.deepEqual(call('lyrics', candidates[0], [{ route: lyrics, body: { code: 200, nolyric: true } }]), { value: null });
});

test('KuGou WASM v3 carries the selected song through metadata and lyric download', t => {
  const call = loadPlugin(t, 'kugou');
  const search = 'GET gateway.kugou.com/v2/search/song';
  const lyrics = 'GET lyrics.kugou.com/v1/search';
  const checkSigned = url => assert.ok(url.searchParams.get('signature'));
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
  assert.equal(metadata[0].cover_url, 'https://imge.kugou.com/stdmusic/800/c.jpg');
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
  const call = loadPlugin(t, 'qqmusic');
  const route = 'POST u.y.qq.com/cgi-bin/musicu.fcg';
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
      assert.equal(request.param.num_per_page, 8);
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
  assert.equal(full[1].cover_url, 'https://y.gtimg.cn/music/photo_new/T002R800x800M000album1.jpg');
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
  assert.deepEqual(lyrics({}), { error: 'source_plugin_invalid_response' });
  assert.deepEqual(lyrics({ lyric: 'deadbeef'.repeat(8) }), { value: null });
});

test('NetEase QR authorization keeps the session private and requires a confirmed MUSIC_U', t => {
  const call = loadPlugin(t, 'netease');
  const start = 'POST music.163.com/weapi/login/qrcode/unikey';
  const poll = 'POST music.163.com/weapi/login/qrcode/client/login';
  const unikey = 'synthetic+key=';
  const session = { unikey };
  const check = (_, body) => {
    const form = new URLSearchParams(body);
    assert.ok(form.get('params'));
    assert.ok(form.get('encSecKey'));
  };
  assert.deepEqual(call('auth_qr_start', null, [{ route: start, check, body: { code: 200, unikey } }]), {
    value: {
      qr_url: 'https://music.163.com/login?codekey=synthetic%2Bkey%3D',
      session, expires_in: 180, hint: '请打开网易云音乐手机 App 扫码确认登录',
    },
  });
  const read = (body, headers) => call('auth_qr_poll', { session }, [{ route: poll, check, body, headers }]);
  for (const [code, status] of [[801, 'waiting'], ['802', 'scanned'], [800, 'expired']]) {
    assert.deepEqual(read({ code, message: '请登录' }, { 'set-cookie': 'MUSIC_U=unconfirmed' }), { value: { status } });
  }
  const authorized = { value: { status: 'authorized', secrets: { cookie: 'MUSIC_U=test==; __csrf=fixture' } } };
  assert.deepEqual(read({ code: 803 }, {
    'set-cookie-lines': 'MUSIC_U=test==; Path=/; HttpOnly\n__csrf=fixture; Secure\nother=ignored',
    'set-cookie': 'MUSIC_U=old',
  }), authorized);
  assert.deepEqual(read({ code: '803' }, {
    'set-cookie': 'MUSIC_U=test==; Domain=.music.163.com; __csrf=fixture; Path=/',
  }), authorized);
  assert.deepEqual(read({ code: 803, cookie: 'MUSIC_U=test==; __csrf=fixture' }), authorized);
  assert.deepEqual(read({ code: 803 }, { 'set-cookie': '__csrf=alone' }), { error: 'source_plugin_auth_failed' });
  assert.deepEqual(read({ code: -447 }), { error: 'source_plugin_rate_limited' });
  assert.deepEqual(call('auth_qr_poll', { session: {} }), { error: 'source_plugin_invalid_response' });
  assert.deepEqual(call('auth_qr_start', null, [{ route: start, body: { code: 200 } }]), {
    error: 'source_plugin_invalid_response',
  });
});

test('The host can reuse each authorized cookie on a fresh search instance', t => {
  const netease = loadPlugin(t, 'netease');
  const kugou = loadPlugin(t, 'kugou');
  const qqmusic = loadPlugin(t, 'qqmusic');
  assert.deepEqual(netease('search', 'test', [{
    route: 'POST interface.music.163.com/eapi/cloudsearch/pc',
    check(_, __, headers) {
      assert.ok(headers.Cookie.split('; ').includes('MUSIC_U=test+%2F=='));
      assert.ok(headers.Cookie.split('; ').includes('__csrf=fixture'));
    },
    body: { code: 200, result: { songs: [] } },
  }], { cookie: 'MUSIC_U=test+%2F==; __csrf=fixture' }), { value: [] });
  assert.deepEqual(kugou('search', 'test', [{
    route: 'GET gateway.kugou.com/v2/search/song',
    check(url) {
      assert.equal(url.searchParams.get('token'), 'fixture=');
      assert.equal(url.searchParams.get('userid'), '42');
    },
    body: { status: 1, data: { lists: [] } },
  }], { cookie: 'token=fixture=; userid=42' }), { value: [] });
  assert.deepEqual(qqmusic('search', 'test', [{
    route: 'POST u.y.qq.com/cgi-bin/musicu.fcg',
    check: (_, __, headers) => assert.equal(headers.Cookie, 'uin=42; qm_keyst=fixture'),
    body: { code: 0, req_0: { code: 0, data: { body: { item_song: [] } } } },
  }], { cookie: 'uin=42; qm_keyst=fixture' }), { value: [] });
});

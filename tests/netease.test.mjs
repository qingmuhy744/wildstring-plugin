import assert from 'node:assert/strict';
import { test } from 'node:test';
import { loadPlugin } from './helpers.mjs';

const netease = t => loadPlugin(t, 'netease');
const search = 'POST interface.music.163.com/eapi/cloudsearch/pc';
const detail = 'POST music.163.com/weapi/v3/song/detail';
const album = 'POST music.163.com/weapi/v1/album/27';
const lyrics = 'POST interface.music.163.com/eapi/song/lyric/v1';
const invalid = { error: 'source_plugin_invalid_response' };

test('NetEase distinguishes empty searches from rejection, rate limits and malformed results', t => {
  const call = netease(t);
  const query = step => call('search', 'fixture', [{ route: search, ...step }]);
  for (const result of [{ songs: [] }, { songCount: '0' }]) {
    assert.deepEqual(query({ body: { code: 200, result } }), { value: [] });
  }
  for (const body of [[], {}, { code: 'bad' }, { result: {} }, { result: { songs: {} } },
    { result: { songs: [{ id: 'bad', name: 'fixture' }] } }]) {
    assert.deepEqual(query({ body }), invalid);
  }
  assert.deepEqual(query({ rawBody: '<html>not json</html>' }), invalid);
  for (const body of [{ code: -460 }, { code: '-462' }, { error_code: '429' }, { msg: '请求过于频繁' }]) {
    assert.deepEqual(query({ body }), { error: 'source_plugin_rate_limited' });
  }
  assert.deepEqual(query({ body: { code: 301 } }), { error: 'source_plugin_auth_failed' });
  assert.deepEqual(query({ status: 403, rawBody: 'Forbidden' }), { error: 'source_plugin_auth_failed' });
  assert.deepEqual(query({ status: 503, rawBody: '' }), { error: 'source_plugin_upstream_error' });
  assert.deepEqual(query({ body: { code: 200, message: '需要安全验证' } }), { error: 'source_plugin_upstream_error' });
});

test('NetEase keeps the first eight search results in order', t => {
  const call = netease(t);
  const songs = Array.from({ length: 9 }, (_, i) => ({ id: i + 1, name: `样本${i + 1}` }));
  const { value } = call('search', '样本', [{ route: search, body: { code: 200, result: { songs } } }]);
  assert.deepEqual(value.map(song => song.id), ['1', '2', '3', '4', '5', '6', '7', '8']);
});

test('NetEase cleans search metadata and shares release lookups in candidate order', t => {
  const call = netease(t);
  const first = {
    id: 11, name: '<em>测试</em> &amp; &#x6837;本', ar: [], dt: 0, duration: '61234',
    artists: [{ name: '甲' }, { name: '' }, { name: ' 甲 ' }, { name: '乙 &amp; 丙' }],
    al: null, album: { id: '27', name: '初版' },
  };
  const second = { id: '12', name: '样本二', ar: [{ name: '丁' }], al: { id: 27, name: '初版' } };
  const { value: candidates } = call('search', '测试', [{
    route: search, body: { code: '200', result: { songs: [first, second] } },
  }]);
  assert.deepEqual(candidates[0], {
    id: '11', title: '测试 & 样本', artists: ['甲', '乙 & 丙'], album: '初版', duration_ms: 61234,
    release_id: '27', source_url: 'https://music.163.com/song?id=11',
  });
  const request = { candidates: [...candidates, { id: '13' }, candidates[0]] };
  const songs = [
    { ...second, no: -1, cd: '0' },
    { ...first, duration: null, no: '02', cd: '1' },
    { id: 99, name: 'not requested', al: { id: 99 } },
  ];
  const lookup = { route: detail, body: { code: 200, songs } };
  const { value: shallow } = call('metadata', request, [lookup]);
  assert.deepEqual(shallow.map(item => item.id), ['11', '12']);
  assert.equal(shallow[0].cover_url, null);
  assert.equal(shallow[0].duration_ms, 61234);
  assert.deepEqual(shallow[1].fields, { title: '样本二', artists: ['丁'], album: '初版' });

  const release = {
    id: 27, name: '新版 &amp; 合集', publishTime: '1704038400000',
    picUrl: 'http://p1.music.126.net/full.jpg?param=90y90&v=1',
  };
  const { value: metadata } = call('metadata', { ...request, include_release: true }, [
    lookup, { route: album, body: { code: 200, album: release } },
  ]);
  assert.deepEqual(metadata[0].fields, {
    title: '测试 & 样本', artists: ['甲', '乙 & 丙'], album: '新版 & 合集',
    release_date: '2024-01-01', track_number: 2, disc_number: 1,
  });
  assert.equal(metadata[1].cover_url, 'https://p1.music.126.net/full.jpg?v=1');
  assert.deepEqual(metadata[1].raw.album, release);
});

test('NetEase propagates detail and album failures without hiding them as missing songs', t => {
  const call = netease(t);
  const request = { candidates: [{ id: '11' }], include_release: true };
  assert.deepEqual(call('metadata', { candidates: [{ id: 'bad' }] }), invalid);
  const lookup = body => ({ route: detail, body });
  const song = { id: 11, name: '样本', ar: [{ name: '甲' }] };
  assert.deepEqual(call('metadata', request, [lookup({ songs: [] })]), { value: [] });
  assert.deepEqual(call('metadata', request, [lookup({ songs: null })]), invalid);
  const single = call('metadata', request, [lookup({ songs: [song] })]);
  assert.deepEqual(single.value[0].fields, { title: '样本', artists: ['甲'] });

  const withRelease = step => call('metadata', request, [
    lookup({ songs: [{ ...song, al: { id: 27 } }] }), { route: album, ...step },
  ]);
  for (const body of [{}, { album: [] }, { album: {} }, { album: { id: 99 } }]) {
    assert.deepEqual(withRelease({ body }), invalid);
  }
  assert.deepEqual(withRelease({ error: -3 }), { error: 'source_plugin_timeout' });
  assert.deepEqual(withRelease({ body: { code: 403 } }), { error: 'source_plugin_auth_failed' });
  assert.deepEqual(withRelease({ body: { code: -447 } }), { error: 'source_plugin_rate_limited' });
  assert.deepEqual(withRelease({ body: { code: 500 } }), { error: 'source_plugin_upstream_error' });
});

test('NetEase pairs each original with its own translation and romanization, falling back per layer', t => {
  const call = netease(t);
  const read = body => call('lyrics', { id: '11' }, [{ route: lyrics, body: { code: 200, ...body } }]);
  const credits = '{"t":0,"c":[{"tx":"fixture"}]}';
  const original = '[1000,1000](1000,500,0)样(1500,500,0)本';
  const layers = {
    lrc: { lyric: '[00:02.00]样本' }, tlyric: { lyric: '[00:02.00]line' }, romalrc: { lyric: '[00:02.00]line sound' },
    ytlrc: { lyric: '[00:01.00]word' }, yromalrc: { lyric: '[00:01.00]word sound' },
  };
  assert.deepEqual(read({ ...layers, yrc: { lyric: credits + '\n' + original } }), {
    value: { format: 'yrc', original, translation: layers.ytlrc.lyric, romanization: layers.yromalrc.lyric },
  });
  assert.deepEqual(read({ ...layers, yrc: { lyric: credits } }), {
    value: { format: 'lrc', original: layers.lrc.lyric, translation: layers.tlyric.lyric, romanization: layers.romalrc.lyric },
  });
  assert.deepEqual(read({ ...layers, yrc: { lyric: original }, ytlrc: { lyric: '  ' } }).value.translation, layers.tlyric.lyric);
  assert.deepEqual(read({ lrc: { lyric: '[offset:250]\n[00:01.250]A &amp; B' } }).value.original, '[00:01.000]A & B');
  assert.deepEqual(read({ yrc: { lyric: '[offset:-100]\n' + original } }).value.original,
    '[1100,1000](1100,500,0)样(1600,500,0)本');
  for (const body of [
    { uncollected: true }, { lrc: { lyric: '' } }, { lrc: { lyric: '[00:00.00]纯音乐，请欣赏' } },
    { yrc: { lyric: credits + '\n[0,1000](0,500,0)纯音乐(500,500,0)请欣赏' } },
  ]) {
    assert.deepEqual(read(body), { value: null });
  }
  for (const body of [{}, { lrc: 'bad' }, { yrc: { lyric: 123 } }, { yrc: { lyric: 'bad timing' } }]) {
    assert.deepEqual(read(body), invalid);
  }
});

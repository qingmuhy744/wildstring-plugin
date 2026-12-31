import assert from 'node:assert/strict';
import { test } from 'node:test';
import { loadPlugin } from './helpers.mjs';

const qqmusic = t => loadPlugin(t, 'qqmusic');
const route = 'POST u.y.qq.com/cgi-bin/musicu.fcg';
const reply = data => ({ route, body: { code: 0, req_0: { code: 0, data } } });
const invalid = { error: 'source_plugin_invalid_response' };
const limited = { error: 'source_plugin_rate_limited' };
const auth = { error: 'source_plugin_auth_failed' };
const upstream = { error: 'source_plugin_upstream_error' };

test('QQ Music requests eight songs and limits excess results in upstream order', t => {
  const call = qqmusic(t);
  const list = Array.from({ length: 10 }, (_, i) => ({ mid: 'song' + i, title: '样本' + i }));
  const { value } = call('search', '样本', [{
    ...reply({ body: { song: { list } } }),
    check: (_, body) => assert.equal(JSON.parse(body).req_0.param.num_per_page, 8),
  }]);
  assert.deepEqual(value.map(item => item.id), list.slice(0, 8).map(song => song.mid));
});

test('QQ Music separates genuine misses from HTTP failures and invalid search responses', t => {
  const call = qqmusic(t);
  const query = step => call('search', 'fixture', [{ route, ...step }]);
  for (const body of [{ song: { list: [] } }, { item_song: [] }]) {
    assert.deepEqual(query(reply({ body })), { value: [] });
  }
  assert.deepEqual(query({ status: 401, rawBody: 'Forbidden' }), auth);
  assert.deepEqual(query({ status: 502, rawBody: 'Bad gateway' }), upstream);
  assert.deepEqual(query({ rawBody: '<html>not json</html>' }), invalid);
  assert.deepEqual(query({ body: { code: '2001' } }), limited);
  assert.deepEqual(query({ body: { code: -6 } }), auth);
  assert.deepEqual(query({ body: { code: 104604 } }), limited);
  assert.deepEqual(query({ body: { code: 104401 } }), auth);
  assert.deepEqual(query({ body: { code: 500 } }), upstream);
  assert.deepEqual(query({ body: { code: 0, message: '需要安全验证' } }), upstream);
  for (const body of [[], {}, { code: true }, { req_0: null }, { req_0: { code: 'bad' } },
    { req_0: { data: [] } }]) {
    assert.deepEqual(query({ body }), invalid);
  }
  for (const body of [{}, { song: { list: {} } }, { item_song: [null] }, { item_song: [{ mid: 'a' }] }]) {
    assert.deepEqual(query(reply({ body })), invalid);
  }
});

test('QQ Music propagates failed song and release slots while preserving 404 positions', t => {
  const call = qqmusic(t);
  const request = { candidates: [{ id: 'a' }, { id: 'b' }], include_release: true };
  const slot = mid => ({ code: '0', data: { track_info: { title: mid, album: { mid, name: mid } } } });
  const batch = (first, second) => ({ route, body: { code: '0', req_0: first, req_1: second } });
  const missing = { code: '404' };
  const detail = batch(slot('a'), slot('b'));
  const release = { data: { basicInfo: { albumName: '新版' } } };
  assert.deepEqual(call('metadata', request, [batch(missing, missing)]), { value: [] });
  assert.deepEqual(call('metadata', request, [detail, batch(release, { data: { basicInfo: {} } })]), invalid);
  const { value } = call('metadata', request, [detail, batch(missing, release)]);
  assert.deepEqual(value.map(item => [item.id, item.fields.album]), [['a', 'a'], ['b', '新版']]);
  for (const [failure, expected] of [
    [undefined, invalid], [{ data: {} }, invalid], [{ code: 403 }, auth], [{ code: 500 }, upstream],
    [{ code: '429' }, limited], [{ code: 0, msg: '请求过于频繁' }, limited],
    [{ code: 0, message: '请登录' }, auth], [{ code: 0, errmsg: '风控' }, upstream],
  ]) {
    assert.deepEqual(call('metadata', request, [batch(slot('a'), failure)]), expected);
    assert.deepEqual(call('metadata', request, [detail, batch(release, failure)]), expected);
  }
  assert.deepEqual(call('metadata', request, [batch({ code: 500 }, { code: 2001, msg: '请稍后再试' })]), limited);
});

test('QQ Music cleans credits, matches the release and retains a known duration', t => {
  const call = qqmusic(t);
  const song = {
    mid: 'sample', name: '<em>样本</em> &amp; &#x4e59;', interval: '61',
    singer: [{ singer_name: ' 甲 ' }, { name: '<b>甲</b>' }, {}, { singerName: '乙 &amp; 丙' }],
    album: { albumMID: 'edition', name: '初版' },
  };
  const { value: candidates } = call('search', '样本', [reply({ body: { item_song: [song] } })]);
  assert.deepEqual(candidates, [{
    id: 'sample', title: '样本 & 乙', artists: ['甲', '乙 & 丙'], album: '初版',
    duration_ms: 61000, release_id: 'edition', source_url: 'https://y.qq.com/n/ryqq/songDetail/sample',
  }]);
  const request = { candidates, include_release: true };
  const track = { ...song, interval: 0, index_album: '02', index_cd: ' 1 ', time_public: '2021-03-01' };
  const { value: [full] } = call('metadata', request, [
    reply({ track_info: track }),
    reply({
      basicInfo: { albumName: '新版 &amp; 合集', publish_date: '2025-03-12 00:00:00' },
      singer: { singerList: [{ singerName: '甲' }, { name: '甲' }, { singer_name: '乙' }] },
    }),
  ]);
  assert.deepEqual(full.fields, {
    title: '样本 & 乙', artists: ['甲', '乙 & 丙'], album: '新版 & 合集', album_artists: ['甲', '乙'],
    track_number: 2, disc_number: 1, release_date: '2025-03-12',
  });
  assert.equal(full.album, full.fields.album);
  assert.equal(full.duration_ms, 61000);
  assert.equal(full.cover_url, 'https://y.gtimg.cn/music/photo_new/T002R800x800M000edition.jpg');
  assert.deepEqual(full.raw.song, track);
  const { value: [single] } = call('metadata', request, [
    reply({ track_info: { title: '样本', time_public: '2020-04', index_album: -1, index_cd: '0' } }),
  ]);
  assert.deepEqual(single.fields, { title: '样本', artists: [], album: null, release_date: '2020-04' });
  assert.equal(single.cover_url, null);
});

test('QQ Music reads XML and Base64 lyric layers and applies offsets exactly once', t => {
  const call = qqmusic(t);
  const read = data => call('lyrics', { id: 'sample' }, [reply(data)]);
  const encoded = text => Buffer.from(text).toString('base64');
  const xml = '\uFEFF<QrcInfos><Lyric_1 LyricContent="[offset:100]&#10;[1100,500]样(1100,250)本(1350,250)"/></QrcInfos>';
  assert.deepEqual(read({
    qrc: encoded(xml), lyric: '[00:02]备选',
    trans: '[offset:-100]\n[00:00.90]A &amp; B', roma: encoded('[00:01.00]yang ben'),
  }), { value: {
    format: 'qrc', original: '[1000,500]样(1000,250)本(1250,250)',
    translation: '[00:01.000]A & B', romanization: '[00:01.00]yang ben',
  } });
  const opaque = 'deadbeef'.repeat(8);
  const original = '[00:01.00]备选';
  assert.deepEqual(read({ lyric: opaque, lrc: original, trans: encoded(opaque), roma: opaque }), {
    value: { format: 'lrc', original, translation: '', romanization: '' },
  });
  for (const lyric of [null, '', '[00:00.00]纯音乐，请欣赏', '[ti:样本]\n[00:00]', encoded(opaque)]) {
    assert.deepEqual(read({ lyric }), { value: null });
  }
  for (const data of [{ trans: '孤立翻译' }, { lyric: {} }, { lyric: '<QrcInfos/>' }]) {
    assert.deepEqual(read(data), invalid);
  }
});

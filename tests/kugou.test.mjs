import assert from 'node:assert/strict';
import { test } from 'node:test';
import { deflateSync } from 'node:zlib';
import { loadPlugin } from './helpers.mjs';

const kugou = (t, time) => loadPlugin(t, 'kugou', time);
const search = 'GET gateway.kugou.com/v2/search/song';
const metadata = 'POST gateway.kugou.com/kmr/v2/audio';
const lyrics = 'GET lyrics.kugou.com/v1/search';
const download = 'GET lyrics.kugou.com/download';
const invalid = { error: 'source_plugin_invalid_response' };
const limited = { error: 'source_plugin_rate_limited' };
const upstream = { error: 'source_plugin_upstream_error' };
const song = { id: '123', title: '样本', artists: ['甲'], duration_ms: 123000 };
const found = { route: lyrics, body: { status: 200, candidates: [{ id: 15, accesskey: 'test' }] } };

test('KuGou signs with server time under the fixed wazero clock and reuses the lyric response Date', t => {
  const call = kugou(t, 1640995200);
  const headers = { date: 'Mon, 01 Jan 2024 00:00:00 GMT' };
  const head = {
    route: 'HEAD gateway.kugou.com/', status: 405, rawBody: '', headers,
    check(url, body, sent) {
      assert.equal(url.search, '');
      assert.equal(body, '');
      assert.deepEqual(sent, { 'Cache-Control': 'no-cache' });
    },
  };
  const check = (url, _, sent) => {
    assert.equal(sent.clienttime, '1704067200');
    assert.equal(url.searchParams.get('clienttime'), sent.clienttime);
    assert.ok(url.searchParams.get('signature'));
  };
  assert.deepEqual(call('search', 'test', [head, { route: search, body: { data: { lists: [] } }, check }]), { value: [] });
  assert.deepEqual(call('metadata', { candidates: [song] }, [
    head, { route: metadata, body: { data: [] }, check },
  ]), { value: [] });
  const content = Buffer.from('[00:01]A').toString('base64');
  assert.equal(call('lyrics', song, [{ ...found, headers }, {
    route: download, body: { content }, check,
  }]).value.format, 'lrc');
  assert.deepEqual(call('search', 'test', [{ ...head, status: 429 }]), limited);
  for (const date of [undefined, 'bad date']) {
    assert.deepEqual(call('search', 'test', [{ ...head, headers: { date } }]), upstream);
  }
});

test('KuGou requests eight songs once, upgrades covers and preserves fallback metadata', t => {
  const call = kugou(t);
  const lists = Array.from({ length: 10 }, (_, i) => ({
    MixSongID: 100 + i, SongName: '<em>样本</em> &#40;Live&#41;', Singers: [{ name: '甲' }, { name: '乙 &amp; 丙' }],
    AlbumID: 10, Duration: '123',
  }));
  const { value: candidates } = call('search', '样本', [{
    route: search, check: url => assert.equal(url.searchParams.get('pagesize'), '8'),
    body: { status: 1, error_code: 0, data: { lists } },
  }]);
  assert.deepEqual(candidates.map(item => item.id), lists.slice(0, 8).map(s => String(s.MixSongID)));
  assert.equal(candidates[5].title, '样本 (Live)');
  assert.deepEqual(candidates[5].artists, ['甲', '乙 & 丙']);
  const row = {
    entity_id: 105,
    base: { duration_ms: 123456, track_number: '2', disc_number: 1 },
    album_info: { album_name: 'A &amp; B', publish_date: '2024-05-16', sizable_cover: 'http://imge.kugou.com/{size}/a.jpg' },
  };
  const details = ({ include_release, album_info = row.album_info }) => call('metadata', {
    candidates: [candidates[5]], include_release,
  }, [{ route: metadata, body: { data: [{ ...row, album_info }] } }]).value[0];
  const item = details({ include_release: true });
  assert.equal(item.release_id, '10');
  assert.equal(item.cover_url, 'https://imge.kugou.com/800/a.jpg');
  assert.equal(item.duration_ms, 123456);
  assert.deepEqual(item.fields, {
    title: '样本 (Live)', artists: ['甲', '乙 & 丙'], album: 'A & B', release_date: '2024-05-16',
    track_number: 2, disc_number: 1,
  });
  assert.equal(details({ include_release: false }).cover_url, null);
  const image = details({ include_release: true, album_info: { sizable_cover: '', cover: '//img.kugou.com/a' } });
  assert.equal(image.cover_url, 'https://img.kugou.com/a');
});

test('KuGou separates real misses, malformed payloads and gateway errors on all routes', t => {
  const call = kugou(t);
  for (const [body, expected] of [
    [{ status: 1, data: { info: [] } }, { value: [] }],
    [{ status: 0, data: { lists: [] } }, upstream],
    [{ error_code: '429', status: 0 }, limited],
    [{ code: 200, error_code: 401 }, { error: 'source_plugin_auth_failed' }],
    [{ error_code: 0, data: {} }, invalid],
    [{ data: { lists: [{}] } }, invalid],
  ]) assert.deepEqual(call('search', 'test', [{ route: search, body }]), expected);
  assert.deepEqual(call('metadata', { candidates: [song] }, [{ route: metadata, body: { data: null } }]), invalid);
  assert.deepEqual(call('metadata', { candidates: [song] }, [{ route: metadata, body: { data: [{ code: 429 }] } }]), limited);
  for (const body of [{}, { candidates: [null] }, { candidates: [{ id: 15 }] }]) {
    assert.deepEqual(call('lyrics', song, [{ route: lyrics, body }]), invalid);
  }
  assert.deepEqual(call('lyrics', song, [{ route: lyrics, body: { errcode: 429 } }]), limited);
  for (const [body, expected] of [
    [{}, invalid], [{ content: 'not base64' }, invalid], [{ content: 'a3JjMQ==' }, invalid],
    [{ code: '429' }, limited], [{ status: 405 }, upstream],
    [{ content: Buffer.from('[00:00]纯音乐，请欣赏').toString('base64') }, { value: null }],
  ]) assert.deepEqual(call('lyrics', song, [found, { route: download, body }]), expected);
});

test('KuGou reads both embedded KRC layers without another request and tolerates a bad tag', t => {
  const call = kugou(t);
  const layers = { content: [
    { type: 0, lyricContent: [['a ', 'b'], ['c']] },
    { type: 1, lyricContent: [['甲', '乙'], ['丙']] },
  ] };
  const words = '[1250,1000]<0,500,0>A<500,500,0>B\n[2250,500]<0,500,0>C';
  function read(language) {
    const krc = deflateSync('[language:' + language + ']\n[offset:250]\n' + words);
    const key = [64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105];
    const content = Buffer.concat([Buffer.from('krc1'), krc.map((b, i) => b ^ key[i % key.length])]).toString('base64');
    return call('lyrics', song, [found, { route: download, body: { content, contenttype: 0 } }]).value;
  }
  const result = read(Buffer.from(JSON.stringify(layers)).toString('base64'));
  assert.equal(result.format, 'krc');
  assert.ok(result.original.endsWith('[1000,1000]<0,500,0>A<500,500,0>B\n[2000,500]<0,500,0>C'));
  assert.equal(result.translation, '[00:01.000]甲乙\n[00:02.000]丙');
  assert.equal(result.romanization, '[00:01.000]a b\n[00:02.000]c');
  const broken = read('bad!');
  assert.equal(broken.format, 'krc');
  assert.equal(broken.translation, '');
  assert.equal(broken.romanization, '');
});

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { loadPlugin } from './helpers.mjs';

for (const [id, route] of [
  ['netease', 'POST interface.music.163.com/eapi/cloudsearch/pc'],
  ['kugou', 'GET gateway.kugou.com/v2/search/song'],
  ['qqmusic', 'POST u.y.qq.com/cgi-bin/musicu.fcg'],
]) {
  test(id + ' preserves host and upstream error codes', t => {
    const call = loadPlugin(t, id);
    assert.deepEqual(call('ping', null), { value: 'pong' });
    assert.deepEqual(call('search', '  '), { value: [] });
    assert.deepEqual(call('search', 'fixture', [{ route, error: -2 }]), {
      error: 'source_plugin_endpoint_rejected',
    });
    for (const [step, reason] of [
      [{ error: -5 }, 'rate_limited'],
      [{ status: 429, rawBody: '' }, 'rate_limited'],
      [{ status: 401, rawBody: 'expired' }, 'auth_failed'],
      [{ status: 503, rawBody: '<html>Busy</html>' }, 'upstream_error'],
      [{ body: { code: '-447', message: '请稍后再试' } }, 'rate_limited'],
      [{ body: { code: 429, msg: '服务忙' } }, 'rate_limited'],
      [{ body: { code: 405 } }, 'upstream_error'],
      [{ body: { msg: '请输入验证码' } }, 'upstream_error'],
      [{ body: { msg: '系统繁忙' } }, 'upstream_error'],
      [{ rawBody: 'invalid json' }, 'invalid_response'],
      [{ body: {} }, 'invalid_response'],
    ]) {
      assert.deepEqual(call('search', 'fixture', [{ route, ...step }]), {
        error: 'source_plugin_' + reason,
      }, JSON.stringify(step));
    }
  });
}

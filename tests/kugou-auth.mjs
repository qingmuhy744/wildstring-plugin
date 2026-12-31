import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { test } from 'node:test';
import { loadPlugin } from './helpers.mjs';

const kugou = (t, time) => loadPlugin(t, 'kugou', time);
const start = 'GET login-user.kugou.com/v2/qrcode';
const poll = 'GET login-user.kugou.com/v2/get_userinfo_qrcode';
const page = 'https://h5.kugou.com/apps/loginQRCode/html/index.html';
const session = { qrcode: 'synthetic+/=?&' };
const auth = { error: 'source_plugin_auth_failed' };
const invalid = { error: 'source_plugin_invalid_response' };
const limited = { error: 'source_plugin_rate_limited' };
const upstream = { error: 'source_plugin_upstream_error' };

test('KuGou signs both QR requests with the server Date under the fixed WASI clock', t => {
  const call = kugou(t, 1640995200);
  const head = {
    route: 'HEAD gateway.kugou.com/', status: 405, rawBody: '',
    headers: { date: 'Mon, 01 Jan 2024 00:00:00 GMT' },
  };
  function check(url, body, headers) {
    assert.equal(body, '');
    assert.equal(headers.clienttime, '1704067200');
    assert.equal(headers.Cookie, undefined);
    const { signature, ...params } = Object.fromEntries(url.searchParams);
    assert.equal(params.clienttime, headers.clienttime);
    assert.equal(params.plat, '4');
    assert.equal(params.srcappid, '2919');
    assert.equal(params.token, undefined);
    assert.equal(params.userid, undefined);
    const salt = 'NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt';
    const query = Object.entries(params).map(pair => pair.join('=')).sort().join('');
    assert.equal(signature, createHash('md5').update(salt + query + salt).digest('hex'));
    if (url.pathname === '/v2/qrcode') {
      assert.equal(params.appid, '1001');
      assert.equal(params.type, '1');
      assert.equal(params.qrcode_txt, page + '?appid=1005&');
    } else {
      assert.equal(params.appid, '1005');
      assert.equal(params.qrcode, session.qrcode);
      assert.match(params.dev, /^[A-Z0-9]{10}$/);
    }
  }
  const result = call('auth_qr_start', {}, [head, {
    route: start, check, body: { status: 1, data: { ...session, token: 'unused', userid: 1 } },
  }]);
  assert.deepEqual(result, { value: {
    qr_url: page + '?qrcode=' + encodeURIComponent(session.qrcode),
    session, expires_in: 180, hint: '请打开酷狗音乐手机 App 扫码确认登录',
  } });
  assert.deepEqual(call('auth_qr_poll', { session: result.value.session }, [head, {
    route: poll, check, body: { status: 1, data: { status: 1 }, msg: '等待用户登录' },
  }]), { value: { status: 'waiting' } });
  assert.deepEqual(call('auth_qr_start', {}, [{ ...head, status: 429 }]), limited);
  assert.deepEqual(call('auth_qr_poll', { session }, [{ ...head, headers: {} }]), upstream);
});

test('KuGou returns credentials only for status 4 and with both cookie fields', t => {
  const call = kugou(t);
  const check = data => call('auth_qr_poll', { session }, [{ route: poll, body: { status: 1, data } }]);
  const user = { token: 'fixture=', userid: 42, nickname: ' 测试昵称 ', extra: 'unused' };
  for (const [code, status] of [[0, 'expired'], [1, 'waiting'], ['2', 'scanned']]) {
    assert.deepEqual(check({ status: code, ...user }), { value: { status } });
  }
  const secrets = { cookie: 'token=fixture=; userid=42' };
  assert.deepEqual(check({ status: 4, ...user }), {
    value: { status: 'authorized', secrets, account: '测试昵称' },
  });
  assert.deepEqual(check({ status: '4', userid: '42', token: 'fixture=' }), {
    value: { status: 'authorized', secrets },
  });
  for (const fields of [{ token: '' }, { token: 'test; x=y' }, { userid: -1 }, { userid: 'bad' }]) {
    assert.deepEqual(check({ status: 4, ...user, ...fields }), auth);
  }
  for (const status of [undefined, 3, 'bad']) assert.deepEqual(check({ status, ...user }), invalid);
});

test('KuGou rejects malformed QR sessions and preserves HTTP and business errors', t => {
  const call = kugou(t);
  for (const data of [{}, { qrcode: '  ' }, { qrcode: 42 }]) {
    assert.deepEqual(call('auth_qr_start', {}, [{ route: start, body: { data } }]), invalid);
    assert.deepEqual(call('auth_qr_poll', { session: data }), invalid);
  }
  for (const [step, expected] of [
    [{ status: 403, rawBody: '' }, auth],
    [{ status: 429, rawBody: '' }, limited],
    [{ body: { status: 0, error_code: -447 } }, limited],
    [{ body: { status: 0, error_code: 401 } }, auth],
    [{ body: { status: 0, msg: '安全验证' } }, upstream],
    [{ rawBody: 'invalid json' }, invalid],
  ]) {
    assert.deepEqual(call('auth_qr_start', {}, [{ route: start, ...step }]), expected);
    assert.deepEqual(call('auth_qr_poll', { session }, [{ route: poll, ...step }]), expected);
  }
});

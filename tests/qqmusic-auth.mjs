import assert from 'node:assert/strict';
import { test } from 'node:test';
import { loadPlugin } from './helpers.mjs';

const qqmusic = t => loadPlugin(t, 'qqmusic', 1640995200);
const start = 'GET ssl.ptlogin2.qq.com/ptqrshow';
const poll = 'GET ssl.ptlogin2.qq.com/ptqrlogin';
const login = 'POST u.y.qq.com/cgi-bin/musicu.fcg';
const session = { qrsig: 'qr-fixture' };
const invalid = { error: 'source_plugin_invalid_response' };
const auth = { error: 'source_plugin_auth_failed' };
const limited = { error: 'source_plugin_rate_limited' };
const date = 'Mon, 01 Jan 2024 00:00:00 GMT';
const redirect = 'https://y.qq.com/portal/wx_redirect.html';

test('QQ Music starts an isolated QR session and reports each pre-authorization state', t => {
  const call = qqmusic(t);
  const png = Buffer.from('89504e470d0a1a0a0000000d49484452', 'hex');
  const begin = step => call('auth_qr_start', null, [{ route: start, ...step }]);
  const headers = { 'set-cookie-lines': 'other=ignore; Path=/\nqrsig=qr-fixture; Path=/; HttpOnly' };
  assert.deepEqual(begin({
    rawBody: png, headers,
    check(url, _, requestHeaders) {
      assert.equal(url.search, '?appid=716027609&e=2&l=M&s=3&d=72&v=4&daid=383&pt_3rd_aid=100497308');
      assert.equal(requestHeaders.Cookie, undefined);
    },
  }), { value: {
    qr_image_data_url: 'data:image/png;base64,' + png.toString('base64'), session, expires_in: 180,
    hint: '请打开手机 QQ 扫码授权登录 QQ 音乐（也可直接在下方手动粘贴 Cookie）',
  } });
  assert.deepEqual(begin({ rawBody: png }), invalid);
  assert.deepEqual(begin({ rawBody: '<html>error</html>', headers }), invalid);
  assert.deepEqual(begin({ status: 429 }), limited);
  assert.deepEqual(call('auth_qr_poll', {}), invalid);
  for (const [code, status] of [[66, 'waiting'], [67, 'scanned'], [65, 'expired']]) {
    assert.deepEqual(call('auth_qr_poll', { session }, [{
      route: poll, rawBody: "ptuiCB('" + code + "','0','','0','fixture','');",
      check(url, _, requestHeaders) {
        assert.equal(url.searchParams.get('ptqrtoken'), '1493550519');
        assert.equal(url.searchParams.get('u1'), 'https://graph.qq.com/oauth2.0/login_jump');
        assert.equal(requestHeaders.Cookie, 'qrsig=qr-fixture');
      },
    }]), { value: { status } });
  }
});

function confirmed(host) {
  const url = 'https://' + host + '/check_sig?uin=123&service=ptqrlogin&ptsigx=fixture';
  return [
    { route: poll, rawBody: "ptuiCB('0','0','" + url + "','0','success','test');" },
    {
      route: 'GET ' + host + '/check_sig', status: 302, noRedirect: true,
      headers: { date, 'set-cookie-lines': 'p_skey=pkey-fixture; HttpOnly\np_uin=123; Domain=qq.com\nother=ignore' },
      check(actual, _, headers) {
        assert.equal(actual.href, url);
        assert.equal(headers.Cookie, undefined);
      },
    },
    {
      route: 'POST graph.qq.com/oauth2.0/authorize', status: 302, noRedirect: true,
      headers: { location: redirect + '?login_type=1&code=test-code&state=state' },
      check(_, body, headers) {
        assert.equal(headers.Cookie, 'p_skey=pkey-fixture; p_uin=123');
        const form = new URLSearchParams(body);
        assert.equal(form.get('client_id'), '100497308');
        assert.equal(form.get('g_tk'), '1489596498');
        assert.equal(form.get('auth_time'), '1704067200000');
        assert.equal(form.get('redirect_uri'), redirect + '?login_type=1&surl=https://y.qq.com/');
      },
    },
  ];
}

test('QQ Music exchanges a confirmed code once and exposes only the music session', t => {
  const call = qqmusic(t);
  for (const [host, module, method, data, headers] of [
    ['ptlogin2.y.qq.com', 'music.login.LoginServer', 'Login',
      { musicid: 123, musickey: 'music-fixture==', refresh_token: 'ignore' }, {}],
    ['ssl.ptlogin2.graph.qq.com', 'QQConnectLogin.LoginServer', 'QQLogin',
      {}, { 'set-cookie': 'uin=123; Path=/; qm_keyst=music-fixture==; Secure; other=ignore' }],
  ]) {
    const steps = confirmed(host);
    if (host === 'ptlogin2.y.qq.com') {
      steps[0].headers = { date };
      delete steps[1].headers.date;
    }
    const result = call('auth_qr_poll', { session }, [...steps, {
      route: login, headers, body: { code: 0, req_0: { code: 0, data } },
      check(_, body, requestHeaders) {
        const request = JSON.parse(body);
        assert.deepEqual(request.req_0, { module, method, param: { code: 'test-code' } });
        assert.equal(request.comm.tmeLoginType, 2);
        assert.equal(requestHeaders.Cookie, undefined);
      },
    }]);
    assert.deepEqual(result, { value: {
      status: 'authorized', secrets: { cookie: 'uin=123; qm_keyst=music-fixture==' },
    } });
  }
});

test('QQ Music stops at refusal, mismatched redirects and failed exchanges', t => {
  const call = qqmusic(t);
  const read = (...steps) => call('auth_qr_poll', { session }, steps);
  assert.deepEqual(read({ route: poll, rawBody: "ptuiCB('68','0','')" }), auth);
  assert.deepEqual(read({ route: poll, rawBody: '<html>expired</html>' }), invalid);
  assert.deepEqual(read({ route: poll, status: 429 }), limited);
  for (const url of [
    'http://ptlogin2.y.qq.com/check_sig?a=1',
    'https://ptlogin2.y.qq.com.invalid/check_sig?a=1',
    'https://ssl.ptlogin2.graph.qq.com/other?a=1',
  ]) {
    assert.deepEqual(read({ route: poll, rawBody: "ptuiCB('0','0','" + url + "')" }), invalid);
  }
  const [done, check, grant] = confirmed('ptlogin2.y.qq.com');
  assert.deepEqual(read(done, { ...check, headers: {} }), auth);
  assert.deepEqual(read(done, { ...check, headers: { 'set-cookie': 'p_skey=fixture' } }),
    { error: 'source_plugin_upstream_error' });
  assert.deepEqual(read(done, check, { ...grant, headers: { location: redirect + '?error=denied' } }), auth);
  assert.deepEqual(read(done, check, { ...grant, headers: { location: 'https://other.invalid/?code=test' } }), invalid);
  const exchange = req_0 => read(done, check, grant, { route: login, body: { code: 0, req_0 } });
  assert.deepEqual(exchange({ code: 104604 }), limited);
  assert.deepEqual(exchange({ code: 104401 }), auth);
  assert.deepEqual(exchange({ data: { musicid: 123 } }), invalid);
  assert.deepEqual(exchange({ data: { musicid: 123, musickey: 'test; extra=invalid' } }), invalid);
});

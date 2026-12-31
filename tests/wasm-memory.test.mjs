import assert from 'node:assert/strict';
import { test } from 'node:test';
import { loadPlugin } from './helpers.mjs';

test('WASI fetch handles a 4 MiB response within the host memory budget', t => {
  const call = loadPlugin(t, 'kugou');
  assert.deepEqual(call('search', 'fixture', [{
    route: 'GET gateway.kugou.com/v2/search/song',
    rawBody: '{"data":{"lists":[]}}'.padEnd(4 << 20),
  }]), { value: [] });
});

"""Verify Python gate invocation and request ordering with a synthetic transport."""

import json
import shutil
import subprocess
import sys
from pathlib import Path


def test_node_physical_requests_share_gate_and_are_serial(tmp_path):
    # Run the standalone gate away from the provider dependencies, including Axios.
    source = Path(__file__).resolve().parents[1] / "plugins/node-runtime/rate.cjs"
    shutil.copy(source, tmp_path / "rate.cjs")
    gate = """
import json, sys
with open('calls.jsonl', 'a') as calls:
    print(json.dumps(json.load(sys.stdin)), file=calls)
print(json.dumps({'ok': True}))
"""
    policy = {"plugin_id": "fixture", "interval_seconds": 1}
    data = {"rate": policy, "rate_command": [sys.executable, "-I", "-S", "-c", gate]}
    script = """
const {paced} = require('./rate.cjs');
const data = JSON.parse(process.argv[1]);
const starts = [];
let active = 0, max = 0;
const send = paced(data, async () => {
  max = Math.max(max, ++active);
  starts.push(performance.now());
  await new Promise(resolve => setTimeout(resolve, 50));
  active--;
  return {status: 200};
});
Promise.all([send(), send()]).then(responses => {
  console.log(JSON.stringify({max, starts, responses}));
});
"""
    result = subprocess.run(
        ["node", "-e", script, json.dumps(data)],
        cwd=tmp_path,
        capture_output=True,
        text=True,
        check=True,
        timeout=15,
    )
    proof = json.loads(result.stdout)
    assert proof["responses"] == [{"status": 200}, {"status": 200}]
    assert proof["max"] == 1
    assert proof["starts"][1] - proof["starts"][0] >= 990
    calls = (tmp_path / "calls.jsonl").read_text().splitlines()
    assert [json.loads(line) for line in calls] == [policy, policy]

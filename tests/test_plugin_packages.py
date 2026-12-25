"""Exercise the shipped ZIP entrypoints with only Python and the API v2 SDK."""

import ast
import json
import subprocess
import sys
from pathlib import Path
from zipfile import ZipFile

import pytest

import community_adapters as adapters
import package_source_plugins as packager

ROOT = Path(__file__).resolve().parents[1]


@pytest.mark.parametrize(
    ("name", "identity", "version"),
    [
        ("QQPlugin", "qqmusic", "2.0.2"),
        ("KuGouPlugin", "kugou", "2.0.1"),
        ("NeteasePlugin", "netease", "2.0.1"),
    ],
)
def test_packaged_zip_is_self_contained_in_isolated_python(
    tmp_path, monkeypatch, name, identity, version
):
    # Packaging tests don't need npm. The real service bundles have their own Node tests.
    monkeypatch.setattr(packager, "RUNTIME_DIR", tmp_path)
    if identity != "qqmusic":
        (tmp_path / f"{identity}.cjs").write_text(f"// {identity}")
        (tmp_path / f"{identity}-THIRD-PARTY-NOTICES.txt").write_text(identity)
    tree = ast.parse(Path(adapters.__file__).read_text(encoding="utf-8"))
    zip_path = packager.package_plugin(adapters, tree, name, tmp_path)
    assert zip_path.name == f"wildstring-{identity}-{version}.zip"
    with ZipFile(zip_path) as archive:
        manifest = json.loads(archive.read("manifest.json"))
        assert manifest["id"] == identity
        assert manifest["api_version"] == 2
        assert manifest["requires_modules"] == []
        assert manifest["requires_programs"] == ([] if identity == "qqmusic" else ["node"])
        assert manifest["entrypoint"] == "adapter:Plugin"
        assert set(archive.namelist()) == {
            "manifest.json",
            "adapter.py",
            "lyric_formats.py",
            "LICENSE",
            "README.txt",
            "THIRD-PARTY-NOTICES.txt",
            "qqmusic_client.py" if identity == "qqmusic" else "service.cjs",
        }
        if identity != "qqmusic":
            assert archive.read("service.cjs") == f"// {identity}".encode()
            assert archive.read("THIRD-PARTY-NOTICES.txt") == identity.encode()
        root = tmp_path / "plugin"
        archive.extractall(root)

    # Exclude the repository, virtual environment and site packages from plugin imports.
    script = """
import json, sys
from pathlib import Path
from types import SimpleNamespace
sys.path[:0] = sys.argv[1:]
import adapter
from wildstring.plugin_api import Manifest
plugin = adapter.Plugin()
assert isinstance(plugin.manifest, Manifest)
assert plugin.available()
assert json.loads(json.dumps(plugin.manifest.public())) == json.loads(Path('manifest.json').read_text())
line = '[00:01.25]Synthetic sample'
if plugin.manifest.id == 'qqmusic':
    assert adapter._load_qqmusic_client().__file__ == str(Path.cwd() / 'qqmusic_client.py')
    plugin.call = lambda *_: {'lyric': line}
elif plugin.manifest.id == 'kugou':
    adapter.bridge = lambda *_: {'decodeContent': line}
else:
    adapter.bridge = lambda *_: {'lrc': {'lyric': line}}
candidate = {'id': 'a', 'title': 'Example', 'artists': [], 'duration_ms': 2000}
result = plugin.lyrics(SimpleNamespace(data={}), candidate)['normalized']
assert result['source'] == plugin.manifest.id
assert result['lines'] == [{'time_ms': 1250, 'text': 'Synthetic sample'}]
"""
    subprocess.run(
        [sys.executable, "-I", "-S", "-c", script, str(root), str(ROOT / "sdk")],
        cwd=root,
        timeout=10,
        check=True,
    )


@pytest.mark.parametrize(
    ("format_name", "original"),
    [
        ("qrc", '<Lyric_1 LyricContent="[1000,2000]摇(1000,500)滚(1500,1500)"/>'),
        ("krc", "[1000,2000]<0,500,0>摇<500,1500,0>滚"),
        ("yrc", "[1000,2000](1000,500,0)摇(1500,1500,0)滚"),
    ],
)
def test_packaged_word_codecs_and_language_layers(format_name, original):
    from lyric_formats import normalize_bundle

    result = normalize_bundle(
        {
            "format": format_name,
            "original": original,
            "translation": "[00:01]Rock",
            "romanization": "[00:01]yao gun",
        },
        "fixture",
    )
    assert result["lines"][0]["text"] == "摇滚"
    assert result["lines"][0]["words"][1] == {"start_ms": 1500, "end_ms": 3000, "text": "滚"}
    assert result["layers"]["translation"] == [{"text": "Rock", "time_ms": 1000}]
    assert result["layers"]["romanization"] == [{"text": "yao gun", "time_ms": 1000}]

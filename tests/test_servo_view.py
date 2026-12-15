"""cfview discovery helpers (no window, no viewer binary needed)."""
from coreframe.host import servo_view


def test_env_override_comes_first():
    cands = servo_view.viewer_candidates({'COREFRAME_VIEWER_PATH': 'C:/fake/cfview.exe'})
    assert cands[0] == 'C:/fake/cfview.exe'


def test_candidates_include_the_known_locations():
    cands = servo_view.viewer_candidates({})
    assert any(c.endswith('cfview.exe') for c in cands)
    assert any(c.replace('\\', '/').endswith('viewer/target/release/cfview.exe') for c in cands)


def test_find_viewer_uses_the_override_when_it_exists(tmp_path):
    exe = tmp_path / 'cfview.exe'
    exe.write_bytes(b'')
    assert servo_view.find_viewer({'COREFRAME_VIEWER_PATH': str(exe)}) == str(exe)


def test_find_viewer_returns_none_when_missing(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)          # no viewer/target/release here
    assert servo_view.find_viewer({}) is None


def test_spawn_missing_binary_returns_none(tmp_path):
    assert servo_view.spawn(str(tmp_path / 'missing.exe'), 'http://127.0.0.1:1/') is None

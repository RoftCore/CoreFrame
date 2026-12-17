import json
import os

from coreframe.host import boot, native_shell


def test_read_shell_early_defaults_to_web(tmp_path):
    path = tmp_path / 'coreframe.json'
    assert boot.read_shell_early(str(path)) == 'web'
    path.write_text(json.dumps({'shell': 'native'}), encoding='utf-8')
    assert boot.read_shell_early(str(path)) == 'native'
    path.write_text(json.dumps({'shell': 'web'}), encoding='utf-8')
    assert boot.read_shell_early(str(path)) == 'web'
    path.write_text('{not json', encoding='utf-8')
    assert boot.read_shell_early(str(path)) == 'web'


def _fake_binary(directory):
    name = 'cf-native.exe' if os.name == 'nt' else 'cf-native'
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / name
    path.write_bytes(b'fake')
    return str(path)


def test_find_native_honours_override(tmp_path):
    binary = _fake_binary(tmp_path)
    assert native_shell.find_native(env={'COREFRAME_NATIVE_PATH': binary},
                                    repo_root=str(tmp_path)) == binary


def test_find_native_finds_repo_build(tmp_path):
    binary = _fake_binary(tmp_path / 'native' / 'target' / 'release')
    assert native_shell.find_native(env={}, repo_root=str(tmp_path)) == binary


def test_launch_passes_host_and_extra_args(tmp_path, monkeypatch):
    binary = _fake_binary(tmp_path)
    captured = {}

    class FakeProc:
        def wait(self):
            return 0

        def terminate(self):
            pass

    def fake_popen(cmd, **kwargs):
        captured['cmd'] = list(cmd)
        captured['kwargs'] = kwargs
        return FakeProc()

    monkeypatch.setattr(native_shell, 'find_native', lambda: binary)
    monkeypatch.setattr(native_shell.subprocess, 'Popen', fake_popen)
    assert native_shell.launch(host='127.0.0.1', port=8420,
                               extra_args=['--palette'], wait_for_server=lambda: True)
    cmd = captured['cmd']
    assert cmd[:5] == [binary, '--host', '127.0.0.1', '--port', '8420']
    assert cmd[-1] == '--palette'


def test_launch_returns_false_without_binary(monkeypatch):
    monkeypatch.setattr(native_shell, 'find_native', lambda: None)
    assert native_shell.launch(wait_for_server=lambda: True) is False

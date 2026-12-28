"""Servo host helpers: discovery, command line and engine selection.

No window and no servoshell needed: these cover the parts the launcher relies on
before it decides whether to import pywebview or to launch the external engine.
"""

import json
import os
import zipfile

from coreframe.host import blitz_view, boot, servo


def test_find_prefers_env_override(tmp_path):
    exe = tmp_path / 'servoshell.exe'
    exe.write_bytes(b'')
    env = {servo.ENV_VAR: str(exe), 'LOCALAPPDATA': str(tmp_path / 'L')}
    assert servo.find_servoshell(env=env, which=lambda name: None) == str(exe)


def test_find_blitz_env_override(tmp_path):
    exe = tmp_path / 'cf-blitz.exe'
    exe.write_bytes(b'')
    env = {'COREFRAME_BLITZ_PATH': str(exe)}
    assert blitz_view.find_blitz(env=env) == str(exe)


def test_find_uses_per_user_install_dir(tmp_path):
    local = tmp_path / 'LocalAppData'
    target = local / 'CoreFrame' / 'servo' / servo.PINNED_VERSION / 'servoshell.exe'
    target.parent.mkdir(parents=True)
    target.write_bytes(b'')
    env = {'LOCALAPPDATA': str(local)}
    assert servo.find_servoshell(env=env, which=lambda name: None) == str(target)


def test_find_falls_back_to_path(tmp_path):
    env = {'LOCALAPPDATA': str(tmp_path / 'nothing')}
    found = servo.find_servoshell(env=env, which=lambda name: r'C:\bin\servoshell.exe')
    assert found == r'C:\bin\servoshell.exe'


def test_find_returns_none_when_absent(tmp_path):
    env = {'LOCALAPPDATA': str(tmp_path / 'nothing')}
    assert servo.find_servoshell(env=env, which=lambda name: None) is None


def test_launch_args_default_window():
    args = servo.launch_args('C:/s/servoshell.exe', 'http://127.0.0.1:8420/?mode=windowed')
    assert args[0] == 'C:/s/servoshell.exe'
    assert '--enable-experimental-web-platform-features' in args
    assert '--window-size=1280x800' in args
    assert '--no-native-titlebar' not in args
    assert args[-1] == 'http://127.0.0.1:8420/?mode=windowed'


def test_launch_args_frameless():
    args = servo.launch_args('s', 'u', 'frameless', 1400, 900)
    assert '--no-native-titlebar' in args
    assert '--window-size=1400x900' in args


def test_install_from_zip_rejects_wrong_hash(tmp_path):
    z = tmp_path / 'bad.zip'
    with zipfile.ZipFile(z, 'w') as zf:
        zf.writestr('servo/servoshell.exe', b'MZ')
    try:
        servo.install_from_zip(str(z), str(tmp_path / 'dest'))
    except ValueError as exc:
        assert 'hash' in str(exc)
    else:
        raise AssertionError('a zip without the pinned hash must be rejected')


def test_read_engine_early(tmp_path):
    cfg = tmp_path / 'coreframe.json'
    cfg.write_text(json.dumps({'engine': 'servo'}), encoding='utf-8')
    assert boot.read_engine_early(str(cfg)) == 'servo'
    cfg.write_text(json.dumps({'engine': 'webview2'}), encoding='utf-8')
    assert boot.read_engine_early(str(cfg)) == 'webview2'
    cfg.write_text(json.dumps({'engine': 'blitz'}), encoding='utf-8')
    assert boot.read_engine_early(str(cfg)) == 'blitz'
    # No saved engine: WebView2/pywebview; Servo is an explicit opt-in.
    expected = 'webview2'
    cfg.write_text(json.dumps({'window_mode': 'windowed'}), encoding='utf-8')
    assert boot.read_engine_early(str(cfg)) == expected
    assert boot.read_engine_early(str(tmp_path / 'missing.json')) == expected

"""Linux autostart parsing: the Exec line, not the whole .desktop file.

The v1.2.12 VM test showed the menu stuck on OFF after setting ON: the parser
received the entire desktop entry, read "[Desktop" as the executable path and
answered 'off' every time. These tests pin the parsing down.
"""

import os
import sys
import types

import pytest

from coreframe import auth


@pytest.fixture()
def linux_home(tmp_path, monkeypatch):
    # os.path.expanduser on Windows ignores HOME (it uses USERPROFILE), so the
    # home directory is faked at the call site instead of through the environment.
    monkeypatch.setenv('HOME', str(tmp_path))
    monkeypatch.setattr(auth.sys, 'platform', 'linux')
    monkeypatch.setattr(
        auth.os.path, 'expanduser',
        lambda p: str(tmp_path) if p == '~' else p,
    )
    autostart = tmp_path / '.config' / 'autostart'
    autostart.mkdir(parents=True)
    return autostart


def _write_entry(autostart, exec_line):
    (autostart / 'coreframe.desktop').write_text(
        '[Desktop Entry]\n'
        'Type=Application\n'
        'Name=CoreFrame\n'
        f'Exec={exec_line}\n'
        'Terminal=false\n',
        encoding='utf-8',
    )


def test_missing_file_is_off(linux_home):
    assert auth._get_autostart_mode() == 'off'


def test_exec_with_autostart_flag_is_on(linux_home, monkeypatch):
    exe = linux_home.parent / 'CoreFrame'
    exe.write_text('', encoding='utf-8')
    monkeypatch.setattr(auth.sys, 'executable', str(exe))
    _write_entry(linux_home, f'{exe} --autostart')
    assert auth._get_autostart_mode() == 'on'


def test_exec_with_minimized_flag_is_minimized(linux_home, monkeypatch):
    exe = linux_home.parent / 'CoreFrame'
    exe.write_text('', encoding='utf-8')
    monkeypatch.setattr(auth.sys, 'executable', str(exe))
    _write_entry(linux_home, f'{exe} --minimized')
    assert auth._get_autostart_mode() == 'minimized'


def test_exec_that_does_not_exist_is_off(linux_home):
    _write_entry(linux_home, '/nonexistent/CoreFrame --autostart')
    assert auth._get_autostart_mode() == 'off'


def test_set_then_get_round_trip(linux_home, monkeypatch):
    exe = linux_home.parent / 'CoreFrame'
    exe.write_text('', encoding='utf-8')
    monkeypatch.setattr(auth.sys, 'executable', str(exe))
    assert auth._set_autostart_mode('on') is True
    assert auth._get_autostart_mode() == 'on'
    assert auth._set_autostart_mode('minimized') is True
    assert auth._get_autostart_mode() == 'minimized'
    assert auth._set_autostart_mode('off') is True
    assert auth._get_autostart_mode() == 'off'

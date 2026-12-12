"""WebView2 runtime probe.

Windows 10 does not ship the Evergreen runtime, and without it pywebview fails
with a .NET exception nobody can act on. The boot asks this function first so it
can show one sentence and a download link instead.

The tests drive the registry walk with a fake `winreg`, so they run on Linux too.
"""

import sys

import pytest

from coreframe.host import boot


class _Key:
    def __init__(self, value):
        self.value = value

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


class FakeWinreg:
    """Minimal winreg: a dict keyed by (hive, path) holding {'pv': version}."""

    HKEY_LOCAL_MACHINE = 1
    HKEY_CURRENT_USER = 2

    def __init__(self, values):
        self.values = values

    def OpenKey(self, root, path):
        if (root, path) in self.values:
            return _Key(self.values[(root, path)])
        raise OSError(2, 'not found')

    def QueryValueEx(self, key, name):
        return key.value, 1


GUID = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
MACHINE = r'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients' + '\\' + GUID
PER_USER = r'SOFTWARE\Microsoft\EdgeUpdate\Clients' + '\\' + GUID


@pytest.fixture
def windows(monkeypatch):
    monkeypatch.setattr(sys, 'platform', 'win32')

    def install(values):
        fake = FakeWinreg(values)
        monkeypatch.setitem(sys.modules, 'winreg', fake)
        return fake

    return install


def test_machine_wide_runtime_is_found(windows):
    windows({(1, MACHINE): '158.0.4370.61'})
    assert boot.webview2_version() == '158.0.4370.61'


def test_per_user_runtime_is_found(windows):
    windows({(2, PER_USER): '122.0.2365.92'})
    assert boot.webview2_version() == '122.0.2365.92'


def test_missing_runtime_returns_empty(windows):
    windows({})
    assert boot.webview2_version() == ''


def test_placeholder_version_counts_as_missing(windows):
    # Installers leave 0.0.0.0 behind when the payload never landed.
    windows({(1, MACHINE): '0.0.0.0'})
    assert boot.webview2_version() == ''


def test_non_windows_returns_empty():
    if sys.platform.startswith('win'):
        pytest.skip('runs only where the platform guard is exercised')
    assert boot.webview2_version() == ''

"""Launch the optional Rust native shell as an opt-in presentation layer.

The Python host keeps serving extensions over the same HTTP/JSON-RPC API; the
native binary only replaces the web window. A missing binary returns False so
the launcher can fall back to the web shell without breaking startup.
"""
from __future__ import annotations

import os
import subprocess
import sys


def _binary_names():
    if os.name == 'nt':
        return ('cf-native.exe', 'cf-native')
    return ('cf-native', 'cf-native.exe')


def _candidate_roots(env, repo_root):
    roots = []
    if sys.executable:
        roots.append(os.path.dirname(os.path.abspath(sys.executable)))
    if sys.argv and sys.argv[0]:
        roots.append(os.path.dirname(os.path.abspath(sys.argv[0])))
    meipass = getattr(sys, '_MEIPASS', '')
    if meipass:
        roots.append(meipass)
    if repo_root:
        roots.append(repo_root)
    return roots


def find_native(env=None, repo_root=None):
    """Return the cf-native binary path, or None when it is not installed."""
    env = os.environ if env is None else env
    override = env.get('COREFRAME_NATIVE_PATH')
    if override and os.path.isfile(override):
        return override
    if repo_root is None:
        here = os.path.dirname(os.path.abspath(__file__))
        repo_root = os.path.dirname(os.path.dirname(here))
    subdirs = ('', '_internal', 'native',
               os.path.join('native', 'target', 'release'),
               os.path.join('native', 'target', 'debug'))
    seen = set()
    for root in _candidate_roots(env, repo_root):
        if not root or root in seen:
            continue
        seen.add(root)
        for sub in subdirs:
            for name in _binary_names():
                path = os.path.join(root, sub, name) if sub else os.path.join(root, name)
                if os.path.isfile(path):
                    return path
    return None


def launch(host='127.0.0.1', port=8420, extra_args=(), wait_for_server=None,
           close_splash=None, trace=None, on_window=None):
    """Spawn cf-native and block until it closes.

    Returns False when the binary is missing or cannot start (the caller may
    then fall back to the web shell). Once the process starts, its exit ends the
    host as well: the native shell owns the presentation layer.
    """
    binary = find_native()
    if not binary:
        if trace:
            trace('native: cf-native binary not found')
        return False
    if wait_for_server and not wait_for_server():
        if trace:
            trace('native: host server did not answer')
        return False
    if close_splash:
        try:
            close_splash()
        except Exception:
            pass
    cmd = [binary, '--host', str(host), '--port', str(port)] + list(extra_args)
    if trace:
        trace(f'native: launching {binary}')
    kwargs = {}
    if os.name == 'nt':
        kwargs['creationflags'] = getattr(subprocess, 'CREATE_NO_WINDOW', 0)
    try:
        proc = subprocess.Popen(cmd, cwd=os.path.dirname(binary), **kwargs)
    except OSError as exc:
        if trace:
            trace(f'native: launch failed: {exc}')
        return False
    try:
        if on_window:
            try:
                on_window(proc)
            except Exception as exc:
                if trace:
                    trace(f'native: window callback failed: {exc}')
        rc = proc.wait()
        if trace:
            trace(f'native: shell exited rc={rc}')
        return True
    except KeyboardInterrupt:
        try:
            proc.terminate()
        except Exception:
            pass
        return True

"""Launch the optional Blitz presentation shell.

`cf-blitz` is a separate Rust process: it renders the CoreFrame SPA with
Blitz's HTML/CSS engine and Boa scripting while this host keeps serving the
API and extension processes. A missing binary returns False so the launcher
can fall back to WebView2.
"""
from __future__ import annotations

import os
import subprocess
import sys

from coreframe.host.servo_view import (
    ViewerWindow,
    assign_to_kill_on_close_job,
    wait_for_window,
)


def _binary_names():
    if os.name == 'nt':
        return ('cf-blitz.exe', 'cf-blitz')
    return ('cf-blitz', 'cf-blitz.exe')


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


def find_blitz(env=None, repo_root=None, extra_roots=None):
    """Return the cf-blitz binary path, or None when it is not installed."""
    env = os.environ if env is None else env
    override = env.get('COREFRAME_BLITZ_PATH')
    if override and os.path.isfile(override):
        return override
    if repo_root is None:
        here = os.path.dirname(os.path.abspath(__file__))
        repo_root = os.path.dirname(os.path.dirname(here))
    subdirs = ('', '_internal', 'blitz', 'blitz-viewer',
               os.path.join('blitz-viewer', 'target', 'release'),
               os.path.join('blitz-viewer', 'target', 'debug'))
    seen = set()
    roots = _candidate_roots(env, repo_root) + list(extra_roots or ())
    for root in roots:
        if not root or root in seen:
            continue
        seen.add(root)
        for sub in subdirs:
            for name in _binary_names():
                path = os.path.join(root, sub, name) if sub else os.path.join(root, name)
                if os.path.isfile(path):
                    return path
    return None


def spawn(binary, url):
    """Start cf-blitz on the dashboard URL. Returns the Popen or None."""
    cmd = [binary, url]
    try:
        proc = subprocess.Popen(
            cmd,
            cwd=os.path.dirname(binary) or None,
            creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0),
        )
    except OSError:
        return None
    assign_to_kill_on_close_job(proc)
    return proc


def wait_window(proc, timeout=20.0):
    """ViewerWindow for the spawned process, or None."""
    hwnd = wait_for_window(proc.pid, timeout=timeout)
    return ViewerWindow(hwnd) if hwnd else None

"""Native file picker and file payloads for the Blitz viewer."""
from __future__ import annotations

import base64
import mimetypes
import os

_MAX_FILES = 32
_MAX_FILE_BYTES = 64 * 1024 * 1024
_TEST_ENV = 'COREFRAME_BLITZ_TEST_FILES'


def _read_files(paths):
    files = []
    for path in paths:
        if len(files) >= _MAX_FILES:
            break
        try:
            if not os.path.isfile(path):
                continue
            size = os.path.getsize(path)
            if size > _MAX_FILE_BYTES:
                continue
            with open(path, 'rb') as handle:
                data = handle.read()
            mtime = os.path.getmtime(path)
        except OSError:
            continue
        name = os.path.basename(path)
        files.append({
            'name': name,
            'size': len(data),
            'type': mimetypes.guess_type(name)[0] or 'application/octet-stream',
            'lastModified': int(mtime * 1000),
            'data': base64.b64encode(data).decode('ascii'),
        })
    return files


def _win_dialog_paths(multiple):
    import ctypes
    from ctypes import wintypes

    class OPENFILENAMEW(ctypes.Structure):
        _fields_ = [
            ('lStructSize', wintypes.DWORD),
            ('hwndOwner', wintypes.HWND),
            ('hInstance', wintypes.HINSTANCE),
            ('lpstrFilter', wintypes.LPCWSTR),
            ('lpstrCustomFilter', wintypes.LPWSTR),
            ('nMaxCustFilter', wintypes.DWORD),
            ('nFilterIndex', wintypes.DWORD),
            ('lpstrFile', wintypes.LPWSTR),
            ('nMaxFile', wintypes.DWORD),
            ('lpstrFileTitle', wintypes.LPWSTR),
            ('nMaxFileTitle', wintypes.DWORD),
            ('lpstrInitialDir', wintypes.LPCWSTR),
            ('lpstrTitle', wintypes.LPCWSTR),
            ('Flags', wintypes.DWORD),
            ('nFileOffset', wintypes.WORD),
            ('nFileExtension', wintypes.WORD),
            ('lpstrDefExt', wintypes.LPCWSTR),
            ('lCustData', wintypes.LPARAM),
            ('lpfnHook', ctypes.c_void_p),
            ('lpTemplateName', wintypes.LPCWSTR),
            ('pvReserved', ctypes.c_void_p),
            ('dwReserved', wintypes.DWORD),
            ('FlagsEx', wintypes.DWORD),
        ]

    buf = ctypes.create_unicode_buffer(32768)
    ofn = OPENFILENAMEW()
    ofn.lStructSize = ctypes.sizeof(OPENFILENAMEW)
    try:
        ofn.hwndOwner = wintypes.HWND(ctypes.windll.user32.GetForegroundWindow())
    except Exception:
        ofn.hwndOwner = None
    ofn.lpstrFile = ctypes.cast(buf, wintypes.LPWSTR)
    ofn.nMaxFile = len(buf)
    ofn.Flags = 0x00080000 | 0x00001000 | 0x00000800 | 0x00000008 | 0x00000004
    if multiple:
        ofn.Flags |= 0x00000200
    get_open = ctypes.WinDLL('comdlg32').GetOpenFileNameW
    get_open.argtypes = [ctypes.POINTER(OPENFILENAMEW)]
    get_open.restype = wintypes.BOOL
    if not get_open(ctypes.byref(ofn)):
        return []
    raw = ctypes.wstring_at(ctypes.addressof(buf), len(buf))
    parts = raw.split('\0')
    while parts and not parts[-1]:
        parts.pop()
    if not parts:
        return []
    if len(parts) == 1:
        return [parts[0]]
    folder = parts[0]
    return [os.path.join(folder, name) for name in parts[1:] if name]


def pick_files(multiple=False, accept=''):
    """Open the native picker (or the test override) and return base64 payloads."""
    test = os.environ.get(_TEST_ENV, '')
    if test:
        paths = [path for path in test.split(os.pathsep) if path]
        if not multiple:
            paths = paths[:1]
        return _read_files(paths)
    if os.name != 'nt':
        return []
    return _read_files(_win_dialog_paths(bool(multiple)))

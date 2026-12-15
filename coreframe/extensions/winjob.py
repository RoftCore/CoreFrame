"""Windows job and process controls used by scene freezing.

Only the processes an extension owns are exposed here. The extension runner is
never suspended; its child services and tools are.
"""
import os
import struct

IS_WIN = os.name == 'nt'

if IS_WIN:
    import ctypes
    from ctypes import wintypes

    _kernel32 = ctypes.WinDLL('kernel32', use_last_error=True)
    _ntdll = ctypes.WinDLL('ntdll', use_last_error=True)

    _PROCESS_TERMINATE = 0x0001
    _PROCESS_SET_QUOTA = 0x0100
    _PROCESS_SUSPEND_RESUME = 0x0800
    _PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
    _STILL_ACTIVE = 259
    _JOB_OBJECT_BASIC_PROCESS_ID_LIST = 3
    _PTR_SIZE = ctypes.sizeof(ctypes.c_size_t)

    class _FILETIME(ctypes.Structure):
        _fields_ = [
            ('dwLowDateTime', wintypes.DWORD),
            ('dwHighDateTime', wintypes.DWORD),
        ]

    _kernel32.CreateJobObjectW.restype = wintypes.HANDLE
    _kernel32.CreateJobObjectW.argtypes = [wintypes.LPVOID, wintypes.LPCWSTR]
    _kernel32.AssignProcessToJobObject.restype = wintypes.BOOL
    _kernel32.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    _kernel32.OpenProcess.restype = wintypes.HANDLE
    _kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    _kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    _kernel32.CloseHandle.restype = wintypes.BOOL
    _kernel32.QueryInformationJobObject.restype = wintypes.BOOL
    _kernel32.QueryInformationJobObject.argtypes = [
        wintypes.HANDLE, ctypes.c_int, wintypes.LPVOID,
        wintypes.DWORD, ctypes.POINTER(wintypes.DWORD),
    ]
    _kernel32.SetProcessWorkingSetSize.restype = wintypes.BOOL
    _kernel32.SetProcessWorkingSetSize.argtypes = [
        wintypes.HANDLE, ctypes.c_size_t, ctypes.c_size_t,
    ]
    _kernel32.GetProcessTimes.restype = wintypes.BOOL
    _kernel32.GetProcessTimes.argtypes = [
        wintypes.HANDLE, ctypes.POINTER(_FILETIME), ctypes.POINTER(_FILETIME),
        ctypes.POINTER(_FILETIME), ctypes.POINTER(_FILETIME),
    ]
    _kernel32.GetExitCodeProcess.restype = wintypes.BOOL
    _kernel32.GetExitCodeProcess.argtypes = [
        wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD),
    ]
    _ntdll.NtSuspendProcess.restype = ctypes.c_long
    _ntdll.NtSuspendProcess.argtypes = [wintypes.HANDLE]
    _ntdll.NtResumeProcess.restype = ctypes.c_long
    _ntdll.NtResumeProcess.argtypes = [wintypes.HANDLE]


def _open(pid, access):
    if not IS_WIN:
        return None
    return _kernel32.OpenProcess(access, False, int(pid))


def process_alive(pid):
    if not IS_WIN or not pid:
        return False
    handle = _open(pid, _PROCESS_QUERY_LIMITED_INFORMATION)
    if not handle:
        return False
    try:
        code = wintypes.DWORD()
        return bool(_kernel32.GetExitCodeProcess(handle, ctypes.byref(code))) and code.value == _STILL_ACTIVE
    except Exception:
        return False
    finally:
        _kernel32.CloseHandle(handle)


def create_time(pid):
    if not IS_WIN or not pid:
        return None
    handle = _open(pid, _PROCESS_QUERY_LIMITED_INFORMATION)
    if not handle:
        return None
    try:
        created = _FILETIME()
        exited = _FILETIME()
        kernel = _FILETIME()
        user = _FILETIME()
        if not _kernel32.GetProcessTimes(
                handle, ctypes.byref(created), ctypes.byref(exited),
                ctypes.byref(kernel), ctypes.byref(user)):
            return None
        ticks = (created.dwHighDateTime << 32) | created.dwLowDateTime
        return (ticks - 116444736000000000) / 10000000.0
    except Exception:
        return None
    finally:
        _kernel32.CloseHandle(handle)


def suspend_pid(pid):
    if not IS_WIN or not pid:
        return False
    handle = _open(pid, _PROCESS_SUSPEND_RESUME)
    if not handle:
        return False
    try:
        return _ntdll.NtSuspendProcess(handle) == 0
    except Exception:
        return False
    finally:
        _kernel32.CloseHandle(handle)


def resume_pid(pid):
    if not IS_WIN or not pid:
        return False
    handle = _open(pid, _PROCESS_SUSPEND_RESUME)
    if not handle:
        return False
    try:
        return _ntdll.NtResumeProcess(handle) == 0
    except Exception:
        return False
    finally:
        _kernel32.CloseHandle(handle)


def trim_pid(pid):
    if not IS_WIN or not pid:
        return False
    handle = _open(pid, _PROCESS_SET_QUOTA)
    if not handle:
        return False
    try:
        return bool(_kernel32.SetProcessWorkingSetSize(
            handle, ctypes.c_size_t(-1).value, ctypes.c_size_t(-1).value))
    except Exception:
        return False
    finally:
        _kernel32.CloseHandle(handle)


class WinJob:
    def __init__(self):
        if not IS_WIN:
            raise OSError('Windows job objects are not available')
        self.handle = _kernel32.CreateJobObjectW(None, None)
        if not self.handle:
            raise OSError(ctypes.get_last_error(), 'CreateJobObjectW failed')

    def assign(self, pid):
        if not self.handle or not pid:
            return False
        handle = _open(pid, _PROCESS_SET_QUOTA | _PROCESS_TERMINATE)
        if not handle:
            return False
        try:
            return bool(_kernel32.AssignProcessToJobObject(self.handle, handle))
        except Exception:
            return False
        finally:
            _kernel32.CloseHandle(handle)

    def pids(self):
        if not IS_WIN or not self.handle:
            return []
        count = 32
        while True:
            size = 8 + count * _PTR_SIZE
            buffer = ctypes.create_string_buffer(size)
            returned = wintypes.DWORD(0)
            ok = _kernel32.QueryInformationJobObject(
                self.handle, _JOB_OBJECT_BASIC_PROCESS_ID_LIST,
                buffer, size, ctypes.byref(returned))
            raw = buffer.raw
            assigned, listed = struct.unpack_from('II', raw, 0)
            if not ok and assigned == 0:
                return []
            if listed < assigned and count < assigned:
                count = assigned
                continue
            values = (ctypes.c_size_t * listed).from_buffer_copy(
                raw[8:8 + listed * _PTR_SIZE])
            return list(values)

    def close(self):
        if getattr(self, 'handle', None):
            try:
                _kernel32.CloseHandle(self.handle)
            except Exception:
                pass
            self.handle = None

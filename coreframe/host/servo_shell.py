"""Native Win32 shell for servoshell: the window, the page, the focus.

CoreFrame's host window owns the taskbar entry, title bar, icon and window
modes; servoshell runs as a child process and its window is reparented as a
WS_CHILD clipped by the height of its own browser chrome (tabs + URL bar). The
page reports its viewport through /api/window/metrics so that chrome height is
measured at runtime, not hard-coded; nothing here knows Servo internals.

No fork of Servo. This is the shell that CoreFrame launches for engine=servo.
"""
from __future__ import annotations

import ctypes
import os
import time
from ctypes import wintypes

import coreframe.host.servo as servo

IS_WIN = os.name == 'nt'

# The page reports its viewport here (POST /api/window/metrics).
PAGE_METRICS = {}

# ── Pure helpers (testable off Windows) ─────────────────────────────────

DEFAULT_CHROME = 58  # servoshell 0.9.0 at 100%: tab strip + toolbar

# Keys servoshell intercepts before the page sees them when the page has focus.
# (Ctrl+T/W/N/Q, Ctrl+1..9, Ctrl+PageUp/Down, Alt+Left/Right) plus the ones only
# the egui toolbar uses (Ctrl+L, Alt+D) that must never reach the hidden chrome.
_BLOCKED_CTRL = {0x54, 0x57, 0x4E, 0x51, 0x4C, 0x44, 0x21, 0x22} | set(range(0x31, 0x3A))
_BLOCKED_ALT = {0x25, 0x27, 0x44}


def is_blocked_shortcut(vk, ctrl=False, alt=False):
    """True when the key would be eaten by servoshell's hidden browser UI."""
    if ctrl and vk in _BLOCKED_CTRL:
        return True
    if alt and vk in _BLOCKED_ALT:
        return True
    return False


def is_system_key(vk, alt=False):
    """Keys the shell must never swallow while the page is not focused:
    Alt+Tab, Alt+F4, the Windows key and friends belong to the OS/user."""
    if vk in (0x5B, 0x5C):          # LWIN / RWIN
        return True
    if alt and vk in (0x09, 0x73, 0x20):  # Alt+Tab, Alt+F4, Alt+Space
        return True
    return False


def chrome_height(client_h, inner_h=None, dpr=1.0, default=DEFAULT_CHROME):
    """Chrome height from the viewport the page reports, in physical pixels.

    client_h: servoshell window client height. inner_h * dpr: page viewport
    height in physical pixels. Without metrics, the default scaled is used.
    """
    if not inner_h or dpr <= 0:
        return default
    value = int(round(client_h - inner_h * dpr))
    if value < 0 or value > 240:
        return default
    return value


# ── Win32 ───────────────────────────────────────────────────────────────

_WS_POPUP = 0x80000000
_WS_CHILD = 0x40000000
_WS_VISIBLE = 0x10000000
_WS_OVERLAPPEDWINDOW = 0x00CF0000
_WS_CAPTION = 0x00C00000
_WS_THICKFRAME = 0x00040000
_WS_SYSMENU = 0x00080000
_WS_MINIMIZEBOX = 0x00020000
_WS_MAXIMIZEBOX = 0x00010000
_GWL_STYLE = -16

_WM_DESTROY = 0x0002
_WM_SIZE = 0x0005
_WM_ACTIVATE = 0x0006
_WM_CLOSE = 0x0010
_WM_TIMER = 0x0113
_WM_APP = 0x8000

_SW_SHOW = 5
_SW_RESTORE = 9
_SW_MINIMIZE = 6
_SW_MAXIMIZE = 3

_SWP_NOZORDER = 0x0004
_SWP_NOACTIVATE = 0x0010
_SWP_SHOWWINDOW = 0x0040

_WH_KEYBOARD_LL = 13
_WH_MOUSE_LL = 14
_WM_LBUTTONDOWN = 0x0201
_WM_KEYDOWN = 0x0100
_WM_SYSKEYDOWN = 0x0104
_VK_CONTROL = 0x11
_VK_MENU = 0x12
_VK_TAB = 0x09

_SPI_GETWORKAREA = 0x0030


class _KBDLLHOOKSTRUCT(ctypes.Structure):
    _fields_ = [('vkCode', wintypes.DWORD), ('scanCode', wintypes.DWORD),
                ('flags', wintypes.DWORD), ('time', wintypes.DWORD),
                ('dwExtraInfo', ctypes.c_size_t)]


class _MSLLHOOKSTRUCT(ctypes.Structure):
    _fields_ = [('pt', wintypes.POINT), ('mouseData', wintypes.DWORD),
                ('flags', wintypes.DWORD), ('time', wintypes.DWORD),
                ('dwExtraInfo', ctypes.c_size_t)]


class _WNDCLASSW(ctypes.Structure):
    _fields_ = [('style', wintypes.UINT), ('lpfnWndProc', ctypes.c_void_p),
                ('cbClsExtra', ctypes.c_int), ('cbWndExtra', ctypes.c_int),
                ('hInstance', wintypes.HINSTANCE), ('hIcon', wintypes.HICON),
                ('hCursor', wintypes.HANDLE), ('hbrBackground', wintypes.HBRUSH),
                ('lpszMenuName', wintypes.LPCWSTR), ('lpszClassName', wintypes.LPCWSTR)]


class ServoShell:
    """Win32 host window around a servoshell child window."""

    def __init__(self, servo_path, url, mode='windowed', width=1280, height=800,
                 title='CoreFrame', icon_path=''):
        self.servo_path = servo_path
        self.url = url
        self.mode = mode if mode in ('windowed', 'frameless', 'fullscreen') else 'windowed'
        self.width = width
        self.height = height
        self.title = title
        self.icon_path = icon_path
        self.proc = None
        self.child = None
        self.hwnd = None
        self.chrome = DEFAULT_CHROME
        self.page_focused = False
        self._chrome_tried = 0
        # lazy: ctypes.windll only exists on Windows
        self._user32 = ctypes.windll.user32 if IS_WIN else None
        self._kernel32 = ctypes.windll.kernel32 if IS_WIN else None
        self._hooks = []
        self._saved_rect = None
        self._wndproc_ref = None
        self._focus_due = 0.0
        self._setup_protos()

    def _setup_protos(self):
        if not IS_WIN:
            return
        u = self._user32
        k = self._kernel32
        u.GetWindowLongW.restype = ctypes.c_ssize_t
        u.GetWindowLongW.argtypes = [wintypes.HWND, ctypes.c_int]
        u.SetWindowLongW.restype = ctypes.c_ssize_t
        u.SetWindowLongW.argtypes = [wintypes.HWND, ctypes.c_int, ctypes.c_ssize_t]
        u.SetParent.restype = wintypes.HWND
        u.SetParent.argtypes = [wintypes.HWND, wintypes.HWND]
        u.SetWindowPos.restype = wintypes.BOOL
        u.SetWindowPos.argtypes = [wintypes.HWND, wintypes.HWND, ctypes.c_int, ctypes.c_int,
                                   ctypes.c_int, ctypes.c_int, wintypes.UINT]
        u.GetClientRect.restype = wintypes.BOOL
        u.GetClientRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
        u.GetWindowRect.restype = wintypes.BOOL
        u.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
        u.ShowWindow.restype = wintypes.BOOL
        u.ShowWindow.argtypes = [wintypes.HWND, ctypes.c_int]
        u.SetForegroundWindow.restype = wintypes.BOOL
        u.SetForegroundWindow.argtypes = [wintypes.HWND]
        u.DestroyWindow.restype = wintypes.BOOL
        u.DestroyWindow.argtypes = [wintypes.HWND]
        u.PostMessageW.restype = wintypes.BOOL
        u.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
        u.PostQuitMessage.restype = None
        u.PostQuitMessage.argtypes = [ctypes.c_int]
        u.GetMessageW.restype = wintypes.BOOL
        u.GetMessageW.argtypes = [ctypes.POINTER(wintypes.MSG), wintypes.HWND, wintypes.UINT, wintypes.UINT]
        u.TranslateMessage.restype = wintypes.BOOL
        u.TranslateMessage.argtypes = [ctypes.POINTER(wintypes.MSG)]
        u.DispatchMessageW.restype = ctypes.c_ssize_t
        u.DispatchMessageW.argtypes = [ctypes.POINTER(wintypes.MSG)]
        u.SetTimer.restype = ctypes.c_size_t
        u.SetTimer.argtypes = [wintypes.HWND, ctypes.c_size_t, wintypes.UINT, ctypes.c_void_p]
        u.KillTimer.restype = wintypes.BOOL
        u.KillTimer.argtypes = [wintypes.HWND, ctypes.c_size_t]
        u.GetAncestor.restype = wintypes.HWND
        u.GetAncestor.argtypes = [wintypes.HWND, wintypes.UINT]
        u.IsWindowVisible.restype = wintypes.BOOL
        u.IsWindowVisible.argtypes = [wintypes.HWND]
        u.GetWindowTextLengthW.restype = ctypes.c_int
        u.GetWindowTextLengthW.argtypes = [wintypes.HWND]
        u.GetWindowTextW.restype = ctypes.c_int
        u.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
        u.GetWindowThreadProcessId.restype = ctypes.c_uint32
        u.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.c_void_p]
        k.GetModuleHandleW.restype = wintypes.HMODULE
        k.GetModuleHandleW.argtypes = [wintypes.LPCWSTR]
        k.GetCurrentThreadId.restype = ctypes.c_uint32
        u.LoadCursorW.restype = wintypes.HANDLE
        u.LoadCursorW.argtypes = [wintypes.HINSTANCE, ctypes.c_void_p]
        u.UpdateWindow.restype = wintypes.BOOL
        u.UpdateWindow.argtypes = [wintypes.HWND]
        u.GetDesktopWindow.restype = wintypes.HWND
        u.SystemParametersInfoW.restype = wintypes.BOOL
        u.SystemParametersInfoW.argtypes = [wintypes.UINT, wintypes.UINT, ctypes.c_void_p, wintypes.UINT]
        u.GetKeyState.restype = ctypes.c_short
        u.GetKeyState.argtypes = [ctypes.c_int]
        u.GetForegroundWindow.restype = wintypes.HWND

    # -- public API (called from Flask routes / the launcher) ------------

    def focus(self):
        if self.hwnd and self._user32:
            self._user32.ShowWindow(self.hwnd, _SW_RESTORE)
            self._user32.SetForegroundWindow(self.hwnd)
            self._focus_child()

    def minimize(self):
        if self.hwnd and self._user32:
            self._user32.ShowWindow(self.hwnd, _SW_MINIMIZE)

    def close(self):
        if self.hwnd and self._user32:
            self._user32.PostMessageW(self.hwnd, _WM_CLOSE, 0, 0)

    def set_mode(self, mode):
        """windowed / frameless / fullscreen on the host window."""
        if mode not in ('windowed', 'frameless', 'fullscreen'):
            return False
        self.mode = mode
        if not self.hwnd or not self._user32:
            return False
        try:
            self._apply_mode()
            return True
        except Exception:
            return False

    # -- startup ---------------------------------------------------------

    def run(self):
        """Create the servoshell process and the host window; blocks.

        Returns False when servoshell never produced a window (the launcher
        then falls back to WebView2). Returns True after the loop exited.
        """
        if not IS_WIN:
            return False
        if not os.path.isfile(self.servo_path):
            return False
        self.proc = servo.spawn(self.servo_path, self.url, self.mode)
        if self.proc is None:
            return False
        try:
            from coreframe.host import servo_view
            servo_view.assign_to_kill_on_close_job(self.proc)
        except Exception:
            pass
        self.child = servo.wait_for_window(self.proc.pid, timeout=20)
        if not self.child:
            servo.terminate(self.proc)
            return False
        self._create_host()
        if not self.hwnd:
            servo.terminate(self.proc)
            return False
        self._embed()
        self._install_hooks()
        self._focus_child()
        self._loop()
        return True

    def _create_host(self):
        u = self._user32
        k = self._kernel32
        hinst = k.GetModuleHandleW(None)
        u.CreateWindowExW.restype = wintypes.HWND
        u.CreateWindowExW.argtypes = [wintypes.DWORD, wintypes.LPCWSTR, wintypes.LPCWSTR,
                                      wintypes.DWORD, ctypes.c_int, ctypes.c_int,
                                      ctypes.c_int, ctypes.c_int, wintypes.HWND,
                                      wintypes.HMENU, wintypes.HINSTANCE, wintypes.LPVOID]
        u.DefWindowProcW.restype = ctypes.c_ssize_t
        u.DefWindowProcW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
        u.RegisterClassW.restype = wintypes.ATOM
        u.RegisterClassW.argtypes = [ctypes.POINTER(_WNDCLASSW)]
        wndproc = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, wintypes.HWND, wintypes.UINT,
                                     wintypes.WPARAM, wintypes.LPARAM)(self._wndproc)
        self._wndproc_ref = wndproc
        wc = _WNDCLASSW()
        wc.style = 0
        wc.lpfnWndProc = ctypes.cast(wndproc, ctypes.c_void_p).value
        wc.hInstance = hinst
        wc.hCursor = u.LoadCursorW(None, 32512)  # IDC_ARROW
        wc.hbrBackground = 6  # COLOR_WINDOW+1 (dark page paints itself; avoid white flash with 0?)
        wc.lpszClassName = 'CoreFrameServoShell'
        u.RegisterClassW(ctypes.byref(wc))
        if self.icon_path and os.path.isfile(self.icon_path):
            try:
                u.LoadImageW.restype = wintypes.HICON
                u.LoadImageW.argtypes = [wintypes.HINSTANCE, wintypes.LPCWSTR, wintypes.UINT,
                                         ctypes.c_int, ctypes.c_int, wintypes.UINT]
                icon = u.LoadImageW(None, self.icon_path, 1, 0, 0, 0x0010)  # IMAGE_ICON, LR_LOADFROMFILE
                if icon:
                    wc.hIcon = icon
            except Exception:
                pass
        u.CreateWindowExW.argtypes = [wintypes.DWORD, wintypes.LPCWSTR, wintypes.LPCWSTR,
                                      wintypes.DWORD, ctypes.c_int, ctypes.c_int,
                                      ctypes.c_int, ctypes.c_int, wintypes.HWND,
                                      wintypes.HMENU, wintypes.HINSTANCE, wintypes.LPVOID]
        u.CreateWindowExW.restype = wintypes.HWND
        self.hwnd = u.CreateWindowExW(0, 'CoreFrameServoShell', self.title,
                                      _WS_OVERLAPPEDWINDOW | _WS_VISIBLE,
                                      100, 100, self.width, self.height, 0, 0, hinst, None)
        u.ShowWindow(self.hwnd, _SW_SHOW)
        u.UpdateWindow(self.hwnd)

    def _wndproc(self, hwnd, msg, wparam, lparam):
        try:
            if msg == _WM_ACTIVATE:
                if wparam & 0xFFFF:  # WA_ACTIVE / WA_CLICKACTIVE
                    # Deferred: SetFocus child from inside the activation message
                    # loses the race with Windows' own focus assignment and the
                    # WebView never hears the keyboard. Let the activation settle
                    # first, then hand focus to the winit window.
                    self._focus_due = time.monotonic() + 0.15
                else:
                    self.page_focused = False
            elif msg == _WM_SIZE:
                self._layout()
            elif msg == _WM_TIMER:
                self._tick()
            elif msg == _WM_CLOSE:
                servo.terminate(self.proc)
                self._user32.DestroyWindow(hwnd)
                return 0
            elif msg == _WM_DESTROY:
                servo.terminate(self.proc)
                if self.hwnd:
                    self._user32.KillTimer(self.hwnd, 1)
                self.hwnd = None
                self._user32.PostQuitMessage(0)
                return 0
        except Exception:
            pass
        return self._user32.DefWindowProcW(hwnd, msg, wparam, lparam)

    def _loop(self):
        msg = wintypes.MSG()
        u = self._user32
        u.SetTimer(self.hwnd, 1, 250, None)
        while u.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            u.TranslateMessage(ctypes.byref(msg))
            u.DispatchMessageW(ctypes.byref(msg))

    def _embed(self):
        u = self._user32
        st = u.GetWindowLongW(self.child, _GWL_STYLE)
        u.SetWindowLongW(self.child, _GWL_STYLE,
                         (st & ~(_WS_POPUP | _WS_CAPTION | _WS_THICKFRAME | _WS_SYSMENU
                                 | _WS_MINIMIZEBOX | _WS_MAXIMIZEBOX))
                         | _WS_CHILD | _WS_VISIBLE)
        u.SetParent(self.child, self.hwnd)
        self._layout()

    def _child_rect(self):
        rc = wintypes.RECT()
        self._user32.GetClientRect(self.child, ctypes.byref(rc))
        return rc.right, rc.bottom

    def _host_client_rect(self):
        rc = wintypes.RECT()
        self._user32.GetClientRect(self.hwnd, ctypes.byref(rc))
        return rc.right, rc.bottom

    def _layout(self):
        if not (self.hwnd and self.child):
            return
        cw, ch = self._host_client_rect()
        # Measure the chrome from the page's viewport once it reports it.
        metrics = PAGE_METRICS
        if metrics.get('innerHeight'):
            _, child_h = self._child_rect()
            measured = chrome_height(child_h, metrics.get('innerHeight'), float(metrics.get('dpr') or 1))
            if measured != self.chrome:
                self.chrome = measured
        self._user32.SetWindowPos(self.child, 0, 0, -self.chrome, cw, ch + self.chrome,
                                  _SWP_NOZORDER | _SWP_NOACTIVATE | _SWP_SHOWWINDOW)

    def _focus_child(self):
        if not self.child or not self._user32:
            return
        try:
            k = self._kernel32
            u = self._user32
            k.GetCurrentThreadId.restype = ctypes.c_uint32
            u.GetWindowThreadProcessId.restype = ctypes.c_uint32
            u.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.c_void_p]
            u.AttachThreadInput.argtypes = [ctypes.c_uint32, ctypes.c_uint32, wintypes.BOOL]
            u.SetFocus.argtypes = [wintypes.HWND]
            tid_ours = k.GetCurrentThreadId()
            tid_servo = u.GetWindowThreadProcessId(self.child, None)
            u.AttachThreadInput(tid_ours, tid_servo, True)
            u.SetFocus(self.child)
            u.AttachThreadInput(tid_ours, tid_servo, False)
        except Exception:
            pass

    def _tick(self):
        if self.proc is not None and self.proc.poll() is not None:
            self.close()
            return
        if self._focus_due and time.monotonic() >= self._focus_due:
            self._focus_due = 0.0
            self._focus_child()
            self._restore_page_focus()
        self._layout()

    def _restore_page_focus(self):
        """Re-focus the WebView after activation without asking for a click.

        A posted left click at the page's inert focus point (the topbar brand)
        makes winit give the WebView focus again; pointing it at a neutral spot
        keeps the page's real controls untouched.
        """
        if self.page_focused or not self.child or not self._user32:
            return
        try:
            if self._user32.GetForegroundWindow() not in (self.hwnd, self.child):
                return
            fp = PAGE_METRICS.get('focusPoint') or {}
            fx = int(fp.get('x', 8)); fy = int(fp.get('y', 8))
            dpr = float(PAGE_METRICS.get('dpr') or 1) or 1.0
            x = max(0, int(fx * dpr))
            y = max(0, int(self.chrome + fy * dpr))
            lp = ((y & 0xFFFF) << 16) | (x & 0xFFFF)
            self._user32.PostMessageW(self.child, 0x0201, 1, lp)   # WM_LBUTTONDOWN
            self._user32.PostMessageW(self.child, 0x0202, 0, lp)   # WM_LBUTTONUP
            self.page_focused = True
        except Exception:
            pass

    def _apply_mode(self):
        u = self._user32
        if self.mode == 'windowed':
            u.SetWindowLongW(self.hwnd, _GWL_STYLE, _WS_OVERLAPPEDWINDOW)
            u.ShowWindow(self.hwnd, _SW_RESTORE)
            u.SetWindowPos(self.hwnd, 0, 120, 90, self.width, self.height,
                           _SWP_NOZORDER | _SWP_SHOWWINDOW)
            self._layout()
            self._focus_child()
            return
        if self._saved_rect is None:
            rc = wintypes.RECT()
            u.GetWindowRect(self.hwnd, ctypes.byref(rc))
            self._saved_rect = (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top)
        u.SetWindowLongW(self.hwnd, _GWL_STYLE, _WS_POPUP | _WS_VISIBLE)
        rect = wintypes.RECT()
        if self.mode == 'frameless':
            u.SystemParametersInfoW(_SPI_GETWORKAREA, 0, ctypes.byref(rect), 0)
        else:
            u.GetWindowRect(u.GetDesktopWindow(), ctypes.byref(rect))
        u.SetWindowPos(self.hwnd, 0, rect.left, rect.top,
                       rect.right - rect.left, rect.bottom - rect.top,
                       _SWP_NOZORDER | _SWP_SHOWWINDOW)
        self._layout()
        self._focus_child()

    # -- hooks: the page keeps the keyboard, the hidden chrome never gets it

    def _install_hooks(self):
        u = self._user32
        u.CallNextHookEx.restype = ctypes.c_ssize_t
        u.CallNextHookEx.argtypes = [ctypes.c_void_p, ctypes.c_int, wintypes.WPARAM, wintypes.LPARAM]
        u.SetWindowsHookExW.restype = ctypes.c_void_p
        u.SetWindowsHookExW.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, wintypes.DWORD]
        HOOKPROC = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, ctypes.c_int, wintypes.WPARAM, wintypes.LPARAM)

        def kbd(nCode, wParam, lParam):
            try:
                if nCode >= 0 and self._ours():
                    if wParam in (_WM_KEYDOWN, _WM_SYSKEYDOWN):
                        info = ctypes.cast(lParam, ctypes.POINTER(_KBDLLHOOKSTRUCT)).contents
                        ctrl = self._user32.GetKeyState(_VK_CONTROL) & 0x8000
                        alt = self._user32.GetKeyState(_VK_MENU) & 0x8000
                        if not self.page_focused:
                            if not (is_system_key(info.vkCode, alt=bool(alt)) or alt):
                                return 1
                        elif is_blocked_shortcut(info.vkCode, ctrl=bool(ctrl), alt=bool(alt)):
                            return 1
            except Exception:
                pass
            return self._user32.CallNextHookEx(None, nCode, wParam, lParam)

        def mouse(nCode, wParam, lParam):
            try:
                if nCode >= 0 and wParam == _WM_LBUTTONDOWN and self.child:
                    ms = ctypes.cast(lParam, ctypes.POINTER(_MSLLHOOKSTRUCT)).contents
                    rc = wintypes.RECT()
                    self._user32.GetWindowRect(self.child, ctypes.byref(rc))
                    if rc.left <= ms.pt.x <= rc.right and rc.top <= ms.pt.y <= rc.bottom:
                        self.page_focused = True
            except Exception:
                pass
            return self._user32.CallNextHookEx(None, nCode, wParam, lParam)

        self._kbd_proc = HOOKPROC(kbd)
        self._mouse_proc = HOOKPROC(mouse)
        self._kbd_hook = u.SetWindowsHookExW(_WH_KEYBOARD_LL, self._kbd_proc, None, 0)
        self._mouse_hook = u.SetWindowsHookExW(_WH_MOUSE_LL, self._mouse_proc, None, 0)

    def _ours(self):
        fg = self._user32.GetForegroundWindow()
        return bool(fg) and fg in (self.hwnd, self.child)

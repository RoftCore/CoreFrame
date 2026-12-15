"""Pure logic of the servoshell Win32 shell (no window, no servoshell)."""
from coreframe.host import servo_shell as shell


def test_blocked_shortcuts_are_the_hidden_browser_ones():
    assert shell.is_blocked_shortcut(0x54, ctrl=True)   # Ctrl+T new tab
    assert shell.is_blocked_shortcut(0x57, ctrl=True)   # Ctrl+W close webview
    assert shell.is_blocked_shortcut(0x4E, ctrl=True)   # Ctrl+N new window
    assert shell.is_blocked_shortcut(0x51, ctrl=True)   # Ctrl+Q quit
    assert shell.is_blocked_shortcut(0x4C, ctrl=True)   # Ctrl+L address bar
    assert shell.is_blocked_shortcut(0x21, ctrl=True)   # Ctrl+PageUp
    assert shell.is_blocked_shortcut(0x35, ctrl=True)   # Ctrl+5 tab
    assert shell.is_blocked_shortcut(0x25, alt=True)    # Alt+Left back
    assert shell.is_blocked_shortcut(0x27, alt=True)    # Alt+Right forward


def test_normal_keys_are_not_blocked():
    assert not shell.is_blocked_shortcut(0x41, ctrl=True)  # Ctrl+A
    assert not shell.is_blocked_shortcut(0x54)             # plain T
    assert not shell.is_blocked_shortcut(0x25)             # plain Left


def test_system_keys_reach_the_os_while_the_page_is_not_focused():
    assert shell.is_system_key(0x5B)                    # LWIN
    assert shell.is_system_key(0x5C)                    # RWIN
    assert shell.is_system_key(0x09, alt=True)          # Alt+Tab
    assert shell.is_system_key(0x73, alt=True)          # Alt+F4
    assert not shell.is_system_key(0x09)                # plain Tab is swallowed
    assert not shell.is_system_key(0x41)


def test_chrome_height_from_page_viewport():
    assert shell.chrome_height(658, 600, 1.0) == 58
    assert shell.chrome_height(1290, 1200, 1.0) == 90
    assert shell.chrome_height(690, 600, 1.0) == 90   # scaled viewport
    # No chrome reported by the page stays zero; missing metrics fall back.
    assert shell.chrome_height(600, 600, 1.0) == 0
    assert shell.chrome_height(658, None) == shell.DEFAULT_CHROME
    assert shell.chrome_height(658, 600, 0) == shell.DEFAULT_CHROME


def test_chrome_height_scaled_display():
    # 125% scaling: the page reports CSS pixels, the window is in physical ones.
    assert shell.chrome_height(822, 600, 1.25) == 72
    assert shell.chrome_height(750 + 58, 600, 1.25) == 58
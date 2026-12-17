# PyInstaller spec for the Linux onefile.
#
# It exists because the CLI cannot filter the collected binaries. Bundling the
# GLib stack is what broke v1.2.8 on Debian 13: PyInstaller follows _gi.so into
# the builder's libglib-2.0.so.0, and that copy was built against glibc 2.43
# (Ubuntu 26.04), so every older distribution answered "GLIBC_2.43 not found".
# _gi.so itself only needs GLIBC_2.14 and the bootloader 2.14, so dropping the
# distro libraries makes the binary portable again: GLib, GIO, gobject,
# girepository, libffi and pcre2 come from the machine, exactly like a source run.
#
# Build:  pyinstaller --noconfirm --clean tools/linux.spec --distpath dist

from PyInstaller.utils.hooks import collect_all
import os

# The spec lives in tools/, so every path is anchored to the project root
# (PyInstaller defines SPECPATH as the spec's directory).
ROOT = os.path.dirname(os.path.abspath(SPECPATH))

datas = [
    (os.path.join(ROOT, 'static'), 'static'),
    (os.path.join(ROOT, 'extensions', 'fortune_cookie'), 'extensions/fortune_cookie'),
    (os.path.join(ROOT, 'extensions', 'command_palette'), 'extensions/command_palette'),
]
binaries = []
hiddenimports = []

_ssl_datas, _ssl_binaries, _ssl_hidden = collect_all('ssl')
datas += _ssl_datas
binaries += _ssl_binaries
hiddenimports += _ssl_hidden

hiddenimports += [
    'engineio.async_drivers.threading',
    'eventlet',
    'psutil',
    'requests',
    'PIL.Image',
    'PIL._imaging',
    'PIL._imagingcms',
    'PIL._imagingft',
    'gi',
    'webview',
    'webview.platforms.gtk',
]

a = Analysis(
    [os.path.join(ROOT, 'run_coreframe.pyw')],
    pathex=[],
    binaries=binaries,
    datas=datas,
    hiddenimports=hiddenimports,
    hookspath=[os.path.join(ROOT, 'hooks')],
    runtime_hooks=[],
    excludes=[
        'numpy',
        'pythoncom',
        # The namespaces stay on the system, like GTK itself: bundling them
        # drags the toolkit and its pixbuf loaders into the archive.
        'gi.repository.Gtk',
        'gi.repository.Gdk',
        'gi.repository.GLib',
        'gi.repository.GObject',
        'gi.repository.Gio',
        'gi.repository.WebKit2',
        'gi.repository.GdkPixbuf',
    ],
)

# Distribution libraries: never bundle these (see the header).
_DROP = (
    'libglib-2.0.so',
    'libgobject-2.0.so',
    'libgio-2.0.so',
    'libgmodule-2.0.so',
    'libgirepository-',
    'libffi.so',
    'libpcre2-8.so',
    'libz.so',
    'libc.so',
    'libm.so',
    'libpthread.so',
    'libdl.so',
    'librt.so',
)
a.binaries = [b for b in a.binaries if not any(d in b[0] for d in _DROP)]

pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    a.binaries,
    a.datas,
    [],
    name='CoreFrame',
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=False,
    console=False,
)

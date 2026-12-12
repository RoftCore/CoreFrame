"""Build the Linux .deb from the PyInstaller binary.

    python tools/build_deb.py                 # dist/CoreFrame -> dist/CoreFrame-Linux.deb

Layout: the binary lives in /opt/coreframe (a symlink in /usr/bin keeps PATH
clean), plus the desktop entry and the hicolor icon so the app appears in the
menu with its own face. PyGObject and WebKit2GTK stay system dependencies on
purpose: a frozen PyGObject aborts against a newer GLib typelib, which is why
the binary looks for the distro's gi at runtime (see run_coreframe.pyw).
"""
import argparse
import os
import shutil
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

INSTALL_DIR = '/opt/coreframe'
BIN_NAME = 'CoreFrame'
LINK = '/usr/bin/coreframe'
DESKTOP = 'coreframe.desktop'
ICON = 'coreframe.png'
ICON_DIR = '/usr/share/icons/hicolor/256x256/apps'
APPS_DIR = '/usr/share/applications'


def app_version():
    import re
    text = (ROOT / 'coreframe' / 'config.py').read_text(encoding='utf-8')
    return re.search(r"APP_VERSION\s*=\s*'([^']+)'", text).group(1)


def control_text(version, installed_kib):
    return (
        'Package: coreframe\n'
        f'Version: {version}\n'
        'Architecture: amd64\n'
        'Maintainer: RoftCore <roftcore@gmail.com>\n'
        f'Installed-Size: {installed_kib}\n'
        'Depends: libgirepository-2.0-0 | libgirepository-1.0-1, '
        'libglib2.0-0 (>= 2.74), libgtk-3-0, '
        'gir1.2-webkit2-4.1 | gir1.2-webkit2-4.0\n'
        'Recommends: adwaita-icon-theme, librsvg2-common\n'
        'Section: utils\n'
        'Priority: optional\n'
        'Homepage: https://github.com/RoftCore/CoreFrame\n'
        'Description: A desktop dashboard whose extensions are real OS processes\n'
        ' CoreFrame is a local desktop control center: every extension runs as its\n'
        ' own OS process with a declared permission level, and a versioned\n'
        ' marketplace installs them from the UI.\n'
        ' .\n'
        ' The window is WebKit2GTK through pywebview; PyGObject travels inside\n'
        ' the binary and the WebKit runtime comes from the distribution.\n'
    )


def stage(binary, version):
    stage_dir = Path(tempfile.mkdtemp(prefix='coreframe-deb-'))
    # dpkg-deb takes the staging root's mode for `./`: mkdtemp gives 0700.
    stage_dir.chmod(0o755)
    dest = stage_dir / INSTALL_DIR.lstrip('/') / BIN_NAME
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(binary, dest)
    dest.chmod(0o755)

    bin_dir = stage_dir / 'usr' / 'bin'
    bin_dir.mkdir(parents=True, exist_ok=True)
    link = bin_dir / 'coreframe'
    link.symlink_to(f'{INSTALL_DIR}/{BIN_NAME}')

    apps = stage_dir / APPS_DIR.lstrip('/')
    apps.mkdir(parents=True, exist_ok=True)
    shutil.copy2(ROOT / 'packaging' / 'linux' / DESKTOP, apps / DESKTOP)
    (apps / DESKTOP).chmod(0o644)

    icons = stage_dir / ICON_DIR.lstrip('/')
    icons.mkdir(parents=True, exist_ok=True)
    shutil.copy2(ROOT / 'packaging' / 'linux' / ICON, icons / ICON)
    (icons / ICON).chmod(0o644)

    debian = stage_dir / 'DEBIAN'
    debian.mkdir(parents=True, exist_ok=True)
    installed_kib = max(1, int(dest.stat().st_size / 1024))
    (debian / 'control').write_text(control_text(version, installed_kib), encoding='utf-8')
    (debian / 'control').chmod(0o644)
    return stage_dir


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--binary', default=str(ROOT / 'dist' / 'CoreFrame'))
    ap.add_argument('--out', default=str(ROOT / 'dist' / 'CoreFrame-Linux.deb'))
    ap.add_argument('--version', default=None)
    args = ap.parse_args()

    binary = Path(args.binary)
    if not binary.is_file():
        raise SystemExit(f'no binary at {binary} (build it first)')
    if not shutil.which('dpkg-deb'):
        raise SystemExit('dpkg-deb is missing: this runs on Debian/Ubuntu')

    version = args.version or app_version()
    staging = stage(binary, version)
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    if out.exists():
        out.unlink()
    subprocess.run(['dpkg-deb', '--build', '--root-owner-group', str(staging), str(out)], check=True)
    shutil.rmtree(staging, ignore_errors=True)
    print(f'{out.name}: {out.stat().st_size / 1048576:.1f} MB, version {version}')
    print(f'  {INSTALL_DIR}/{BIN_NAME} + {LINK} symlink, desktop entry and 256px icon')


if __name__ == '__main__':
    main()

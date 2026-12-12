"""Collect the Gtk typelibs, deliberately *not* its icons, themes and translations.

The stock hook sweeps GLib's share directory and drags the whole Adwaita icon theme
into the bundle. That copy then shadows the system theme in GTK's search path, and
because a frozen app has no gdk-pixbuf SVG loader configured, the first icon lookup
trips `gtkiconhelper.c: ensure_surface_for_gicon: assertion failed` and GTK bails
out - the app died on start with the bundled PyGObject (v1.2.6, WSL 2026-12-12).
The distro's icon theme and its loaders are the ones that work.
"""
from PyInstaller.utils.hooks import get_hook_config
from PyInstaller.utils.hooks.gi import GiModuleInfo


def hook(hook_api):
    module_versions = get_hook_config(hook_api, 'gi', 'module-versions')
    version = (module_versions or {}).get('Gtk', '3.0')

    module_info = GiModuleInfo('Gtk', version, hook_api=hook_api)
    if not module_info.available:
        return

    binaries, datas, hiddenimports = module_info.collect_typelib_data()
    hook_api.add_datas(datas)
    hook_api.add_binaries(binaries)
    hook_api.add_imports(*hiddenimports)

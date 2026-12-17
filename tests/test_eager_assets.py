import json
import os

from coreframe.routes.api.status import _ext_payload

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def test_payload_defaults_to_lazy_assets():
    assert _ext_payload('x', {}, {})['eager_assets'] is False


def test_payload_passes_eager_assets():
    assert _ext_payload('x', {'eager_assets': True}, {})['eager_assets'] is True


def test_asset_loader_bypasses_observer_for_eager():
    src = open(os.path.join(ROOT, 'static/js/app/03-assets.js'), encoding='utf-8').read()
    assert 'ext.eager_assets' in src


def test_bundled_palette_is_eager():
    path = os.path.join(ROOT, 'extensions/command_palette/extension.json')
    assert json.load(open(path, encoding='utf-8'))['eager_assets'] is True

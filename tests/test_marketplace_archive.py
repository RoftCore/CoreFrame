"""Windows-packed extension zips must install identically on Linux.

Image Gallery and OpenCore shipped ``static\\script.js`` members: on Linux
the backslash is a filename character, so the asset landed beside static/
and /ext-static/ 404'd. The installer now normalizes separators, and
refuses traversal, absolute paths and collisions before writing anything.
"""
import io
import json
import os
import sys
import zipfile

import pytest


def _zip(members):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, 'w') as archive:
        for name, content in members.items():
            archive.writestr(name, content)
    buffer.seek(0)
    return zipfile.ZipFile(buffer)


def _manifest(ext_id):
    return json.dumps({
        'id': ext_id, 'name': ext_id, 'version': '1.0',
        'permissions': {'level': 'basic'}, 'widgets': [],
        'js_modules': ['static/script.js'],
    })


_MAIN = 'class Extension:\n    def __init__(self, config):\n        self.config = config\n'


def test_normalize_backslash_separators():
    from coreframe.utils import _normalize_archive_member
    assert _normalize_archive_member('static\\script.js') == 'static/script.js'
    assert _normalize_archive_member('a\\b/c\\d.js') == 'a/b/c/d.js'
    assert _normalize_archive_member('./static/./script.js') == 'static/script.js'
    assert _normalize_archive_member('static\\') == 'static'


@pytest.mark.parametrize('name', [
    '../evil.txt', '..\\evil.txt', 'static/../../evil.txt',
    '/etc/passwd', '\\evil.txt', 'C:\\evil.txt', 'C:/evil.txt',
    '\\\\server\\share\\evil.txt',
])
def test_normalize_rejects_unsafe_paths(name):
    from coreframe.utils import _normalize_archive_member
    with pytest.raises(ValueError):
        _normalize_archive_member(name)


def test_plan_rejects_backslash_collision():
    from coreframe.utils import _plan_archive_extraction
    archive = _zip({'static\\script.js': 'a', 'static/script.js': 'b'})
    with pytest.raises(ValueError, match='collides'):
        _plan_archive_extraction(archive)


def test_plan_rejects_case_insensitive_collision():
    from coreframe.utils import _plan_archive_extraction
    archive = _zip({'Static/Script.js': 'a', 'static/script.js': 'b'})
    with pytest.raises(ValueError, match='collides'):
        _plan_archive_extraction(archive)


def test_plan_rejects_file_directory_collision():
    from coreframe.utils import _plan_archive_extraction
    archive = _zip({'static': 'a', 'static/script.js': 'b'})
    with pytest.raises(ValueError, match='both file and directory'):
        _plan_archive_extraction(archive)


def test_plan_allows_directory_entries():
    from coreframe.utils import _plan_archive_extraction

    class Info:
        def __init__(self, name):
            self.filename = name

        def is_dir(self):
            return self.filename.endswith('/')

    class Archive:
        def infolist(self):
            return [Info('static\\'), Info('static\\script.js')]

    # Windows' zipfile rewrites backslashes to '/' while writing, so use a
    # stub archive here to exercise the raw member names the installer sees.
    archive = Archive()
    assert _plan_archive_extraction(archive) == [('static\\script.js', 'static/script.js')]


def _install(client, monkeypatch, ext_id, members):
    from coreframe.routes import marketplace
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, 'w') as archive:
        for name, content in members.items():
            archive.writestr(name, content)
    payload = buffer.getvalue()
    registry = {'extensions': [{
        'id': ext_id, 'name': ext_id, 'version': '1.0',
        'download_url': 'https://example.invalid/ext.zip',
        'versions': [{'version': '1.0',
                      'download_url': 'https://example.invalid/ext.zip',
                      'sha256': ''}],
    }]}

    class FakeResponse:
        def read(self, *args):
            return payload

        def __enter__(self):
            return self

        def __exit__(self, *exc):
            return False

    monkeypatch.setattr(marketplace, '_fetch_registry', lambda timeout=10: registry)
    monkeypatch.setattr(marketplace.urllib.request, 'urlopen',
                        lambda *a, **k: FakeResponse())
    return client.post(f'/api/marketplace/install/{ext_id}?version=1.0')


def test_marketplace_install_normalizes_backslash_assets(client, monkeypatch):
    from coreframe.config import EXTENSIONS_DIR
    response = _install(client, monkeypatch, 'mkt_backslash', {
        'extension.json': _manifest('mkt_backslash'),
        'main.py': _MAIN,
        'static\\script.js': 'console.log(1)',
        'static\\style.css': 'body {}',
    })
    assert response.status_code in (200, 202), response.get_json()
    target = os.path.join(EXTENSIONS_DIR, 'mkt_backslash')
    with open(os.path.join(target, 'static', 'script.js'), encoding='utf-8') as f:
        assert f.read() == 'console.log(1)'
    assert os.path.exists(os.path.join(target, 'static', 'style.css'))
    assert 'static\\script.js' not in os.listdir(target)


def test_marketplace_install_normalizes_backslash_wrapper(client, monkeypatch):
    from coreframe.config import EXTENSIONS_DIR
    response = _install(client, monkeypatch, 'mkt_wrapped', {
        'mkt_wrapped\\extension.json': _manifest('mkt_wrapped'),
        'mkt_wrapped\\main.py': _MAIN,
        'mkt_wrapped\\static\\script.js': 'console.log(2)',
    })
    assert response.status_code in (200, 202), response.get_json()
    target = os.path.join(EXTENSIONS_DIR, 'mkt_wrapped')
    assert os.path.exists(os.path.join(target, 'extension.json'))
    assert os.path.exists(os.path.join(target, 'static', 'script.js'))


def test_marketplace_install_refuses_traversal(client, monkeypatch):
    from coreframe.config import EXTENSIONS_DIR
    response = _install(client, monkeypatch, 'mkt_traversal', {
        'extension.json': _manifest('mkt_traversal'),
        'main.py': _MAIN,
        '..\\evil.txt': 'pwned',
    })
    assert response.status_code == 500
    assert 'unsafe path' in response.get_json()['error']
    assert not os.path.exists(os.path.join(EXTENSIONS_DIR, 'evil.txt'))
    assert not os.path.exists(os.path.join(EXTENSIONS_DIR, 'mkt_traversal'))


def test_marketplace_list_marks_platform_compatibility(client, monkeypatch):
    from coreframe.routes import marketplace
    current = 'windows' if sys.platform.startswith('win') else 'linux'
    other = 'linux' if current == 'windows' else 'windows'
    registry = {'extensions': [
        {'id': 'here', 'platforms': [current]},
        {'id': 'elsewhere', 'platforms': [other]},
        {'id': 'everywhere', 'platforms': ['windows', 'linux']},
        {'id': 'undeclared'},
        {'id': 'empty', 'platforms': []},
    ]}
    monkeypatch.setattr(marketplace, 'MARKETPLACE_CACHE', None)
    monkeypatch.setattr(marketplace, '_fetch_registry', lambda timeout=10: registry)

    payload = client.get('/api/marketplace/list').get_json()

    assert payload['current_platform'] == current
    flags = {ext['id']: ext['platform_compatible'] for ext in payload['extensions']}
    assert flags == {'here': True, 'elsewhere': False, 'everywhere': True,
                     'undeclared': True, 'empty': True}
    # The cached registry stays unannotated; marking happens per response.
    assert 'platform_compatible' not in registry['extensions'][0]

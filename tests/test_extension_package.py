import io
import zipfile

import pytest


def test_package_extension_writes_one_manifest(client, extension_factory):
    ext = extension_factory('pkg_one')
    (ext / 'static').mkdir()
    (ext / 'static' / 'script.js').write_text('console.log(1)', encoding='utf-8')
    resp = client.get('/api/package_extension/pkg_one?author=RoftCore')
    assert resp.status_code == 200, resp.get_data(as_text=True)
    zf = zipfile.ZipFile(io.BytesIO(resp.data))
    names = zf.namelist()
    assert names.count('extension.json') == 1
    assert all('\\' not in name for name in names)
    assert 'static/script.js' in names
    assert b'"author": "RoftCore"' in zf.read('extension.json')


def test_duplicate_archive_member_is_rejected_with_clear_error():
    from coreframe.utils import _plan_archive_extraction
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, 'w') as zf:
        zf.writestr('extension.json', '{}')
        zf.writestr('extension.json', '{}')
    buf.seek(0)
    with pytest.raises(ValueError, match='duplicate path in archive'):
        _plan_archive_extraction(zipfile.ZipFile(buf))


def test_package_extension_rejects_colliding_assets(client, extension_factory):
    ext = extension_factory('pkg_dup', manifest_extra={'js_modules': ['script.js']})
    (ext / 'script.js').write_text('top-level', encoding='utf-8')
    (ext / 'static').mkdir()
    (ext / 'static' / 'script.js').write_text('inside static', encoding='utf-8')
    resp = client.get('/api/package_extension/pkg_dup')
    assert resp.status_code == 500
    assert 'duplicate path in archive' in resp.get_json()['error']

import sys

from coreframe.extensions.deps import _compute_missing_deps


def test_false_environment_marker_is_skipped(tmp_path):
    (tmp_path / 'requirements.txt').write_text(
        'cf-test-marker-xyz==1.0; python_version < "0"\n', encoding='utf-8')
    assert _compute_missing_deps(str(tmp_path)) == []


def test_true_environment_marker_is_reported(tmp_path):
    line = 'cf-test-marker-xyz==1.0; python_version >= "0"'
    (tmp_path / 'requirements.txt').write_text(line + '\n', encoding='utf-8')
    assert _compute_missing_deps(str(tmp_path)) == [line]


def test_sys_platform_marker_does_not_crash_parser(tmp_path):
    line = 'cf-test-marker-xyz==1.0; sys_platform == "definitely-not-a-platform"'
    (tmp_path / 'requirements.txt').write_text(line + '\n', encoding='utf-8')
    assert _compute_missing_deps(str(tmp_path)) == []
    win_line = 'cf-test-marker-xyz==1.0; sys_platform == "win32"'
    (tmp_path / 'requirements.txt').write_text(win_line + '\n', encoding='utf-8')
    expected = [win_line] if sys.platform.startswith('win') else []
    assert _compute_missing_deps(str(tmp_path)) == expected

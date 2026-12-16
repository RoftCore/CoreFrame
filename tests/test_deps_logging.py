"""Restoring file logging after pip must not duplicate every log line.

config.py attaches the rotating handler to the root logger (basicConfig)
and CoreFrame records reach it by propagation. The restore helper used to
check only the CoreFrame logger's own handlers, never saw the root one,
and added a second handler for the same file after the first pip run.
"""
import logging
import logging.handlers

import pytest


@pytest.fixture()
def loggers(tmp_path, monkeypatch):
    import coreframe.config as config
    path = str(tmp_path / 'coreframe.log')
    monkeypatch.setattr(config, 'LOG_PATH', path)
    core = logging.getLogger('CoreFrame')
    root = logging.getLogger()
    saved = (list(core.handlers), list(root.handlers), core.level, root.level)
    core.handlers = []
    root.handlers = []
    yield path, core, root
    for logger in (core, root):
        for handler in list(logger.handlers):
            logger.removeHandler(handler)
            handler.close()
    core.handlers, root.handlers = saved[0], saved[1]
    core.setLevel(saved[2])
    root.setLevel(saved[3])


def _file_handlers(path, *loggers):
    # pytest attaches its own capture handlers; only file handlers count here.
    return [h for logger in loggers for h in logger.handlers
            if isinstance(h, logging.FileHandler)
            and getattr(h, 'baseFilename', '') == path]


def _rotating(path):
    handler = logging.handlers.RotatingFileHandler(path, encoding='utf-8')
    handler.setFormatter(logging.Formatter('%(message)s'))
    return handler


def test_restore_sees_the_root_handler_and_adds_nothing(loggers):
    from coreframe.extensions.deps import _restore_coreframe_logging
    path, core, root = loggers
    root.addHandler(_rotating(path))

    _restore_coreframe_logging()
    _restore_coreframe_logging()

    assert _file_handlers(path, core) == []
    assert len(_file_handlers(path, root)) == 1


def test_restore_dedupes_an_already_duplicated_setup(loggers):
    from coreframe.extensions.deps import _restore_coreframe_logging
    path, core, root = loggers
    root.addHandler(_rotating(path))
    core.addHandler(logging.FileHandler(path, encoding='utf-8'))

    _restore_coreframe_logging()

    remaining = _file_handlers(path, core, root)
    assert len(remaining) == 1
    assert isinstance(remaining[0], logging.handlers.RotatingFileHandler)


def test_restore_adds_one_handler_when_none_exists(loggers):
    from coreframe.extensions.deps import _restore_coreframe_logging
    path, core, root = loggers

    _restore_coreframe_logging()
    _restore_coreframe_logging()
    _restore_coreframe_logging()

    handlers = _file_handlers(path, core, root)
    assert len(handlers) == 1
    assert isinstance(handlers[0], logging.handlers.RotatingFileHandler)
    handlers[0].flush()
    with open(path, encoding='utf-8') as f:
        assert f.read().count('file logging restored') == 1


def test_restore_matches_relative_and_absolute_paths(loggers, tmp_path, monkeypatch):
    import coreframe.config as config
    from coreframe.extensions.deps import _restore_coreframe_logging
    path, core, root = loggers
    root.addHandler(_rotating(path))
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(config, 'LOG_PATH', 'coreframe.log')

    _restore_coreframe_logging()

    assert _file_handlers(path, core) == []
    assert len(_file_handlers(path, root)) == 1

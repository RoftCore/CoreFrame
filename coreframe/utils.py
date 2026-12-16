import os
import re

_DRIVE_PREFIX = re.compile(r'^[A-Za-z]:')


def _is_safe_url(url):
    """Validate URL to prevent SSRF. Only allows HTTPS, blocks private/internal IPs."""
    try:
        from urllib.parse import urlparse
        parsed = urlparse(url)
        if parsed.scheme not in ('https',):
            return False
        hostname = parsed.hostname or ''
        if not hostname:
            return False
        import ipaddress
        try:
            ip = ipaddress.ip_address(hostname)
            if ip.is_private or ip.is_loopback or ip.is_link_local or ip.is_reserved or ip.is_multicast:
                return False
        except ValueError:
            if hostname in ('localhost', '127.0.0.1', '0.0.0.0', '::1'):
                return False
            if hostname.endswith('.local') or hostname.endswith('.internal') or hostname.endswith('.localhost'):
                return False
        return True
    except Exception:
        return False


def _normalize_archive_member(name):
    """Archive member name as a safe relative POSIX path.

    Windows packers write ``static\\script.js``; on Linux that backslash is a
    filename character, so the asset lands beside ``static/`` instead of in
    it and every /ext-static/ request 404s. Normalizing the separator makes
    those archives install identically on both platforms. Anything that
    would escape the target (``..``, absolute, drive or UNC paths) raises.
    """
    raw = str(name).replace('\\', '/')
    if '\x00' in raw or raw.startswith('/') or _DRIVE_PREFIX.match(raw):
        raise ValueError(f'unsafe path in archive: {name}')
    parts = []
    for part in raw.split('/'):
        if part in ('', '.'):
            continue
        if part == '..':
            raise ValueError(f'unsafe path in archive: {name}')
        parts.append(part)
    return '/'.join(parts)


def _plan_archive_extraction(zf, map_rel=None):
    """Validate every member and return [(member, relative path)] to write.

    Planning before writing means a hostile or colliding archive is refused
    whole instead of half-extracted. ``map_rel`` receives the normalized
    path and returns the path to write (or None to skip the member); its
    output is normalized and validated again. Collisions are compared
    case-insensitively because Windows filesystems are: ``static\\a.js``
    beside ``static/a.js`` must not silently overwrite on either platform.
    """
    plan = []
    seen = {}
    dirs = set()
    for info in zf.infolist():
        normalized = _normalize_archive_member(info.filename)
        if not normalized:
            continue
        rel = map_rel(normalized) if map_rel else normalized
        if not rel:
            continue
        rel = _normalize_archive_member(rel)
        if not rel:
            continue
        if info.is_dir() or info.filename.endswith(('/', '\\')):
            dirs.add(rel.casefold())
            continue
        key = rel.casefold()
        if key in seen:
            raise ValueError(
                f'duplicate path in archive: {info.filename} collides with {seen[key]}')
        seen[key] = info.filename
        plan.append((info.filename, rel))
    for _member, rel in plan:
        parts = rel.casefold().split('/')
        for depth in range(1, len(parts)):
            if '/'.join(parts[:depth]) in seen:
                raise ValueError(f'path in archive is both file and directory: {rel}')
        if rel.casefold() in dirs:
            raise ValueError(f'path in archive is both file and directory: {rel}')
    for directory in dirs:
        parts = directory.split('/')
        for depth in range(1, len(parts)):
            if '/'.join(parts[:depth]) in seen:
                raise ValueError(f'path in archive is both file and directory: {directory}')
    return plan


def _extract_archive_plan(zf, target, plan):
    """Write a plan from _plan_archive_extraction under target."""
    os.makedirs(target, exist_ok=True)
    for member, rel in plan:
        dest = os.path.join(target, *rel.split('/'))
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with open(dest, 'wb') as out:
            out.write(zf.read(member))
    return [rel for _member, rel in plan]

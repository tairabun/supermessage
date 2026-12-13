#!/usr/bin/env python3
"""Pin exported design bytes without executing or unpacking them."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
from datetime import datetime, timezone


def digest(path):
    result = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            result.update(chunk)
    return result.hexdigest()


def inventory(source):
    if source.is_symlink():
        raise ValueError('Export inputs must not be symlinks')
    if source.is_file():
        return [(f'export{source.suffix.lower()}', source)]
    if not source.is_dir():
        raise ValueError('Export input must be a regular file or directory')
    files = []
    def fail(error):
        raise error

    for folder, dirs, names in os.walk(source, followlinks=False, onerror=fail):
        for name in dirs + names:
            path = Path(folder) / name
            if path.is_symlink():
                raise ValueError('Export directories must not contain symlinks')
        for name in names:
            path = Path(folder) / name
            if not path.is_file():
                raise ValueError('Export directories must contain only regular files')
            files.append((path.relative_to(source).as_posix(), path))
    return sorted(files)


def capture(source, source_url, state_dir):
    # Compare physical paths too: a symlinked parent or '..' must not let the
    # output become part of the next export inventory.
    state_dir = state_dir.resolve()
    resolved_source = source.resolve()
    if source.is_dir() and (state_dir == resolved_source or resolved_source in state_dir.parents):
        raise ValueError('State directory must not be inside the exported directory')
    files = inventory(source)
    if not files or not any(path.stat().st_size for _, path in files):
        raise ValueError('Export contains no content; inspect before snapshotting')
    records = [
        {'path': name, 'sha256': digest(path), 'bytes': path.stat().st_size}
        for name, path in files
    ]
    identity = {'source': source_url, 'files': records}
    encoded = json.dumps(identity, sort_keys=True, separators=(',', ':')).encode()
    snapshot_id = hashlib.sha256(encoded).hexdigest()
    snapshots = state_dir / 'snapshots'
    snapshots.mkdir(parents=True, exist_ok=True)
    destination = snapshots / snapshot_id
    reused = destination.exists()
    if reused:
        stored = json.loads((destination / 'manifest.json').read_text())
        if stored['source'] != source_url or stored['files'] != records:
            raise ValueError('Existing snapshot manifest differs from input')
        actual = inventory(destination / 'files')
        if [(name, digest(path), path.stat().st_size) for name, path in actual] != [
            (entry['path'], entry['sha256'], entry['bytes']) for entry in records
        ]:
            raise ValueError('Existing snapshot bytes were changed; do not overwrite them')
    else:
        staging = Path(tempfile.mkdtemp(prefix='.capture-', dir=snapshots))
        try:
            for entry, (_, path) in zip(records, files):
                target = staging / 'files' / entry['path']
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, target)
                if digest(target) != entry['sha256'] or target.stat().st_size != entry['bytes']:
                    raise ValueError('Export changed during capture; retry a settled export')
            manifest = {
                **identity,
                'snapshot_id': snapshot_id,
                'captured_at': datetime.now(timezone.utc).isoformat(),
            }
            (staging / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
            staging.rename(destination)
        finally:
            if staging.exists():
                shutil.rmtree(staging)
    return {
        'snapshot_id': snapshot_id,
        'snapshot': str(destination),
        'manifest': str(destination / 'manifest.json'),
        'files': str(destination / 'files'),
        'reused_snapshot': reused,
        'implementation_status': 'not_evaluated',
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--input', required=True, type=Path)
    parser.add_argument('--source', required=True)
    parser.add_argument('--state-dir', type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[4]
    state = (args.state_dir or root / '.local/design-sync').absolute()
    source = args.input.absolute()
    try:
        print(json.dumps(capture(source, args.source, state), indent=2))
    except (OSError, ValueError, KeyError) as error:
        print(f'Snapshot failed: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())

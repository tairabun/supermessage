"""Exercise snapshot identity and failure behavior with synthetic export bytes."""

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from snapshot import capture


class SnapshotTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.source = self.root / 'design.html'
        self.source.write_text('<html>synthetic design</html>')
        self.state = self.root / 'state'

    def capture(self, source=None, state=None):
        return capture(source or self.source, 'https://example.test/design', state or self.state)

    def test_renamed_download_reuses_identical_bytes_but_does_not_claim_implementation(self):
        first = self.capture()
        renamed = self.root / 'design (1).html'
        renamed.write_bytes(self.source.read_bytes())
        second = self.capture(renamed)
        self.assertEqual(first['snapshot_id'], second['snapshot_id'])
        self.assertTrue(second['reused_snapshot'])
        self.assertEqual(second['implementation_status'], 'not_evaluated')
        self.source.write_text('changed design')
        self.assertNotEqual(first['snapshot_id'], self.capture()['snapshot_id'])

    def test_reuse_rejects_modified_snapshot_bytes(self):
        first = self.capture()
        (Path(first['files']) / 'export.html').write_text('tampered')
        with self.assertRaisesRegex(ValueError, 'snapshot bytes were changed'):
            self.capture()

    def test_nested_inventory_keeps_empty_files_but_rejects_empty_exports_and_links(self):
        directory = self.root / 'export'
        (directory / 'assets').mkdir(parents=True)
        (directory / 'assets' / 'empty.css').touch()
        with self.assertRaisesRegex(ValueError, 'no content'):
            self.capture(directory)
        (directory / 'index.html').write_bytes(self.source.read_bytes())
        result = self.capture(directory)
        manifest = json.loads(Path(result['manifest']).read_text())
        self.assertEqual([entry['path'] for entry in manifest['files']], ['assets/empty.css', 'index.html'])
        (directory / 'linked.html').symlink_to(self.source)
        with self.assertRaisesRegex(ValueError, 'symlinks'):
            self.capture(directory)

    def test_output_cannot_enter_export_through_parent_symlink_or_dot_dot(self):
        export = self.root / 'export'
        export.mkdir()
        (export / 'index.html').write_bytes(self.source.read_bytes())
        alias = self.root / 'alias'
        alias.symlink_to(export, target_is_directory=True)
        for state in (alias / 'state', self.root / 'missing' / '..' / 'export' / 'state'):
            with self.subTest(state=state), self.assertRaisesRegex(ValueError, 'inside the exported directory'):
                self.capture(export, state)
        self.assertFalse((export / 'state').exists())

    def test_inventory_read_failure_cannot_become_a_partial_snapshot(self):
        directory = self.root / 'export'
        directory.mkdir()

        def unreadable(*args, onerror, **kwargs):
            onerror(PermissionError('synthetic unreadable directory'))

        with patch('snapshot.os.walk', unreadable), self.assertRaises(PermissionError):
            self.capture(directory)
        self.assertFalse(self.state.exists())


if __name__ == '__main__':
    unittest.main()

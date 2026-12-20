"""Tests for tools/third_party_licenses.py. They need no Cargo registry."""
import pathlib
import tempfile
import unittest

import third_party_licenses as licences


class ThirdPartyLicences(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)

    def crate(self, name, licence, files=()):
        directory = pathlib.Path(self.temporary.name) / name
        directory.mkdir()
        for file_name, text in files:
            (directory / file_name).write_text(text, encoding='utf-8')
        return {'name': name, 'version': '1.0.0', 'license': licence, 'authors': ['An Author'],
                'repository': 'https://example.test/repo', 'directory': directory, 'programs': ['nxvm']}

    def test_identical_texts_appear_once_with_all_owners(self):
        crates = [self.crate(name, 'MIT', [('LICENSE', 'same terms\r\n')]) for name in ('one', 'two')]
        result = licences.render(crates, [], 'apache text')
        self.assertEqual(result.count('same terms'), 1)
        self.assertIn('one 1.0.0 (LICENSE)\ntwo 1.0.0 (LICENSE)', result)

    def test_only_licence_files_are_read(self):
        crate = self.crate('one', 'MIT', [('LICENSE-MIT', 'mit terms'), ('README.md', 'read me')])
        result = licences.render([crate], [('C code in x', 'c terms')], 'apache text')
        self.assertIn('mit terms', result)
        self.assertIn('c terms', result)
        self.assertNotIn('read me', result)

    def test_crate_without_file_gets_apache_text_and_origin(self):
        result = licences.render([self.crate('one', 'MIT OR Apache-2.0')], [], 'apache text')
        self.assertIn('apache text', result)
        self.assertIn('An Author', result)

    def test_crate_without_any_usable_text_is_an_error(self):
        with self.assertRaisesRegex(ValueError, 'no licence text for one 1.0.0'):
            licences.render([self.crate('one', 'MIT')], [], 'apache text')


if __name__ == '__main__':
    unittest.main()

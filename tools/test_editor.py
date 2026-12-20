"""Offline regression tests for the shipped VS Code extension."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import unittest
import xml.etree.ElementTree as ET
import zipfile

ROOT = Path(__file__).resolve().parents[1]
EDITOR = ROOT / 'editors/vscode'


class EditorTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which('node'), 'Node.js required for editor completion tests')
    def test_completion(self):
        subprocess.run(['node', '--test', str(EDITOR / 'tests/completion.test.js')], check=True)

    def test_vsix_includes_all_registered_resources(self):
        output = subprocess.check_output([sys.executable, str(EDITOR / 'build.py')], text=True).strip()
        with zipfile.ZipFile(output) as archive:
            self.assertIsNone(archive.testzip())
            package = json.loads(archive.read('extension/package.json'))
            resources = [package['main'], './completion.js', './completion-catalog.json']
            resources.extend(lang['configuration'] for lang in package['contributes']['languages'])
            for group in ('grammars', 'snippets'):
                resources.extend(entry['path'] for entry in package['contributes'][group])
            for resource in resources:
                relative = resource.removeprefix('./')
                self.assertEqual(archive.read('extension/' + relative), (EDITOR / relative).read_bytes())
            manifest = ET.fromstring(archive.read('extension.vsixmanifest'))
            ns = {'v': 'http://schemas.microsoft.com/developer/vsx-schema/2011'}
            for field, key in [('DisplayName', 'displayName'), ('Description', 'description')]:
                self.assertEqual(manifest.find('v:Metadata/v:' + field, ns).text, package[key])

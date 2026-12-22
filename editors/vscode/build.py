#!/usr/bin/env python3
"""Package the Nexa VS Code extension as an offline, installable VSIX."""

import json
from pathlib import Path
import xml.etree.ElementTree as ET
import zipfile

ROOT = Path(__file__).resolve().parent
FILES = (
    'LICENSE.txt', 'language-configuration.json', 'assembly-language-configuration.json', 'package.json',
    'snippets/nxpp.json', 'snippets/nxsh.json', 'snippets/nxasm.json',
    'syntaxes/nxpp.tmLanguage.json', 'syntaxes/nxsh.tmLanguage.json', 'syntaxes/nxasm.tmLanguage.json',
    'extension.js', 'completion.js', 'completion-catalog.json',
)


def main():
    package = json.loads((ROOT / 'package.json').read_text(encoding='utf-8'))
    manifest_path = ROOT / 'packaging/extension.vsixmanifest'
    manifest = ET.parse(manifest_path)
    ns = {'v': 'http://schemas.microsoft.com/developer/vsx-schema/2011'}
    identity = manifest.find('v:Metadata/v:Identity', ns)
    if identity is None or any(identity.get(key) != package[field] for key, field in (
        ('Id', 'name'), ('Version', 'version'), ('Publisher', 'publisher'),
    )):
        raise SystemExit('VSIX manifest and package.json do not agree')
    output = ROOT / 'target' / f"{package['name']}-{package['version']}.vsix"
    output.parent.mkdir(exist_ok=True)
    inputs = {
        'extension.vsixmanifest': manifest_path,
        '[Content_Types].xml': ROOT / 'packaging/[Content_Types].xml',
        **{f'extension/{name}': ROOT / name for name in FILES},
    }
    # Read all inputs before replacing a previous build.
    data = {name: path.read_bytes() for name, path in inputs.items()}
    with zipfile.ZipFile(output, 'w', compression=zipfile.ZIP_DEFLATED) as archive:
        for name, content in data.items():
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            archive.writestr(info, content, compress_type=zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(output) as archive:
        if archive.testzip() is not None or any(archive.read(name) != content for name, content in data.items()):
            raise SystemExit('VSIX package verification failed')
    print(output)


if __name__ == '__main__':
    main()

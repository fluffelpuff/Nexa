#!/usr/bin/env bash
# Build the files of a release for every platform, from a Mac: an archive per platform,
# installers for macOS (.pkg) and Windows (.msi), Linux packages (.deb, .rpm) and the
# npm packages. Run it after ./release.sh, which qualifies this source tree on the host.
#
# Requires macOS with pkgbuild and productbuild, the Rust targets below, cargo-zigbuild
# with zig, nfpm, wixl, msiinfo and msibuild (Homebrew: msitools), Node.js and npm.
# The packages are not signed. Writes target/packages/nexa-<version>; refuses to
# overwrite it. Only the macOS package can be checked here; install the others on
# their systems before publishing them.

set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
# No AppleDouble files (._name) for extended attributes in archives and packages.
export COPYFILE_DISABLE=1

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
label=$(sed -n 's/^in Rust\. This is version \(.*\)\.$/\1/p' README.md)
[[ -n "$label" ]] || { echo 'README.md names no version' >&2; exit 1; }
identifier=io.github.fluffelpuff.nexa
maintainer=fluffelpuff
homepage=https://github.com/fluffelpuff/Nexa
# Fixed for all versions: Windows replaces an installed Nexa with the new one.
upgrade_code=B7CB1FD3-B3EE-464B-B113-E1600C996A54
component_code=883AC899-8CF6-4581-A1D5-FDA20C6CADE8

for tool in pkgbuild productbuild pkgutil lsbom mkbom cpio objdump cargo-zigbuild zig nfpm wixl msiinfo msibuild node npm shasum; do
  command -v "$tool" >/dev/null 2>&1 || { echo "package.sh needs $tool" >&2; exit 1; }
done
qualified=target/releases/nexa-$version
[[ -d "$qualified" ]] || { echo "Run ./release.sh first: $qualified is missing" >&2; exit 1; }
output=$PWD/target/packages/nexa-$version
[[ ! -e "$output" ]] || { echo "Packages already exist at $output" >&2; exit 1; }
mkdir -p target/packages
work=$(mktemp -d "$PWD/target/packages/.work.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/out"

./sync-abi.sh --check
# Also writes the library catalog that every build below embeds.
./build-native.sh
export NEXA_BUNDLE_RS=$PWD/target/embedded/bundle.rs
# The licence texts of the code linked for each target.
licenses() {
  mkdir -p "$work/licenses/$1"
  "${NEXA_PYTHON:-python3}" tools/third_party_licenses.py --target "$1" \
    --out "$work/licenses/$1/THIRD-PARTY-LICENSES.txt"
}

# windows-sys links Windows DLLs through raw-dylib; for windows-gnu Rust calls the
# MinGW dlltool, which zig provides.
tools=$work/tools
mkdir -p "$tools"
printf '#!/bin/sh\nexec zig dlltool "$@"\n' > "$tools/x86_64-w64-mingw32-dlltool"
export PATH="$PATH:$tools"
# cargo-zigbuild does not build for FreeBSD, but zig does: it compiles and links
# against FreeBSD 14's libc. Rust's standard library also names kvm, memstat,
# procstat and devstat; the programs use none of their symbols, so empty
# libraries with the real names satisfy the linker and are not recorded.
mkdir -p "$tools/freebsd"
# cc-rs also passes --target=x86_64-unknown-freebsd, a name zig does not know.
for compiler in cc c++; do
  cat > "$tools/freebsd-${compiler/c++/cxx}" <<SH
#!/bin/sh
for argument do
  shift
  case "\$argument" in --target=*) ;; *) set -- "\$@" "\$argument" ;; esac
done
exec zig $compiler -target x86_64-freebsd "\$@" -L$tools/freebsd
SH
done
printf '#!/bin/sh\nexec zig ar "$@"\n' > "$tools/freebsd-ar"
printf '#!/bin/sh\nexec zig ranlib "$@"\n' > "$tools/freebsd-ranlib"
chmod +x "$tools"/*-dlltool "$tools"/freebsd-*
: > "$tools/empty.c"
for library in kvm:7 memstat:3 procstat:1 devstat:7; do
  zig cc -target x86_64-freebsd -shared -o "$tools/freebsd/lib${library%%:*}.so" \
    "-Wl,-soname,lib${library%%:*}.so.${library##*:}" "$tools/empty.c"
done
export CC_x86_64_unknown_freebsd=$tools/freebsd-cc CXX_x86_64_unknown_freebsd=$tools/freebsd-cxx
export AR_x86_64_unknown_freebsd=$tools/freebsd-ar RANLIB_x86_64_unknown_freebsd=$tools/freebsd-ranlib
export CARGO_TARGET_X86_64_UNKNOWN_FREEBSD_LINKER=$tools/freebsd-cc

# Rust target, the name zig builds it for (Linux: the oldest glibc it needs), and the
# way it is built. One target at a time, removed afterwards, to keep the disk free.
build() {
  local triple=$1 zig=$2 tool=$3 suffix=
  [[ "$triple" == *windows* ]] && suffix=.exe
  local cargo=(cargo build)
  [[ "$tool" == zig ]] && cargo=(cargo zigbuild)
  local common=(--locked --offline --release --target "$zig" --target-dir "$PWD/target/cross")
  "${cargo[@]}" "${common[@]}" -p nexa-compiler --bin nexac
  "${cargo[@]}" "${common[@]}" -p nexa-vm --bin nxvm --bin nxldd
  mkdir -p "$work/bin/$triple"
  licenses "$triple"
  for binary in nexac nxvm nxldd; do
    cp "target/cross/$triple/release/$binary$suffix" "$work/bin/$triple/"
  done
  rm -rf -- "target/cross/$triple"
}
build aarch64-apple-darwin aarch64-apple-darwin cargo
build x86_64-apple-darwin x86_64-apple-darwin cargo
build x86_64-unknown-linux-gnu x86_64-unknown-linux-gnu.2.28 zig
build aarch64-unknown-linux-gnu aarch64-unknown-linux-gnu.2.28 zig
build x86_64-pc-windows-gnu x86_64-pc-windows-gnu zig
build x86_64-unknown-freebsd x86_64-unknown-freebsd cargo
rm -rf -- target/cross
# The empty libraries must not end up as dependencies.
for binary in nexac nxvm nxldd; do
  if objdump -p "$work/bin/x86_64-unknown-freebsd/$binary" | grep -Eq 'NEEDED +lib(kvm|memstat|procstat|devstat)'; then
    echo "FreeBSD $binary depends on an empty library" >&2
    exit 1
  fi
done

# Archives for a manual installation: the programs with licences and README.
archive() {
  local triple=$1 name=nexa-$version-$1
  mkdir -p "$work/archive/$name"
  cp "$work/bin/$triple/"* LICENSE README.md "$work/licenses/$triple/THIRD-PARTY-LICENSES.txt" "$work/archive/$name/"
  chmod -R u=rwX,go=rX "$work/archive/$name"
  if [[ "$triple" == *windows* ]]; then
    (cd "$work/archive" && zip -qrX "$work/out/$name.zip" "$name")
  else
    tar -C "$work/archive" --no-xattrs --no-mac-metadata --uid 0 --gid 0 --uname root --gname root -czf "$work/out/$name.tar.gz" "$name"
  fi
}
for triple in aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-gnu \
  aarch64-unknown-linux-gnu x86_64-pc-windows-gnu x86_64-unknown-freebsd; do
  archive "$triple"
done
wasm=nexa-$version-wasm32-unknown-unknown
mkdir -p "$work/archive/$wasm"
licenses wasm32-unknown-unknown
cp "$qualified"/nexavm.wasm{,.gz,.br} LICENSE README.md "$work/licenses/wasm32-unknown-unknown/THIRD-PARTY-LICENSES.txt" "$work/archive/$wasm/"
chmod -R u=rwX,go=rX "$work/archive/$wasm"
(cd "$work/archive" && zip -qrX "$work/out/$wasm.zip" "$wasm")

# macOS: the programs go to /usr/local/bin, the licences to /usr/local/share/doc/nexa.
macos() {
  local triple=$1 arch=$2 name=$3
  local root=$work/macos-$arch/root resources=$work/macos-$arch/resources
  mkdir -p "$root/usr/local/bin" "$root/usr/local/share/doc/nexa" "$resources"
  cp "$work/bin/$triple/"* "$root/usr/local/bin/"
  cp LICENSE "$work/licenses/$triple/THIRD-PARTY-LICENSES.txt" "$root/usr/local/share/doc/nexa/"
  cp LICENSE "$resources/LICENSE.txt"
  cp assets/logo/nexa-installer-light.tiff assets/logo/nexa-installer-dark.tiff "$resources/"
  chmod -R u=rwX,go=rX "$root"
  pkgbuild --quiet --root "$root" --identifier "$identifier" --version "$version" \
    --install-location / "$work/macos-$arch/raw.pkg"
  # pkgbuild stores the extended attribute macOS attaches to every new file
  # (com.apple.provenance) as ._name files, which the installer would install.
  # Replace the payload and the bill of materials with ones without them.
  local expanded=$work/macos-$arch/expanded
  pkgutil --expand "$work/macos-$arch/raw.pkg" "$expanded"
  (cd "$root" && find . | LC_ALL=C sort | cpio -o --quiet --format odc --owner 0:0 | gzip -9 -n) > "$expanded/Payload"
  lsbom "$expanded/Bom" | grep -v '/\._' > "$work/macos-$arch/bom.txt"
  rm "$expanded/Bom"
  mkbom -i "$work/macos-$arch/bom.txt" "$expanded/Bom"
  local count
  count=$(wc -l < "$work/macos-$arch/bom.txt" | tr -d ' ')
  # Existing folders such as /usr/local/bin keep their owner (Homebrew owns it on Intel).
  sed -i '' -e "s/numberOfFiles=\"[0-9]*\"/numberOfFiles=\"$count\"/" \
    -e 's/overwrite-permissions="true"/overwrite-permissions="false"/' "$expanded/PackageInfo"
  grep -q 'overwrite-permissions="false"' "$expanded/PackageInfo"
  pkgutil --flatten "$expanded" "$work/macos-$arch/nexa.pkg"
  rm -rf -- "$expanded" "$work/macos-$arch/raw.pkg"
  cat > "$work/macos-$arch/distribution.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
  <title>Nexa $label</title>
  <license file="LICENSE.txt"/>
  <background file="nexa-installer-light.tiff" mime-type="image/tiff" alignment="bottomleft" scaling="none"/>
  <background-darkAqua file="nexa-installer-dark.tiff" mime-type="image/tiff" alignment="bottomleft" scaling="none"/>
  <options customize="never" require-scripts="false" hostArchitectures="$arch"/>
  <domains enable_localSystem="true"/>
  <choices-outline>
    <line choice="nexa"/>
  </choices-outline>
  <choice id="nexa" visible="false" title="Nexa">
    <pkg-ref id="$identifier"/>
  </choice>
  <pkg-ref id="$identifier" version="$version" onConclusion="none">nexa.pkg</pkg-ref>
</installer-gui-script>
XML
  productbuild --quiet --distribution "$work/macos-$arch/distribution.xml" \
    --resources "$resources" --package-path "$work/macos-$arch" \
    "$work/out/Nexa-$version-macos-$name.pkg"
}
macos aarch64-apple-darwin arm64 arm64
macos x86_64-apple-darwin x86_64 x64

# Linux: .deb and .rpm, the programs in /usr/bin.
linux() {
  local triple=$1 arch=$2
  cat > "$work/nfpm-$arch.yaml" <<YAML
name: nexa
arch: $arch
platform: linux
version: $version
release: 1
section: devel
priority: optional
maintainer: $maintainer
vendor: $maintainer
homepage: $homepage
license: BSD-3-Clause
description: |
  Nexa $label: compiler (nexac), virtual machine (nxvm) and library checker (nxldd).
overrides:
  deb:
    depends:
      - libc6 (>= 2.28)
  rpm:
    depends:
      - glibc >= 2.28
contents:
  - src: $work/bin/$triple/nexac
    dst: /usr/bin/nexac
    file_info: {mode: 0755}
  - src: $work/bin/$triple/nxvm
    dst: /usr/bin/nxvm
    file_info: {mode: 0755}
  - src: $work/bin/$triple/nxldd
    dst: /usr/bin/nxldd
    file_info: {mode: 0755}
  - src: $PWD/LICENSE
    dst: /usr/share/doc/nexa/copyright
    file_info: {mode: 0644}
  - src: $work/licenses/$triple/THIRD-PARTY-LICENSES.txt
    dst: /usr/share/doc/nexa/THIRD-PARTY-LICENSES.txt
    file_info: {mode: 0644}
YAML
  nfpm package --config "$work/nfpm-$arch.yaml" --packager deb --target "$work/out/"
  nfpm package --config "$work/nfpm-$arch.yaml" --packager rpm --target "$work/out/"
}
linux x86_64-unknown-linux-gnu amd64
linux aarch64-unknown-linux-gnu arm64

# Windows: C:\Program Files\Nexa, added to the system PATH, removed again on uninstall.
msi=$work/msi
mkdir -p "$msi"
cp "$work/bin/x86_64-pc-windows-gnu/"*.exe "$work/licenses/x86_64-pc-windows-gnu/THIRD-PARTY-LICENSES.txt" "$msi/"
cp LICENSE "$msi/LICENSE.txt"
cp assets/logo/nexa.ico "$msi/nexa.ico"
cat > "$msi/nexa.wxs" <<WXS
<?xml version="1.0" encoding="utf-8"?>
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Product Id="*" Name="Nexa $label" Language="1033" Version="$version"
           Manufacturer="$maintainer" UpgradeCode="$upgrade_code">
    <Package InstallerVersion="500" Compressed="yes" InstallScope="perMachine"
             Description="Nexa $label" Manufacturer="$maintainer"/>
    <MajorUpgrade AllowSameVersionUpgrades="yes"
                  DowngradeErrorMessage="A newer version of Nexa is already installed."/>
    <Media Id="1" Cabinet="nexa.cab" EmbedCab="yes"/>
    <Icon Id="nexa.ico" SourceFile="$msi/nexa.ico"/>
    <Property Id="ARPPRODUCTICON" Value="nexa.ico"/>
    <Directory Id="TARGETDIR" Name="SourceDir">
      <Directory Id="ProgramFiles64Folder">
        <Directory Id="INSTALLDIR" Name="Nexa">
          <Component Id="Programs" Guid="$component_code" Win64="yes">
            <File Id="nexac" Name="nexac.exe" Source="$msi/nexac.exe" KeyPath="yes"/>
            <File Id="nxvm" Name="nxvm.exe" Source="$msi/nxvm.exe"/>
            <File Id="nxldd" Name="nxldd.exe" Source="$msi/nxldd.exe"/>
            <File Id="license" Name="LICENSE.txt" Source="$msi/LICENSE.txt"/>
            <File Id="thirdparty" Name="THIRD-PARTY-LICENSES.txt" Source="$msi/THIRD-PARTY-LICENSES.txt"/>
            <Environment Id="PathEntry" Name="PATH" Value="[INSTALLDIR]" Action="set"
                         Part="last" System="yes" Permanent="no"/>
          </Component>
        </Directory>
      </Directory>
    </Directory>
    <Feature Id="Main" Title="Nexa" Level="1">
      <ComponentRef Id="Programs"/>
    </Feature>
  </Product>
</Wix>
WXS
wixl --arch x64 --output "$work/out/Nexa-$version-windows-x64.msi" "$msi/nexa.wxs"
# wixl ignores Permanent="no": mark the PATH entry with "-" so that uninstalling removes it.
(cd "$msi" && msiinfo export "$work/out/Nexa-$version-windows-x64.msi" Environment > Environment.idt)
grep -q $'\t=\\*PATH\t' "$msi/Environment.idt"
sed -i '' $'s/\t=\\*PATH\t/\t=-*PATH\t/' "$msi/Environment.idt"
(cd "$msi" && msibuild "$work/out/Nexa-$version-windows-x64.msi" -i Environment.idt)
msiinfo export "$work/out/Nexa-$version-windows-x64.msi" Environment | grep -q $'\t=-\\*PATH\t'

# npm: the Web SDK as release.sh qualified it, and the Angular package built from a copy.
cp "$qualified/nexa-web-$version.tgz" "$work/out/"
node tools/prepare-angular.mjs
angular=$work/angular
mkdir -p "$angular/sdk/web" "$angular/sdk/angular"
cp -R sdk/web/package.json sdk/web/dist "$angular/sdk/web/"
(cd sdk/angular && cp -R package.json package-lock.json ng-package.json tsconfig.lib.json LICENSE src "$angular/sdk/angular/")
export NG_CLI_ANALYTICS=false
(cd "$angular/sdk/angular" && npm ci --ignore-scripts --no-audit --no-fund && npm run build)
(cd "$angular/sdk/angular/dist" && npm pack --pack-destination "$work/out")

(cd "$work/out" && shasum -a 256 -- * > SHA256SUMS)
mv "$work/out" "$output"
printf 'Release files for all platforms at %s\n' "$output"
ls -1 "$output"

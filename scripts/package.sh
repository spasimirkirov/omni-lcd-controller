#!/usr/bin/env bash
# Creates the installer, the portable ZIP file and their checksums in dist/.
# Run `cargo build --release` first. Needs Python and Inno Setup 6.
set -euo pipefail
cd "$(dirname "$0")/.."

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
name="omni-lcd-v$version-windows-x64"
iscc="$(command -v iscc || true)"
[ -n "$iscc" ] || iscc="/c/Program Files (x86)/Inno Setup 6/ISCC.exe"

rm -rf "dist/$name" "dist/$name.zip" "dist/$name-setup.exe" dist/*.sha256
mkdir -p "dist/$name"
cp target/release/omni-lcd.exe target/release/omni-lcd-cli.exe README.md LICENSE THIRD_PARTY_NOTICES.md "dist/$name/"
python scripts/third_party_licenses.py "dist/$name/THIRD_PARTY_LICENSES.txt"

MSYS_NO_PATHCONV=1 "$iscc" /Qp "/DAppVersion=$version" "/DSource=..\\dist\\$name" "/F$name-setup" installer/omni-lcd.iss

cd dist
python -m zipfile -c "$name.zip" "$name"
for file in "$name.zip" "$name-setup.exe"; do
  sha256sum "$file" > "$file.sha256"
done
ls -l "$name.zip" "$name-setup.exe"

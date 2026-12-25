#!/usr/bin/env bash
# Creates the installer, the portable ZIP file and their checksums in dist/.
# Run `cargo build --release` first. Needs Python and Inno Setup 6.
set -euo pipefail
cd "$(dirname "$0")/.."

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
name="omni-lcd-v$version-windows-x64"
iscc="$(command -v iscc || true)"
[ -n "$iscc" ] || iscc="/c/Program Files (x86)/Inno Setup 6/ISCC.exe"

sensor="omni-lcd-cpu-temperature-v$version-setup"

rm -rf "dist/$name" "dist/$name.zip" "dist/$name-setup.exe" "dist/$sensor.exe" dist/sensor dist/*.sha256
mkdir -p "dist/$name" dist/sensor
cp target/release/omni-lcd.exe target/release/omni-lcd-cli.exe README.md LICENSE THIRD_PARTY_NOTICES.md "dist/$name/"
python scripts/third_party_licenses.py "dist/$name/THIRD_PARTY_LICENSES.txt"

MSYS_NO_PATHCONV=1 "$iscc" /Qp "/DAppVersion=$version" "/DSource=..\\dist\\$name" "/F$name-setup" installer/omni-lcd.iss

# The optional CPU temperature. The official PawnIO installer may be passed on unmodified.
driver=PawnIO_setup.exe
curl -fsSL --retry 3 -o "dist/sensor/$driver" "https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/$driver"
echo "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032  dist/sensor/$driver" | sha256sum --check
cp target/release/omni-lcd-sensor.exe "dist/$name/THIRD_PARTY_LICENSES.txt" dist/sensor/
MSYS_NO_PATHCONV=1 "$iscc" /Qp "/DAppVersion=$version" "/DSource=..\\dist\\sensor" "/DDriver=..\\dist\\sensor" "/F$sensor" installer/cpu-temperature.iss

cd dist
python -m zipfile -c "$name.zip" "$name"
for file in "$name.zip" "$name-setup.exe" "$sensor.exe"; do
  sha256sum "$file" > "$file.sha256"
done
ls -l "$name.zip" "$name-setup.exe" "$sensor.exe"

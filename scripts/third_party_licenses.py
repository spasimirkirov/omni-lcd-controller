"""Writes the licence texts of all crates in the Windows build to one file.

Usage: python scripts/third_party_licenses.py OUTPUT
"""

import json
import pathlib
import subprocess
import sys

TARGET = "x86_64-pc-windows-msvc"

metadata = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", TARGET]
    )
)
packages = {p["id"]: p for p in metadata["packages"]}
nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}

# Follows normal dependencies only: build and test tools are not distributed.
root = metadata["resolve"]["root"]
seen, queue = {root}, [root]
while queue:
    for dep in nodes[queue.pop()]["deps"]:
        normal = any(kind["kind"] is None for kind in dep["dep_kinds"])
        if normal and dep["pkg"] not in seen:
            seen.add(dep["pkg"])
            queue.append(dep["pkg"])

texts, missing = {}, []
for package in sorted((packages[i] for i in seen - {root}), key=lambda p: (p["name"], p["version"])):
    name = f"{package['name']} {package['version']} ({package['license'] or 'see text'})"
    folder = pathlib.Path(package["manifest_path"]).parent
    files = [
        f
        for f in sorted(folder.iterdir())
        if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))
    ]
    if not files:
        missing.append(f"{name}, {package.get('repository') or 'no repository'}")
    for file in files:
        text = file.read_text(encoding="utf-8", errors="replace").strip()
        texts.setdefault(text, []).append(name)

with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as out:
    out.write("Omni LCD includes the following open-source packages.\n")
    if missing:
        out.write("\nPackages without a licence file; their licence is named in brackets:\n")
        out.writelines(f"  {line}\n" for line in missing)
    for text, names in texts.items():
        out.write("\n" + "=" * 78 + "\n" + "\n".join(dict.fromkeys(names)) + "\n\n" + text + "\n")
print(f"{len(seen) - 1} packages, {len(missing)} without a licence file")

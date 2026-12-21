#!/usr/bin/env python3
"""Write the licenses of every library in the app to one text file: acknowledgements.py OUT."""
import collections, json, pathlib, subprocess, sys

meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked",
     "--filter-platform", "aarch64-apple-darwin", "--filter-platform", "x86_64-apple-darwin"]))
used = {n["id"] for n in meta["resolve"]["nodes"]}
own = set(meta["workspace_members"])
texts = collections.defaultdict(list)
bare = []
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["id"] not in used or p["id"] in own:
        continue
    name = f'{p["name"]} {p["version"]} ({p["license"] or "see its files"})'
    folder = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir())
             if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT"))]
    if not files:
        bare.append(f'{name}, by {", ".join(p["authors"]) or "its contributors"}. {p["repository"] or ""}'.strip())
    for f in files:
        texts[f.read_text(errors="replace").strip()].append(name)
out = ["EasyDemo is built with these open source libraries. Thank you to everyone who works on them.", ""]
for text, names in sorted(texts.items(), key=lambda t: t[1][0]):
    out += ["=" * 80, *dict.fromkeys(names), "", text, ""]
if bare:
    out += ["=" * 80, "These name their license without including its text:", *bare, ""]
pathlib.Path(sys.argv[1]).write_text("\n".join(out))

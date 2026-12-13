"""Print the licenses of every crate compiled into the tfmin binary for a target.

Usage: python3 scripts/third-party-licenses.py TARGET > THIRD_PARTY_LICENSES.txt
The release workflow puts the output next to the binary in each archive.
"""
import collections
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
LICENSE_FILE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense)", re.I)
MIT = """MIT License

Copyright (c) {authors}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""


def cargo(*args):
    return subprocess.run(["cargo", *args, "--locked"], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def main(target):
    # cargo metadata は dev-dependencies の機能も合算するため、バイナリに入る crate は cargo tree で決める
    tree = cargo("tree", "-e", "normal", "--target", target, "--prefix", "none", "--format", "{p}")
    built = {tuple(line.split(" ")[:2]) for line in tree.splitlines()}
    meta = json.loads(cargo("metadata", "--format-version", "1"))
    packages = [p for p in meta["packages"] if (p["name"], "v" + p["version"]) in built and p["name"] != "tfmin"]
    assert len(packages) == len(built) - 1, "every crate in cargo tree must be found in cargo metadata"

    texts = collections.defaultdict(list)
    for p in sorted(packages, key=lambda p: (p["name"], p["version"])):
        crate = f"{p['name']} {p['version']} ({p['license']})"
        files = sorted(f for f in pathlib.Path(p["manifest_path"]).parent.iterdir() if f.is_file() and LICENSE_FILE.match(f.name))
        if not files:
            # shortcut: ライセンスファイルを同梱していない crate は MIT だけ想定する（現状は pratt のみ）。他が出たら個別に対応する
            if p["license"] != "MIT":
                sys.exit(f"{crate} has no license file; add its license text to this script")
            texts[MIT.format(authors=", ".join(a.split(" <")[0] for a in p["authors"]))].append(crate)
        for f in files:
            texts[f.read_text(encoding="utf-8", errors="replace").strip() + "\n"].append(f"{crate}, {f.name}")

    version = next(p["version"] for p in meta["packages"] if p["name"] == "tfmin")
    print(f"tfmin {version} ({target}) includes the following third-party crates.")
    print("Each section lists crates, then the license text that applies to them.\n")
    for text, crates in texts.items():
        print("=" * 80)
        print("\n".join(crates))
        print("-" * 80)
        print(text)


if __name__ == "__main__":
    main(sys.argv[1])

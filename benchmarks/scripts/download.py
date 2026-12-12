"""Fetch the pinned cross-engine corpus into the ignored build directory."""

import hashlib
import json
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/cross"
MANIFEST = ROOT / "corpus/manifest.json"
CATEGORIES = ("readme", "docs", "articles", "multilingual", "spec")


def fetch(entry):
    digest = entry["sha256"]
    target = OUT / "inputs" / f"{digest}.md"
    url = "https://raw.githubusercontent.com/{repository}/{revision}/{path}".format(
        **entry
    )
    if target.exists():
        data = target.read_bytes()
    else:
        data = subprocess.check_output(
            [
                "curl",
                "-fsSL",
                "--retry",
                "3",
                "--max-time",
                "60",
                quote(url, safe=":/@"),
            ]
        )
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"SHA-256 mismatch for {url}, check {target}")
    data.decode("utf-8")
    if not target.exists():
        with tempfile.NamedTemporaryFile(dir=target.parent, delete=False) as f:
            f.write(data)
        Path(f.name).replace(target)
    return target


def corpus():
    (OUT / "inputs").mkdir(parents=True, exist_ok=True)
    manifest = json.loads(MANIFEST.read_text())
    groups = {key: [] for key in CATEGORIES}
    files = manifest["files"]
    with ThreadPoolExecutor(6) as pool:
        for entry, path in zip(files, pool.map(fetch, files)):
            groups[entry["category"]].append(path)
    spec = ROOT.parent / "tests/fixtures/commonmark/spec.txt"
    if hashlib.sha256(spec.read_bytes()).hexdigest() != manifest["spec_sha256"]:
        raise ValueError("CommonMark fixture changed")
    groups["spec"].append(spec)
    return groups


if __name__ == "__main__":
    for name, paths in corpus().items():
        print(name, len(paths), sum(p.stat().st_size for p in paths))

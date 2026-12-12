"""Build native runners, verify their outputs and collect per-pass timings."""

import argparse
import hashlib
import json
import math
import os
import platform
import re
import shlex
import statistics
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

from download import MANIFEST, OUT, ROOT, corpus

LANGUAGES = {
    "markdown-it-rs": "rust",
    "pulldown-cmark": "rust",
    "comrak": "rust",
    "markdown-rs": "rust",
    "md4c": "c",
    "cmark": "c",
    "goldmark": "go",
    "markdown-it": "js",
    "marked": "js",
    "markdig": "dotnet",
}
RESULT = OUT / "results.json"


def build(selected):
    programs = {}
    versions = {}

    def run(*args, cwd=ROOT):
        subprocess.run(args, cwd=cwd, check=True, stdout=sys.stderr)

    def version(*args):
        versions[" ".join(args)] = subprocess.check_output(
            args, text=True
        ).splitlines()[0]

    languages = {LANGUAGES[e] for e in selected}
    if "rust" in languages:
        version("rustc", "--version")
        run(
            "cargo",
            "build",
            "--locked",
            "--release",
            "--bin",
            "compare",
            "--target-dir",
            ROOT / "target",
        )
        programs["rust"] = [ROOT / "target/release/compare"]
    for name, defines, packages in [
        ("md4c", ["-DUSE_MD4C"], ["md4c", "md4c-html"]),
        ("cmark", [], ["libcmark"]),
    ]:
        if name in selected:
            version("cc", "--version")
            version("pkg-config", "--modversion", packages[0])
            pkg_flags = shlex.split(
                subprocess.check_output(
                    ["pkg-config", "--cflags", "--libs", *packages], text=True
                )
            )
            run(
                "cc",
                "-O3",
                "-Wall",
                "-Wextra",
                "engines/c/compare.c",
                *defines,
                *pkg_flags,
                "-o",
                OUT / name,
            )
            programs[name] = [OUT / name]
    if "go" in languages:
        version("go", "version")
        run(
            "go",
            "build",
            "-mod=readonly",
            "-o",
            OUT / "goldmark",
            ".",
            cwd=ROOT / "engines/go",
        )
        programs["go"] = [OUT / "goldmark"]
    if "js" in languages:
        version("node", "--version")
        run(
            "npm",
            "ci",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            cwd=ROOT / "engines/js",
        )
        programs["js"] = ["node", ROOT / "engines/js/compare.mjs"]
    if "dotnet" in languages:
        version("dotnet", "--version")
        run(
            "dotnet",
            "build",
            "engines/dotnet",
            "-c",
            "Release",
            "--artifacts-path",
            OUT / "dotnet",
        )
        programs["dotnet"] = ["dotnet", OUT / "dotnet/bin/Compare/release/Compare.dll"]
    return {
        e: programs[e if e in ("md4c", "cmark") else LANGUAGES[e]] for e in selected
    }, versions


def normalized(html):
    return re.sub(
        rb"<(br|hr|img)(\b[^<>]*?)\s*/>",
        rb"<\1\2>",
        html.strip().replace(b"\r\n", b"\n"),
    )


def measure(command, engine, paths, quick):
    warmup = 100 if quick else {"dotnet": 6000, "js": 3000}.get(LANGUAGES[engine], 2000)
    samples = 3 if quick else 30
    with tempfile.TemporaryDirectory(dir=OUT) as tmp:
        output = subprocess.check_output(
            [*command, engine, str(warmup), str(samples), *paths], cwd=tmp, timeout=180
        )
        times = json.loads(output)
        if len(times) != samples or not all(math.isfinite(t) and t > 0 for t in times):
            raise ValueError(f"Invalid timings from {engine}")
        rendered = [(Path(tmp) / f"{i}.html").read_bytes() for i in range(len(paths))]
        if not all(h.strip() for h in rendered):
            raise ValueError(f"Empty HTML from {engine}")
        return {
            "warmup_ms": warmup,
            "times_ns": times,
            "html_bytes": sum(map(len, rendered)),
        }, list(map(normalized, rendered))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--language", choices=sorted(set(LANGUAGES.values())))
    choice.add_argument("--engines", help="comma-separated engine names")
    parser.add_argument("--quick", action="store_true")
    parser.add_argument(
        "--cpu", type=int, help="pin all measurements to this logical CPU (Linux)"
    )
    args = parser.parse_args()
    selected = (
        args.engines.split(",")
        if args.engines
        else [
            e for e, l in LANGUAGES.items() if not args.language or l == args.language
        ]
    )
    if not set(selected) <= LANGUAGES.keys() or len(set(selected)) != len(selected):
        parser.error("choose distinct engines from " + ", ".join(LANGUAGES))
    if args.cpu is not None and (
        not hasattr(os, "sched_getaffinity") or args.cpu not in os.sched_getaffinity(0)
    ):
        parser.error("CPU unavailable")
    groups = corpus()
    programs, versions = build(selected)
    if args.cpu is not None:
        os.sched_setaffinity(0, {args.cpu})
    baseline = "markdown-it-rs" if "markdown-it-rs" in selected else selected[0]
    cpu = platform.processor()
    if Path("/proc/cpuinfo").exists():
        cpu = next(
            (
                s.split(":", 1)[1].strip()
                for s in Path("/proc/cpuinfo").read_text().splitlines()
                if s.startswith("model name")
            ),
            cpu,
        )
    git_rev = None
    try:
        git_rev = subprocess.check_output(
            ["git", "rev-parse", "--short", "HEAD"], cwd=ROOT.parent, text=True
        ).strip()
        if subprocess.check_output(
            ["git", "status", "--porcelain"], cwd=ROOT.parent, text=True
        ).strip():
            git_rev += "-dirty"
    except (OSError, subprocess.SubprocessError):
        pass
    env_flags = {
        k: os.environ[k]
        for k in ("RUSTFLAGS", "CFLAGS", "GOAMD64")
        if os.environ.get(k)
    }
    results = {
        "date": datetime.now(timezone.utc).isoformat(),
        "git": git_rev,
        "platform": platform.platform(),
        "cpu": cpu,
        "affinity": args.cpu,
        "env": env_flags,
        "versions": versions,
        "quick": args.quick,
        "baseline": baseline,
        "manifest": hashlib.sha256(MANIFEST.read_bytes()).hexdigest(),
        "groups": {},
    }
    for index, (name, paths) in enumerate(groups.items()):
        size = sum(p.stat().st_size for p in paths)
        rows = {}
        results["groups"][name] = {
            "bytes": size,
            "documents": len(paths),
            "engines": rows,
        }
        offset = index % len(selected)
        order = selected[offset:] + selected[:offset]
        outputs = {}
        for engine in order:
            print(name, engine, flush=True, file=sys.stderr)
            row, outputs[engine] = measure(programs[engine], engine, paths, args.quick)
            rows[engine] = row
            print(
                f"  {size * 1e9 / 2**20 / statistics.median(row['times_ns']):.2f} MiB/s",
                file=sys.stderr,
            )
        for engine, row in rows.items():
            row["different_inputs"] = [
                p.stem
                for p, a, b in zip(paths, outputs[baseline], outputs[engine])
                if a != b
            ]
    path = RESULT
    if args.quick:
        path = OUT / "quick.json"
    elif set(selected) != LANGUAGES.keys():
        path = OUT / "filtered.json"
    path.write_text(json.dumps(results, indent=2) + "\n")
    print(path, flush=True)
    subprocess.run([sys.executable, ROOT / "scripts/report.py", path], check=True)


if __name__ == "__main__":
    main()

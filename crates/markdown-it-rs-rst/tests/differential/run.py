"""Compare the Rust RST renderer with the pinned Docutils HTML5 writer."""

import argparse
import io
import json
import os
import random
import subprocess
import sys
import time
from itertools import chain
from pathlib import Path

import docutils
from compare import project
from docutils.core import publish_parts
from docutils.utils import SystemMessage

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
VERSION = (HERE / "requirements.txt").read_text(encoding="utf-8").strip().split("==")[1]
ORACLE_SETTINGS = {
    "_disable_config": True,
    "doctitle_xform": False,
    "file_insertion_enabled": False,
    "halt_level": 2,
    "initial_header_level": 1,
    "raw_enabled": False,
    "syntax_highlight": "none",
    "toc_backlinks": None,
}


def build_adapter():
    result = subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "-p",
            "markdown-it-rs-rst",
            "--example",
            "rst-differential",
            "--message-format=json",
        ],
        cwd=ROOT,
        text=True,
        stdout=subprocess.PIPE,
        check=True,
    )
    for line in result.stdout.splitlines():
        message = json.loads(line)
        if message["reason"] == "compiler-message":
            sys.stderr.write(message["message"].get("rendered") or "")
        if (
            message.get("executable")
            and message["target"]["name"] == "rst-differential"
        ):
            return Path(message["executable"])
    raise RuntimeError("cargo did not report the RST adapter executable")


def fixture_cases():
    fixtures = json.loads((HERE / "cases.json").read_text(encoding="utf-8"))
    for case in fixtures:
        if "source_file" in case:
            case["source"] = (HERE / case.pop("source_file")).read_text(
                encoding="utf-8"
            )
        yield case


def generated_cases(seed, iterations):
    rng = random.Random(seed)
    words = ["alpha", "café", "中文", "e\u0301", "delta"]
    for index in range(iterations):
        first, second, third = rng.sample(words, 3)
        inline = rng.choice(
            [
                f"*{first}* and **{second}** with ``{third}``.",
                f"``{first}`` and *{second}* with **{third}**.",
                f"**{first}** and ``{second}`` with *{third}*.",
            ]
        )
        block = rng.choice(
            [
                f"- {first}\n- {second}\n",
                f"3. {first}\n4. {second}\n",
                f"Example::\n\n    {first}  {second}\n      {third}\n",
                f".. note::\n\n   {first} and **{second}**.\n",
                f"See Site_.\n\n.. _Site: https://example.org/{rng.randrange(1000)}\n",
            ]
        )
        parts = [inline, block]
        if rng.choice([False, True]):
            parts.reverse()
        yield {
            "id": f"generated-{index}",
            "source": "\n\n".join(part.rstrip("\n") for part in parts) + "\n",
            "tags": [
                "admonition",
                "a",
                "code",
                "em",
                "li",
                "ol",
                "pre",
                "strong",
                "ul",
            ],
        }


def mismatch(case, oracle, rust):
    if not oracle:
        return "the fixture selected no elements from Docutils"
    known = case.get("known_difference")
    if rust == oracle:
        return "known difference now matches; remove its baseline" if known else None
    if known and rust == known["rust"] and oracle == known["docutils"]:
        return None
    return "known difference changed" if known else "semantic output differs"


def compare_case(case, adapter, timeout, record):
    source = case["source"]
    warnings = io.StringIO()
    try:
        record["docutils_html"] = publish_parts(
            source,
            writer_name="html5",
            settings_overrides={**ORACLE_SETTINGS, "warning_stream": warnings},
        )["fragment"]
        record["docutils"] = project(record["docutils_html"], case["tags"])
    except SystemMessage as error:
        return f"Docutils rejected the input: {error}"

    result = subprocess.run(
        [adapter],
        input=source,
        capture_output=True,
        encoding="utf-8",
        timeout=timeout,
        check=False,
    )
    record["rust_html"] = result.stdout
    if result.returncode:
        record["rust_stderr"] = result.stderr
        return f"Rust adapter exited with status {result.returncode}"
    record["rust"] = project(result.stdout, case["tags"])
    return mismatch(case, record["docutils"], record["rust"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--case", help="run a single named fixture")
    selection.add_argument("--replay", type=Path, help="rerun a saved failed case")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--iterations", type=int, default=100)
    parser.add_argument(
        "--timeout", type=float, default=5, help="Rust timeout in seconds per case"
    )
    parser.add_argument("--rust-bin", type=Path, help="use a previously built adapter")
    parser.add_argument("--failures-dir", type=Path, default=HERE / "failures")

    args = parser.parse_args()
    if args.iterations < 0 or not 0 < args.timeout < float("inf"):
        parser.error(
            "--iterations must be nonnegative and --timeout must be positive and finite"
        )
    if docutils.__version__ != VERSION:
        parser.error(f"Docutils {VERSION} required, found {docutils.__version__}")

    if args.replay:
        saved = json.loads(args.replay.read_text(encoding="utf-8"))
        if saved["docutils_version"] != VERSION:
            parser.error(f"replay requires Docutils {saved['docutils_version']}")
        cases = [saved["case"]]
        seed = saved["seed"]
    else:
        fixtures = list(fixture_cases())
        seed = args.seed
        if args.case:
            cases = [case for case in fixtures if case["id"] == args.case]
            if not cases:
                parser.error(f"unknown fixture: {args.case}")
        else:
            cases = chain(fixtures, generated_cases(seed, args.iterations))

    adapter = args.rust_bin.resolve() if args.rust_bin else build_adapter()
    known_count = 0
    count = 0
    for count, case in enumerate(cases, start=1):
        record = {"docutils_version": VERSION, "seed": seed, "case": case}
        try:
            error = compare_case(case, adapter, args.timeout, record)
        except (OSError, subprocess.TimeoutExpired) as cause:
            error = str(cause)
        if error:
            record["error"] = error
            args.failures_dir.mkdir(parents=True, exist_ok=True)
            path = args.failures_dir / f"{time.time_ns()}-{os.getpid()}.json"
            path.write_text(
                json.dumps(record, ensure_ascii=False, indent=2) + "\n",
                encoding="utf-8",
            )
            print(f"FAIL {case['id']}: {error}", file=sys.stderr)
            print(
                f"Replay: python3 {Path(__file__).resolve()} --replay {path}",
                file=sys.stderr,
            )
            return 1
        known_count += "known_difference" in case

    print(
        f"PASS: {count} cases, {known_count} known differences; seed={seed}; Docutils={VERSION}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())

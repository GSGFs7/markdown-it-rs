"""Compare the Rust RST renderer with the pinned Docutils HTML5 writer."""

import argparse
import io
import json
import os
import random
import re
import subprocess
import sys
import time
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor
from itertools import chain
from pathlib import Path

import docutils
from compare import project
from docutils import nodes
from docutils.core import publish_parts
from docutils.parsers.rst import Directive, directives, roles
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
CORPUS_TAGS = (
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "p",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "table",
    "th",
    "td",
    "pre",
    "code",
    "em",
    "strong",
    "a",
    "img",
    "blockquote",
    "admonition",
    "footnote-reference",
    "citation-reference",
    "line-block",
    "option",
    "attribution",
    "hr",
)
_DIRECTIVE_RE = re.compile(r'Unknown directive type "([^"]+)"')
_ROLE_RE = re.compile(r'Unknown interpreted text role "([^"]+)"')
_REGISTERED_STUBS = set()


class _WildcardOptionSpec(dict):
    def __contains__(self, key):
        return True

    def __getitem__(self, key):
        return directives.unchanged

    def get(self, key, default=None):
        return directives.unchanged

    def __bool__(self):
        return True


def _stub_role_fn(name, rawtext, text, lineno, inliner, options=None, content=None):
    return [nodes.literal(rawtext, text)], []


def _make_stub_directive(directive_name):
    class _StubDirective(Directive):
        has_content = True
        optional_arguments = 1
        final_argument_whitespace = True
        option_spec = _WildcardOptionSpec()

        def run(self):
            node = nodes.container(
                classes=["rst-directive", f"rst-directive-{directive_name}"]
            )
            arg = " ".join(self.arguments).strip()
            if arg:
                node += nodes.paragraph("", arg, classes=["rst-directive-title"])
            if self.content:
                self.state.nested_parse(self.content, self.content_offset, node)
            return [node]

    return _StubDirective


def register_sphinx_stubs(constructs):
    for key in constructs:
        if key in _REGISTERED_STUBS:
            continue
        if key.startswith("role:"):
            role_name = key[len("role:") :]
            roles.register_local_role(role_name, _stub_role_fn)
            _REGISTERED_STUBS.add(key)
        elif key.startswith("directive:"):
            dir_name = key[len("directive:") :]
            directives.register_directive(dir_name, _make_stub_directive(dir_name))
            _REGISTERED_STUBS.add(key)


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


def tag_differences(oracle, rust):
    oracle_by_tag = defaultdict(Counter)
    rust_by_tag = defaultdict(Counter)
    for item in oracle:
        oracle_by_tag[item["tag"]][json.dumps(item, sort_keys=True)] += 1
    for item in rust:
        rust_by_tag[item["tag"]][json.dumps(item, sort_keys=True)] += 1
    diffs = {}
    for tag in sorted(set(oracle_by_tag) | set(rust_by_tag)):
        o_cnt = oracle_by_tag[tag]
        r_cnt = rust_by_tag[tag]
        delta = sum((o_cnt - r_cnt).values()) + sum((r_cnt - o_cnt).values())
        if delta:
            diffs[tag] = delta
    return diffs


def unknown_constructs(warning_text):
    counts = Counter()
    for name in _DIRECTIVE_RE.findall(warning_text):
        counts[f"directive:{name}"] += 1
    for name in _ROLE_RE.findall(warning_text):
        counts[f"role:{name}"] += 1
    return counts


def _first_tag_diff_example(oracle, rust, tag):
    o_items = [item for item in oracle if item["tag"] == tag]
    r_items = [item for item in rust if item["tag"] == tag]
    r_counter = Counter(json.dumps(item, sort_keys=True) for item in r_items)
    o_counter = Counter(json.dumps(item, sort_keys=True) for item in o_items)

    oracle_first = None
    rem = Counter(r_counter)
    for item in o_items:
        key = json.dumps(item, sort_keys=True)
        if rem[key] > 0:
            rem[key] -= 1
        else:
            oracle_first = item
            break

    rust_first = None
    rem = Counter(o_counter)
    for item in r_items:
        key = json.dumps(item, sort_keys=True)
        if rem[key] > 0:
            rem[key] -= 1
        else:
            rust_first = item
            break

    return oracle_first, rust_first


def _evaluate_corpus_file(job):
    rel_path, abs_path, adapter_path, timeout, sphinx_stubs = job
    source_name = Path(rel_path).parts[0] if len(Path(rel_path).parts) > 1 else "root"
    try:
        source = Path(abs_path).read_text(encoding="utf-8", errors="replace")
    except OSError as exc:
        return {
            "file": rel_path,
            "source": source_name,
            "status": "oracle-error",
            "clean": False,
            "stubbed_clean": False,
            "error": str(exc),
            "unknowns": {},
            "tag_diffs": {},
            "examples": {},
        }

    warnings = io.StringIO()
    corpus_settings = {
        **ORACLE_SETTINGS,
        "halt_level": 5,
        "report_level": 3,
        "warning_stream": warnings,
    }
    try:
        docutils_html = publish_parts(
            source,
            writer_name="html5",
            settings_overrides=corpus_settings,
        )["fragment"]
    except Exception as exc:
        warning_text = warnings.getvalue()
        return {
            "file": rel_path,
            "source": source_name,
            "status": "oracle-error",
            "clean": False,
            "stubbed_clean": False,
            "error": str(exc)[:500],
            "unknowns": dict(unknown_constructs(warning_text)),
            "tag_diffs": {},
            "examples": {},
        }

    warning_text = warnings.getvalue()
    clean = warning_text.strip() == ""
    unknown_counts = unknown_constructs(warning_text)
    unknowns = dict(unknown_counts)

    stubbed_clean = clean
    if sphinx_stubs and unknown_counts:
        pending = unknown_counts
        for _ in range(5):
            register_sphinx_stubs(pending)
            stub_warnings = io.StringIO()
            try:
                docutils_html = publish_parts(
                    source,
                    writer_name="html5",
                    settings_overrides={
                        **corpus_settings,
                        "warning_stream": stub_warnings,
                    },
                )["fragment"]
            except Exception as exc:
                return {
                    "file": rel_path,
                    "source": source_name,
                    "status": "oracle-error",
                    "clean": clean,
                    "stubbed_clean": False,
                    "error": str(exc)[:500],
                    "unknowns": unknowns,
                    "tag_diffs": {},
                    "examples": {},
                }
            stub_warning_text = stub_warnings.getvalue()
            stubbed_clean = stub_warning_text.strip() == ""
            next_unknowns = unknown_constructs(stub_warning_text)
            for k, v in next_unknowns.items():
                if k not in unknowns:
                    unknowns[k] = v
            if not next_unknowns or set(next_unknowns) <= set(pending):
                break
            pending = next_unknowns

    oracle = project(docutils_html, CORPUS_TAGS)

    try:
        result = subprocess.run(
            [adapter_path],
            input=source,
            capture_output=True,
            encoding="utf-8",
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return {
            "file": rel_path,
            "source": source_name,
            "status": "rust-timeout",
            "clean": clean,
            "stubbed_clean": stubbed_clean,
            "error": f"timed out after {timeout}s",
            "unknowns": unknowns,
            "tag_diffs": {},
            "examples": {},
        }
    except OSError as exc:
        return {
            "file": rel_path,
            "source": source_name,
            "status": "rust-crash",
            "clean": clean,
            "stubbed_clean": stubbed_clean,
            "error": str(exc)[:500],
            "unknowns": unknowns,
            "tag_diffs": {},
            "examples": {},
        }

    if result.returncode != 0:
        return {
            "file": rel_path,
            "source": source_name,
            "status": "rust-crash",
            "clean": clean,
            "stubbed_clean": stubbed_clean,
            "error": (result.stderr or f"exit status {result.returncode}")[:500],
            "unknowns": unknowns,
            "tag_diffs": {},
            "examples": {},
        }

    rust = project(result.stdout, CORPUS_TAGS)
    if rust == oracle:
        return {
            "file": rel_path,
            "source": source_name,
            "status": "match",
            "clean": clean,
            "stubbed_clean": stubbed_clean,
            "error": None,
            "unknowns": unknowns,
            "tag_diffs": {},
            "examples": {},
        }

    diffs = tag_differences(oracle, rust)
    examples = {}
    for tag in diffs:
        o_ex, r_ex = _first_tag_diff_example(oracle, rust, tag)
        examples[tag] = {
            "file": rel_path,
            "oracle_first_diff": o_ex,
            "rust_first_diff": r_ex,
        }
    return {
        "file": rel_path,
        "source": source_name,
        "status": "mismatch",
        "clean": clean,
        "stubbed_clean": stubbed_clean,
        "error": None,
        "unknowns": unknowns,
        "tag_diffs": diffs,
        "examples": examples,
    }


def run_corpus(
    corpus_dir, adapter, timeout, jobs, limit, report_path, sphinx_stubs=True
):
    files = sorted(
        p
        for p in corpus_dir.rglob("*")
        if p.is_file() and p.suffix.lower() in (".rst", ".txt")
    )
    if limit is not None:
        files = files[:limit]
    if not files:
        print(f"No .rst/.txt files found under {corpus_dir}", file=sys.stderr)
        return 1

    tasks = [
        (
            p.relative_to(corpus_dir).as_posix(),
            str(p),
            str(adapter),
            timeout,
            sphinx_stubs,
        )
        for p in files
    ]

    status_counts = Counter()
    clean_total = 0
    clean_match = 0
    stubbed_clean_total = 0
    stubbed_clean_match = 0
    per_source = defaultdict(lambda: Counter())
    tag_total_diff = Counter()
    tag_files_affected = Counter()
    tag_examples = {}
    unknown_totals = Counter()
    crashes = []

    with ProcessPoolExecutor(max_workers=jobs) as pool:
        for res in pool.map(_evaluate_corpus_file, tasks, chunksize=8):
            status = res["status"]
            src = res["source"]
            status_counts[status] += 1
            per_source[src]["total"] += 1
            per_source[src][status] += 1
            if res["clean"]:
                clean_total += 1
                per_source[src]["clean"] += 1
                if status == "match":
                    clean_match += 1
                    per_source[src]["clean_match"] += 1
            if res["stubbed_clean"]:
                stubbed_clean_total += 1
                per_source[src]["stubbed_clean"] += 1
                if status == "match":
                    stubbed_clean_match += 1
                    per_source[src]["stubbed_clean_match"] += 1
            for name, cnt in res["unknowns"].items():
                unknown_totals[name] += cnt
            for tag, cnt in res["tag_diffs"].items():
                tag_total_diff[tag] += cnt
                tag_files_affected[tag] += 1
                if tag not in tag_examples:
                    tag_examples[tag] = res["examples"][tag]
            if status in ("rust-crash", "rust-timeout"):
                crashes.append(
                    {
                        "file": res["file"],
                        "source": src,
                        "status": status,
                        "error": res["error"],
                    }
                )

    total_files = len(tasks)
    matches = status_counts["match"]
    overall_rate = matches / total_files if total_files else 0.0
    clean_rate = clean_match / clean_total if clean_total else 0.0
    stubbed_clean_rate = (
        stubbed_clean_match / stubbed_clean_total if stubbed_clean_total else 0.0
    )

    per_source_report = {}
    for src in sorted(per_source):
        sc = per_source[src]
        t = sc["total"]
        ct = sc["clean"]
        sct = sc["stubbed_clean"]
        rate = round(sc["match"] / t, 4) if t else 0.0
        per_source_report[src] = {
            "total": t,
            "clean": ct,
            "stubbed_clean": sct,
            "match": sc["match"],
            "mismatch": sc["mismatch"],
            "oracle_error": sc["oracle-error"],
            "rust_crash": sc["rust-crash"],
            "rust_timeout": sc["rust-timeout"],
            "stubbed_match_rate": rate,
            "match_rate": rate,
            "clean_match_rate": round(sc["clean_match"] / ct, 4) if ct else 0.0,
            "stubbed_clean_match_rate": (
                round(sc["stubbed_clean_match"] / sct, 4) if sct else 0.0
            ),
        }

    sorted_tags = sorted(
        tag_files_affected,
        key=lambda t: (-tag_files_affected[t], -tag_total_diff[t], t),
    )
    tag_ranking = {
        tag: {
            "total_diff": tag_total_diff[tag],
            "files_affected": tag_files_affected[tag],
            "example": tag_examples[tag],
        }
        for tag in sorted_tags
    }
    unknown_ranking = dict(unknown_totals.most_common())

    report = {
        "docutils_version": VERSION,
        "sphinx_stubs": sphinx_stubs,
        "corpus_dir": str(corpus_dir),
        "timestamp": int(time.time()),
        "total_files": total_files,
        "clean_files": clean_total,
        "clean_matches": clean_match,
        "stubbed_clean_files": stubbed_clean_total,
        "stubbed_clean_matches": stubbed_clean_match,
        "status_counts": {
            "match": status_counts["match"],
            "mismatch": status_counts["mismatch"],
            "oracle-error": status_counts["oracle-error"],
            "rust-crash": status_counts["rust-crash"],
            "rust-timeout": status_counts["rust-timeout"],
        },
        "stubbed_match_rate": round(overall_rate, 4),
        "overall_match_rate": round(overall_rate, 4),
        "clean_match_rate": round(clean_rate, 4),
        "stubbed_clean_match_rate": round(stubbed_clean_rate, 4),
        "per_source": per_source_report,
        "tag_ranking": tag_ranking,
        "unknown_constructs": unknown_ranking,
        "crashes_and_timeouts": crashes,
    }

    if report_path is None:
        report_path = HERE / "reports" / f"corpus-{report['timestamp']}.json"
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report_path.write_text(
        json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )

    label = "stubbed" if sphinx_stubs else "raw"
    print(
        f"CORPUS ({label}): {total_files} files | {label}_match {matches}/{total_files} ({overall_rate:.1%}) "
        f"| docutils-clean {clean_match}/{clean_total} ({clean_rate:.1%}) "
        f"| stubbed-clean {stubbed_clean_match}/{stubbed_clean_total} ({stubbed_clean_rate:.1%}) "
        f"| oracle-error={status_counts['oracle-error']} "
        f"rust-crash={status_counts['rust-crash']} rust-timeout={status_counts['rust-timeout']}"
    )
    print("Per source:")
    for src, info in per_source_report.items():
        print(
            f"  {src}: {info['match']}/{info['total']} ({info['stubbed_match_rate']:.1%}) "
            f"[clean {sc_rate(info)}]"
        )
    print("Top 20 tags by files affected:")
    for tag in sorted_tags[:20]:
        print(
            f"  {tag:20s} files={tag_files_affected[tag]:4d} diff={tag_total_diff[tag]:6d}"
        )
    print("Top 20 unknown constructs:")
    for name, cnt in list(unknown_totals.most_common(20)):
        print(f"  {name:32s} count={cnt:5d}")
    if crashes:
        print(f"Crashes/timeouts ({len(crashes)}):")
        for item in crashes:
            print(f"  [{item['status']}] {item['file']}: {item['error']}")
    print(f"Report written: {report_path}")
    return 1 if crashes else 0


def sc_rate(info):
    if not info["clean"]:
        return "n/a"
    return f"{info['clean_match_rate']:.1%} of {info['clean']}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--case", help="run a single named fixture")
    selection.add_argument("--replay", type=Path, help="rerun a saved failed case")
    selection.add_argument(
        "--corpus", type=Path, help="compare all .rst/.txt files in a corpus directory"
    )
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--iterations", type=int, default=100)
    parser.add_argument(
        "--timeout", type=float, default=5, help="Rust timeout in seconds per case"
    )
    parser.add_argument("--rust-bin", type=Path, help="use a previously built adapter")
    parser.add_argument("--failures-dir", type=Path, default=HERE / "failures")
    parser.add_argument("--report", type=Path, help="corpus report output JSON path")
    parser.add_argument("--jobs", type=int, default=os.cpu_count() or 1)
    parser.add_argument("--limit", type=int, help="limit number of corpus files")
    parser.add_argument(
        "--sphinx-stubs",
        action=argparse.BooleanOptionalAction,
        default=True,
        help="register fallback stubs for unknown Sphinx roles/directives in corpus mode",
    )

    args = parser.parse_args()
    if args.iterations < 0 or not 0 < args.timeout < float("inf"):
        parser.error(
            "--iterations must be nonnegative and --timeout must be positive and finite"
        )
    if args.jobs < 1:
        parser.error("--jobs must be >= 1")
    if docutils.__version__ != VERSION:
        parser.error(f"Docutils {VERSION} required, found {docutils.__version__}")

    if args.corpus is not None:
        adapter = args.rust_bin.resolve() if args.rust_bin else build_adapter()
        return run_corpus(
            args.corpus,
            adapter,
            args.timeout,
            args.jobs,
            args.limit,
            args.report,
            sphinx_stubs=args.sphinx_stubs,
        )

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

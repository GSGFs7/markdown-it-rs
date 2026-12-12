"""Render a collected comparison and optionally replace only the README table."""

import argparse
import hashlib
import json
import math
import statistics
from pathlib import Path

from compare import LANGUAGES, RESULT
from download import CATEGORIES, MANIFEST, ROOT

START = "<!-- benchmark:start -->"
END = "<!-- benchmark:end -->"
LABELS = {
    "markdig": "Markdig (C#)",
    "marked": "Marked (JS)",
    "markdown-it-rs": "**markdown-it-rs**",
}
LANG_LABELS = {"rust": "Rust", "c": "C", "go": "Go", "js": "JS", "dotnet": "C#"}


def throughput(group, engine):
    times = group["engines"][engine]["times_ns"]
    if not times or not all(math.isfinite(t) and t > 0 for t in times):
        raise ValueError("Invalid sample")
    return group["bytes"] * 1e9 / (2**20 * statistics.median(times))


def table(result):
    groups = [result["groups"][key] for key in CATEGORIES]
    base = result["baseline"]
    speeds = {e: [throughput(g, e) for g in groups] for e in groups[0]["engines"]}
    ratios = {
        e: statistics.geometric_mean(a / b for a, b in zip(speeds[base], values))
        for e, values in speeds.items()
    }
    rows = [["Engine", "README", "Docs", "Articles", "Multilingual", "Spec", "Geomean"]]
    for e in [base] + sorted(speeds.keys() - {base}, key=ratios.get):
        label = LABELS.get(e, f"{e} ({LANG_LABELS[LANGUAGES[e]]})")
        ratio = f"{ratios[e]:.2f}×"
        rows.append(
            [
                label,
                *[f"{v:.1f}" for v in speeds[e]],
                f"**{ratio}**" if e == base else ratio,
            ]
        )
    widths = [max(map(len, col)) for col in zip(*rows)]
    rows.insert(1, ["-" * widths[0]] + ["-" * (w - 1) + ":" for w in widths[1:]])
    return "\n".join(
        "| "
        + " | ".join(
            s.ljust(w) if i == 0 else s.rjust(w)
            for i, (s, w) in enumerate(zip(row, widths))
        )
        + " |"
        for row in rows
    )


def update(text, result):
    if result["quick"] or result["baseline"] != "markdown-it-rs":
        raise ValueError(
            "README requires a full comparison with markdown-it-rs as baseline"
        )
    if result["manifest"] != hashlib.sha256(MANIFEST.read_bytes()).hexdigest():
        raise ValueError("Corpus manifest changed since measurement")
    for key in CATEGORIES:
        group = result["groups"][key]
        if group["engines"].keys() != LANGUAGES.keys() or any(
            len(r["times_ns"]) != 30 for r in group["engines"].values()
        ):
            raise ValueError("README requires all engines and 30 samples per group")
    if (
        text.count(START) != 1
        or text.count(END) != 1
        or text.index(START) > text.index(END)
    ):
        raise ValueError("Expected one benchmark region")
    return (
        text.split(START)[0]
        + START
        + "\n"
        + table(result)
        + "\n"
        + END
        + text.split(END)[1]
    )


def warnings(result):
    if result["quick"]:
        return []
    messages = []
    for name, group in result["groups"].items():
        for engine, row in group["engines"].items():
            times = row["times_ns"]
            half = len(times) // 2
            if half > 0:
                drift = (
                    statistics.median(times[half:]) / statistics.median(times[:half])
                    - 1
                )
                if abs(drift) > 0.10:
                    messages.append(
                        f"Timing drift: {engine} {name} second-half median {drift:+.1%}"
                    )
            if len(times) >= 2:
                cv = statistics.stdev(times) / statistics.mean(times) * 100
                if cv > 5.0:
                    messages.append(f"High variance: {engine} {name} CV {cv:.1f}%")
    return messages


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, nargs="?", default=RESULT)
    parser.add_argument("--update-readme", action="store_true")
    args = parser.parse_args()
    result = json.loads(args.path.read_text())
    if args.update_readme:
        path = ROOT.parent / "README.md"
        updated = update(path.read_text(), result)
        path.write_text(updated)
    print(
        "Smoke test only" if result["quick"] else "MiB/s",
        "— baseline",
        result["baseline"],
    )
    print(table(result))
    for message in warnings(result):
        print(message)
    print("\nHTML differences after normalization (document counts):")
    engines = next(iter(result["groups"].values()))["engines"]
    for engine in engines:
        count = sum(
            len(g["engines"][engine]["different_inputs"])
            for g in result["groups"].values()
        )
        print(engine, count)


if __name__ == "__main__":
    main()

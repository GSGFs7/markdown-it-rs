"""Fetch pinned real-world reStructuredText corpora into tests/differential/corpus/."""

import argparse
import hashlib
import http.client
import io
import json
import re
import shutil
import sys
import tarfile
import time
import urllib.error
import urllib.request
from pathlib import Path, PurePosixPath

HERE = Path(__file__).resolve().parent
MANIFEST_PATH = HERE / "corpus_sources.json"
LOCK_PATH = HERE / "corpus.lock.json"
DEFAULT_CORPUS_DIR = HERE / "corpus"
USER_AGENT = "markdown-it-rs-rst-corpus-fetcher/1.0"


def glob_to_regex(pattern):
    parts = []
    i = 0
    n = len(pattern)
    while i < n:
        if pattern[i : i + 3] == "**/":
            parts.append("(?:.*/)?")
            i += 3
        elif pattern[i : i + 2] == "**":
            parts.append(".*")
            i += 2
        elif pattern[i] == "*":
            parts.append("[^/]*")
            i += 1
        elif pattern[i] == "?":
            parts.append("[^/]")
            i += 1
        else:
            parts.append(re.escape(pattern[i]))
            i += 1
    return re.compile("^" + "".join(parts) + "$")


def match_any(rel_path, patterns):
    return any(p.match(rel_path) for p in patterns)


def fetch_bytes(url, timeout=120, retries=3):
    last_err: Exception = None
    for attempt in range(retries):
        req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                return resp.read()
        except (
            http.client.IncompleteRead,
            urllib.error.URLError,
            TimeoutError,
            OSError,
        ) as err:
            last_err = err
            if attempt + 1 < retries:
                time.sleep(1.0 * (attempt + 1))
    raise last_err


def fetch_json(url, timeout=60):
    return json.loads(fetch_bytes(url, timeout=timeout).decode("utf-8"))


def sha256_hex(data):
    return hashlib.sha256(data).hexdigest()


def safe_relative_after_strip(member_name):
    if member_name.startswith("/"):
        raise ValueError(f"Unsafe absolute tar member path: {member_name}")
    raw_parts = PurePosixPath(member_name).parts
    if not raw_parts:
        return None
    parts = [p for p in raw_parts if p != "."]
    if any(p == ".." for p in parts):
        raise ValueError(f"Unsafe parent traversal in tar member: {member_name}")
    if len(parts) <= 1:
        return None
    return "/".join(parts[1:])


def extract_tarball_source(name, cfg, corpus_dir, lock, update_lock, force):
    dest_dir = corpus_dir / name
    tarball_locks = lock.setdefault("tarballs", {})

    if cfg["kind"] == "tarball":
        url = cfg["url"]
        expected_pypi_sha = None
    elif cfg["kind"] == "pypi-sdist":
        meta_url = f"https://pypi.org/pypi/{cfg['package']}/{cfg['version']}/json"
        existing_url = next(
            (u for u in tarball_locks if f"/{cfg['package']}-{cfg['version']}." in u),
            None,
        )
        if (
            existing_url
            and not update_lock
            and not force
            and dest_dir.exists()
            and any(dest_dir.rglob("*"))
        ):
            count = sum(1 for p in dest_dir.rglob("*") if p.is_file())
            print(f"[skip] {name}: {count} files already present (locked)")
            return count
        meta = fetch_json(meta_url)
        sdist = next(
            (u for u in meta.get("urls", []) if u.get("packagetype") == "sdist"),
            None,
        )
        if not sdist:
            raise RuntimeError(f"No sdist found for {cfg['package']}=={cfg['version']}")
        url = sdist["url"]
        expected_pypi_sha = sdist.get("digests", {}).get("sha256")
    else:
        raise ValueError(f"Unknown source kind: {cfg['kind']}")

    locked = tarball_locks.get(url)
    if (
        locked
        and not update_lock
        and not force
        and dest_dir.exists()
        and any(dest_dir.rglob("*"))
    ):
        count = sum(1 for p in dest_dir.rglob("*") if p.is_file())
        print(f"[skip] {name}: {count} files already present (locked)")
        return count

    print(f"[fetch] {name} <- {url}")
    data = fetch_bytes(url)
    digest = sha256_hex(data)

    if expected_pypi_sha and digest != expected_pypi_sha:
        raise RuntimeError(
            f"PyPI digest mismatch for {name}: expected {expected_pypi_sha}, got {digest}"
        )

    if locked and not update_lock:
        if digest != locked["sha256"]:
            raise RuntimeError(
                f"Lock sha256 mismatch for {url}: expected {locked['sha256']}, got {digest}"
            )
    else:
        tarball_locks[url] = {"sha256": digest}

    if dest_dir.exists():
        shutil.rmtree(dest_dir)
    dest_dir.mkdir(parents=True, exist_ok=True)

    patterns = [glob_to_regex(pat) for pat in cfg["includes"]]
    extracted = 0
    dest_resolved = dest_dir.resolve()
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:*") as tf:
        for member in tf.getmembers():
            if not member.isreg():
                continue
            rel = safe_relative_after_strip(member.name)
            if not rel or not match_any(rel, patterns):
                continue
            target = (dest_dir / rel).resolve()
            if not target.is_relative_to(dest_resolved):
                raise ValueError(f"Path escape detected for {member.name}")
            target.parent.mkdir(parents=True, exist_ok=True)
            fobj = tf.extractfile(member)
            if fobj is None:
                continue
            with fobj:
                target.write_bytes(fobj.read())
            extracted += 1

    print(f"[ok] {name}: extracted {extracted} files (sha256={digest[:12]}...)")
    return extracted


def fetch_pypi_readmes(names, corpus_dir, lock, update_lock, force):
    dest_dir = corpus_dir / "pypi-readmes"
    dest_dir.mkdir(parents=True, exist_ok=True)
    readme_locks = lock.setdefault("pypi_readmes", {})

    if (
        not update_lock
        and not force
        and readme_locks
        and all(
            (dest_dir / f"{pkg}-{info['version']}.rst").is_file()
            for pkg, info in readme_locks.items()
            if info is not None
        )
        and all(pkg in readme_locks for pkg in names)
    ):
        kept = sum(1 for info in readme_locks.values() if info is not None)
        print(f"[skip] pypi-readmes: {kept} files already present (locked)")
        return kept

    if force:
        shutil.rmtree(dest_dir)
        dest_dir.mkdir(parents=True, exist_ok=True)

    kept = 0
    for pkg in names:
        locked = readme_locks.get(pkg) if not update_lock else None
        if locked is None and pkg in readme_locks and not update_lock:
            # Explicitly recorded as non-rst in lock
            continue

        if locked is not None:
            version = locked["version"]
            target = dest_dir / f"{pkg}-{version}.rst"
            if target.is_file() and not force:
                digest = sha256_hex(target.read_bytes())
                if digest == locked["sha256"]:
                    kept += 1
                    continue
            url = f"https://pypi.org/pypi/{pkg}/{version}/json"
        else:
            url = f"https://pypi.org/pypi/{pkg}/json"

        try:
            meta = fetch_json(url, timeout=60)
        except urllib.error.HTTPError as err:
            print(f"[warn] pypi-readmes/{pkg}: HTTP {err.code}", file=sys.stderr)
            continue

        info = meta.get("info", {})
        version = info.get("version") or ""
        ctype = (info.get("description_content_type") or "").lower()
        desc = info.get("description") or ""

        if "text/x-rst" not in ctype or not desc.strip():
            if not locked:
                readme_locks[pkg] = None
            continue

        encoded = desc.encode("utf-8")
        digest = sha256_hex(encoded)
        if locked is not None and not update_lock:
            if digest != locked["sha256"]:
                raise RuntimeError(
                    f"Lock sha256 mismatch for pypi-readmes/{pkg}=={version}"
                )
        else:
            readme_locks[pkg] = {"version": version, "sha256": digest}

        target = dest_dir / f"{pkg}-{version}.rst"
        target.write_bytes(encoded)
        kept += 1

    print(f"[ok] pypi-readmes: {kept} text/x-rst READMEs")
    return kept


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--corpus-dir", type=Path, default=DEFAULT_CORPUS_DIR)
    parser.add_argument(
        "--update-lock",
        action="store_true",
        help="recompute/refresh corpus.lock.json entries",
    )
    parser.add_argument(
        "--force",
        action="store_true",
        help="redownload and overwrite existing extracted corpus files",
    )
    args = parser.parse_args()

    manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
    if LOCK_PATH.is_file() and not args.update_lock:
        lock = json.loads(LOCK_PATH.read_text(encoding="utf-8"))
    else:
        lock = {}

    total = 0
    try:
        for name, cfg in manifest.get("tarballs", {}).items():
            total += extract_tarball_source(
                name, cfg, args.corpus_dir, lock, args.update_lock, args.force
            )

        total += fetch_pypi_readmes(
            manifest.get("pypi_readmes", []),
            args.corpus_dir,
            lock,
            args.update_lock,
            args.force,
        )
    finally:
        LOCK_PATH.write_text(
            json.dumps(lock, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
            encoding="utf-8",
        )
    print(f"Total corpus files: {total}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

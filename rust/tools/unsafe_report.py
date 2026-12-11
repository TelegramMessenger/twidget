#!/usr/bin/env python3
"""What the helper's Rust build leaves to trust: `unsafe` in the workspace and in every crate it links
(proc-macro crates and what only they use run in the compiler, not in the process, and are left out).

Counts the `unsafe` keyword outside comments and literals in each package's .rs files (the workspace's
own in all its targets, a dependency's without tests/, benches/ and examples/), checks that every
workspace crate root carries #![forbid(unsafe_code)], and fails when any package but those in ALLOWED (the
C ABI crate and nova-safe's audited allocator) has `unsafe` or a root lacks the attribute. Run with `python -I tools/unsafe_report.py` from
anywhere; --files lists the places.

Two crates, each known by its exact source, have `unsafe` that the helper's build leaves out; it is shown as excluded,
apart from what counts. libprisma at ../../libprisma/rust: src/capi.rs, its C interface, a module its src/lib.rs
compiles only with `c-api`, while nothing turns `c-api` on; every other file counts. UnigramDev's regress at the
revision libprisma pins, with exactly `std`, `prohibit-unsafe` and `index-positions` both in the resolve and from the
helper library's own normal dependencies: its 29 `unsafe` were read at that revision, and each is compiled out by
`#[cfg]` (the `pattern` module's among them), sits in the dead branch of `if cfg!(feature = "prohibit-unsafe")` or in
what only such a branch calls, or in `RefPosition`, which nothing uses once `index-positions` makes positions indexes.
Another revision or feature set counts as any crate, and so does nova-safe's own `regress`.
"""

import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# The only crates that may hold `unsafe`: the C ABI between the C++ OS glue and the helper (rust/PLAN.md), and
# nova-safe's metering allocator, the helper's global allocator (twidget_helper_ffi), which counts each widget engine's
# memory: nova-safe's audited `unsafe`, its one file.
ALLOWED = {"twidget_helper_ffi", "nova_meter"}

# The crates with excluded `unsafe` (see the docstring) and the helper library whose own dependencies must turn on
# regress's reviewed features.
LIBPRISMA = os.path.join(ROOT, "..", "..", "libprisma", "rust", "Cargo.toml")
LIBPRISMA_CAPI = re.compile(r'^#\[cfg\(feature = "c-api"\)\]\n#\[allow\(unsafe_code\)\]\nmod capi;$', re.M)
REGRESS = ("git+https://github.com/UnigramDev/regress?rev=7c02c03a8a8c2fbddb74c167f15c3875247ebb69"
           "#7c02c03a8a8c2fbddb74c167f15c3875247ebb69")
REGRESS_FEATURES = {"std", "prohibit-unsafe", "index-positions"}
HELPER = "twidget_helper_ffi"

FORBID = re.compile(r"#!\[\s*forbid\s*\(\s*unsafe_code\s*\)\s*\]")
WORD = re.compile(r"\bunsafe\b")


def strip(source):
    """The source with comments, strings and char literals blanked, newlines kept."""
    out = []
    i, n = 0, len(source)
    while i < n:
        c = source[i]
        if source.startswith("//", i):
            j = source.find("\n", i)
            j = n if j < 0 else j
            i = j
            continue
        if source.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if source.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif source.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            out.append("\n" * source.count("\n", i, j))
            i = j
            continue
        raw = re.match(r"b?r(#*)\"", source[i:i + 260])
        if raw and (i == 0 or not (source[i - 1].isalnum() or source[i - 1] == "_")):
            end = '"' + raw.group(1)
            j = source.find(end, i + raw.end())
            j = n if j < 0 else j + len(end)
            out.append("\n" * source.count("\n", i, j))
            i = j
            continue
        if c == '"' or (c == "b" and source.startswith('b"', i)):
            j = i + (2 if c == "b" else 1)
            while j < n and source[j] != '"':
                j += 2 if source[j] == "\\" else 1
            out.append("\n" * source.count("\n", i, j))
            i = j + 1
            continue
        if c == "'":
            lit = re.match(r"'(\\(x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|.)|[^\\'])'", source[i:i + 14])
            if lit:
                i += lit.end()
                continue
        out.append(c)
        i += 1
    return "".join(out)


def rust_files(directory, skip_tests):
    for base, dirs, files in os.walk(directory):
        dirs[:] = [d for d in dirs if d not in ("target", ".git") and not (skip_tests and d in ("tests", "benches", "examples"))]
        for name in files:
            if name.endswith(".rs"):
                yield os.path.join(base, name)


def count(directory, skip_tests):
    total, places = 0, []
    for path in rust_files(directory, skip_tests):
        with open(path, encoding="utf-8", errors="replace") as f:
            text = strip(f.read())
        for number, line in enumerate(text.split("\n"), 1):
            hits = len(WORD.findall(line))
            if hits:
                total += hits
                places.append((path, number, hits))
    return total, places


def linked_packages(metadata):
    """The workspace and what its crates link: normal dependencies, not dev or build ones."""
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    packages = {p["id"]: p for p in metadata["packages"]}
    seen, todo = set(), list(metadata["workspace_members"])
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        # A proc-macro and what only it uses run in the compiler, not in the process (nova-safe's safe/TCB.md method).
        if any("proc-macro" in t["kind"] for t in packages[pid]["targets"]):
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            kinds = [k["kind"] for k in dep["dep_kinds"]]
            if pid in metadata["workspace_members"] or any(k is None for k in kinds):
                if any(k is None for k in kinds):
                    todo.append(dep["pkg"])
    return [packages[p] for p in sorted(seen)]


def built_features(package):
    """The feature sets cargo builds a package with in the helper library for this host, as `cargo rustc -p
    twidget_helper_ffi` resolves them: through the library's normal dependencies alone, without what tests, build
    scripts, proc-macros or the other members turn on, which the resolve's features also have. One set for each place
    of the package in that tree, none when the library does not link it."""
    tree = subprocess.run(
        ["cargo", "tree", "--locked", "--package", HELPER, "--edges", "normal,no-proc-macro", "--invert", package["id"],
         "--depth", "0", "--prefix", "none", "--format", "{f}"],
        cwd=ROOT, capture_output=True, text=True)
    lines = tree.stdout.splitlines() if tree.returncode == 0 else []
    return {frozenset(filter(None, line.split(","))) for line in lines}


def excluded(package, places, features):
    """The places of `unsafe` the docstring's two cases leave out of a package, and why one of them leaves out none."""
    directory = os.path.dirname(package["manifest_path"])
    source = package.get("source")
    if source is None and os.path.realpath(package["manifest_path"]) == os.path.realpath(LIBPRISMA):
        with open(os.path.join(directory, "src", "lib.rs"), encoding="utf-8") as f:
            root = f.read()
        if "c-api" in features[package["id"]]:
            return [], "c-api is on"
        if not LIBPRISMA_CAPI.search(root) or len(re.findall(r"\bmod\s+capi\b", strip(root))) != 1:
            return [], "src/lib.rs does not compile src/capi.rs only with c-api"
        capi = os.path.join(directory, "src", "capi.rs")
        return [place for place in places if place[0] == capi], None
    if source == REGRESS:
        resolved, built = features[package["id"]], built_features(package)
        if resolved == REGRESS_FEATURES and built == {frozenset(REGRESS_FEATURES)}:
            return places, None
        return [], (f"features {sorted(resolved)} in the resolve and {sorted(sorted(f) for f in built)} in {HELPER}'s "
                    f"build, reviewed with {sorted(REGRESS_FEATURES)}")
    return [], None


def shown(path):
    try:
        return os.path.relpath(path, ROOT)
    except ValueError:
        return path


def main():
    show_files = "--files" in sys.argv
    metadata = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT, capture_output=True, text=True, check=True).stdout)
    members = set(metadata["workspace_members"])
    features = {node["id"]: set(node["features"]) for node in metadata["resolve"]["nodes"]}
    failed = False
    rows = []
    for package in linked_packages(metadata):
        directory = os.path.dirname(package["manifest_path"])
        own = package["id"] in members
        total, places = count(directory, skip_tests=not own)
        left_out, reason = excluded(package, places, features)
        places = [place for place in places if place not in left_out]
        skipped = sum(place[2] for place in left_out)
        total -= skipped
        missing = []
        if own:
            for target in package["targets"]:
                if set(target["kind"]) & {"lib", "bin", "staticlib", "cdylib", "rlib"}:
                    with open(target["src_path"], encoding="utf-8") as f:
                        if not FORBID.search(f.read()) and package["name"] not in ALLOWED:
                            missing.append(shown(target["src_path"]))
        allowed = package["name"] in ALLOWED
        bad = (total and not allowed) or missing
        failed = failed or bool(bad)
        origin = package.get("source") or ""
        source = "workspace" if own else ("registry" if origin.startswith("registry") else "git" if origin.startswith("git") else "path")
        state = ("allowed" if allowed else ("FAIL" if bad else "ok")) + (f", {skipped} excluded" if skipped else "")
        rows.append((package["name"], package["version"], source, total, state, skipped))
        for root in missing:
            print(f"{package['name']}: {root} has no #![forbid(unsafe_code)]")
        if reason:
            print(f"{package['name']} ({origin or shown(directory)}): {reason}")
        if show_files or (total and not allowed):
            for path, number, _ in places:
                print(f"  {shown(path)}:{number}")
        if show_files:
            for path, number, _ in left_out:
                print(f"  {shown(path)}:{number} excluded")
    width = max(len(r[0]) for r in rows)
    print(f"{'crate':<{width}}  version   source     unsafe  state")
    for name, version, source, total, state, _ in rows:
        print(f"{name:<{width}}  {version:<9} {source:<10} {total:>6}  {state}")
    linked = sum(1 for r in rows if r[2] != "workspace")
    print(f"{len(rows)} crates ({linked} linked from outside the workspace), "
          f"{sum(r[3] for r in rows if r[4] != 'allowed')} unsafe outside {sorted(ALLOWED)}, "
          f"{sum(r[5] for r in rows)} excluded")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())

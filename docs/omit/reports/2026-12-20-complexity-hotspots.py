"""Per package complexity baseline for docs/omit/reports/2026-12-20-complexity-hotspots.md.

Usage: python3 2026-12-20-complexity-hotspots.py <repository root>

Reads every git tracked source file under the root with lizard (1.26.2),
keeps product functions only, and prints one Markdown table row per package
and one for the whole repository. Read only: it writes nothing.
"""

import re
import statistics
import subprocess
import sys

import lizard

EXTENSIONS = (".rs", ".swift", ".py", ".js", ".mjs", ".cjs", ".ts", ".tsx")

# Generated, vendored, dist, d.ts and fixtures, as the report lists them.
EXCLUDED_PATH_PARTS = (
    "fixtures/", "testdata/", "vendor/", "vendored/", "third_party/",
    "dist/", "build/", "generated/", "node_modules/",
)
EXCLUDED_NAME_PARTS = ("generated", ".gen.")
EXCLUDED_SUFFIXES = (".d.ts",)
# Report scripts such as this one are not product code.
EXCLUDED_PREFIXES = ("docs/",)

# Whole test files and folders. A Rust `#[cfg(test)] mod` inside a product
# file is split out by line range below.
TEST_PATH_PATTERNS = (
    re.compile(r"^crates/[^/]+/tests/"),
    re.compile(r"^plugins/meet/Tests/"),
    re.compile(r"\.test\.py$"),
    re.compile(r"^crates/brain-seal/fuzz/"),
    re.compile(r"^crates/brain-seal/vector-tools/"),
)

THRESHOLD = 15


def package_of(path):
    """Map a file to its package: a crate, a plugin, an app, or scripts."""
    parts = path.split("/")
    if parts[0] in ("crates", "plugins") and len(parts) > 2:
        return "/".join(parts[:2])
    if parts[0] in ("mcpb", "pkg", "plugin", "plugin-agy", "scripts"):
        return parts[0]
    return "(root)"


def excluded(path):
    name = path.rsplit("/", 1)[-1]
    return (
        path.startswith(EXCLUDED_PREFIXES)
        or any(part in path for part in EXCLUDED_PATH_PARTS)
        or any(part in name for part in EXCLUDED_NAME_PARTS)
        or path.endswith(EXCLUDED_SUFFIXES)
    )


def test_file(path):
    return any(pattern.search(path) for pattern in TEST_PATH_PATTERNS)


CHAR_LITERAL = re.compile(r"'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|.)|[^\\'\n])'")
RAW_STRING = re.compile(r'b?r(#*)"')
TEST_MOD = re.compile(r"#\[cfg\(test\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{")


def blank_out(text):
    """Return text with comments, strings and char literals replaced by spaces,
    newlines kept, so braces and line numbers can be read safely."""
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j < 0 else j
            out.append(" " * (j - i))
            i = j
            continue
        if text.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif text.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            out.append(re.sub(r"[^\n]", " ", text[i:j]))
            i = j
            continue
        raw = RAW_STRING.match(text, i)
        if raw and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            end = '"' + raw.group(1)
            j = text.find(end, raw.end())
            j = n if j < 0 else j + len(end)
            out.append(re.sub(r"[^\n]", " ", text[i:j]))
            i = j
            continue
        if c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            j = min(j + 1, n)
            out.append(re.sub(r"[^\n]", " ", text[i:j]))
            i = j
            continue
        if c == "'":
            lit = CHAR_LITERAL.match(text, i)
            if lit:
                out.append(" " * (lit.end() - i))
                i = lit.end()
                continue
        out.append(c)
        i += 1
    return "".join(out)


def rust_test_ranges(text):
    """Line ranges (first, last), 1 based, of each `#[cfg(test)] mod { }`."""
    clean = blank_out(text)
    ranges = []
    for match in TEST_MOD.finditer(clean):
        depth, j = 1, match.end()
        while j < len(clean) and depth:
            if clean[j] == "{":
                depth += 1
            elif clean[j] == "}":
                depth -= 1
            j += 1
        first = clean.count("\n", 0, match.start()) + 1
        last = clean.count("\n", 0, j) + 1
        ranges.append((first, last))
    return ranges


def percentile(values, share):
    """Nearest rank percentile."""
    ordered = sorted(values)
    rank = max(1, -(-len(ordered) * share // 100))
    return ordered[int(rank) - 1]


def row(name, values):
    count = len(values)
    above = sum(1 for v in values if v > THRESHOLD)
    median = statistics.median(values)
    median = int(median) if median == int(median) else median
    return (
        f"| {name} | {count} | {100 * above / count:.1f}% | {above} "
        f"| {median} | {percentile(values, 95)} |"
    )


def main(root):
    files = subprocess.run(
        ["git", "-C", root, "ls-files", "-z"],
        check=True, capture_output=True, text=True,
    ).stdout.split("\0")
    files = sorted(f for f in files if f.endswith(EXTENSIONS) and not excluded(f))

    by_package = {}
    for path in files:
        if test_file(path):
            continue
        with open(f"{root}/{path}", encoding="utf-8") as handle:
            text = handle.read()
        ranges = rust_test_ranges(text) if path.endswith(".rs") else []
        for fn in lizard.analyze_file.analyze_source_code(path, text).function_list:
            if any(first <= fn.start_line <= last for first, last in ranges):
                continue
            by_package.setdefault(package_of(path), []).append(fn.cyclomatic_complexity)

    print("| Package | Functions | Share above 15 | Above 15 | Median CCN | 95th percentile CCN |")
    print("|---|--:|--:|--:|--:|--:|")
    for name in sorted(by_package):
        print(row(f"`{name}`", by_package[name]))
    print(row("**Whole repository**", [v for vs in by_package.values() for v in vs]))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: 2026-12-20-complexity-hotspots.py <repository root>")
    main(sys.argv[1])

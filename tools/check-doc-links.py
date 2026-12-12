#!/usr/bin/env python3
"""Checks that the relative links in the agent instructions still resolve.

AGENTS.md links to sections of CONTRIBUTING.md, docs and skills instead of
copying them, so a renamed heading or a moved file would quietly cut an agent
off from a rule. This checks every relative link, `#anchor` and CLAUDE.md
`@import` in those files against the files and headings in the checkout. It
never goes to the network: links with a scheme (https:, mailto:) are skipped.

  tools/check-doc-links.py              # the files CI checks
  tools/check-doc-links.py a.md b.md    # other Markdown files
  tools/check-doc-links.py --self-test  # the script's own tests

Runs on the Python 3.9 that macOS ships.
"""

import re
import sys
import unicodedata
from pathlib import Path
from typing import Dict, Iterator, List, Optional, Set, Tuple

ROOT = Path(__file__).resolve().parent.parent

# The files agents read for their rules, as globs from the repository root.
CHECKED = [
    "AGENTS.md",
    "*/AGENTS.md",
    "CLAUDE.md",
    "*/CLAUDE.md",
    "CONTRIBUTING.md",
    "docs/agents/*.md",
]

FENCE = re.compile(r"^\s{0,3}(`{3,}|~{3,})")
HEADING = re.compile(r"^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$")
# [text](target "title"); the text may hold `code` or an image.
INLINE_LINK = re.compile(r"!?\[(?:[^\[\]]|\[[^\[\]]*\])*\]\(\s*<?([^)\s>]*)>?(?:\s+\"[^\"]*\")?\s*\)")
REFERENCE_DEF = re.compile(r"^\s{0,3}\[[^\]]+\]:\s*<?(\S+?)>?(?:\s+.*)?$")
# CLAUDE.md pulls a file in with `@path` at the start of a line.
CLAUDE_IMPORT = re.compile(r"^@(\S+)\s*$")
HTML_ANCHOR = re.compile(r"<a\s+[^>]*(?:id|name)=[\"']([^\"']+)[\"']", re.I)
INLINE_CODE = re.compile(r"(`+).+?\1")
SCHEME = re.compile(r"^[a-zA-Z][a-zA-Z0-9+.-]*:")


def slug(heading: str) -> str:
    """The anchor GitHub gives a heading."""
    text = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", heading)  # links keep their text
    text = re.sub(r"<[^>]+>", "", text)  # inline HTML
    text = text.replace("`", "").replace("*", "").replace("~", "")
    text = re.sub(r"(?<!\w)_|_(?!\w)", "", text)  # _emphasis_, not snake_case
    text = text.strip().lower()
    kept = []
    for char in text:
        if char in " -_" or unicodedata.category(char)[0] in "LNM":
            kept.append(char)
    return "".join(kept).replace(" ", "-")


def prose_lines(text: str) -> Iterator[Tuple[int, str]]:
    """Each line outside code fences, with its line number."""
    fence: Optional[str] = None
    for number, line in enumerate(text.splitlines(), 1):
        match = FENCE.match(line)
        if fence:
            if match and match.group(1)[0] == fence[0] and len(match.group(1)) >= len(fence):
                fence = None
            continue
        if match:
            fence = match.group(1)
            continue
        yield number, line


def anchors(text: str) -> Set[str]:
    """Every anchor a Markdown file has: its headings' and explicit ones."""
    found: Set[str] = set()
    seen: Dict[str, int] = {}
    for _, line in prose_lines(text):
        found.update(HTML_ANCHOR.findall(line))
        match = HEADING.match(line)
        if not match:
            continue
        base = slug(match.group(2))
        count = seen.get(base, 0)
        seen[base] = count + 1
        found.add(base if count == 0 else f"{base}-{count}")
    return found


def links(path: Path, text: str) -> Iterator[Tuple[int, str]]:
    """Each link target in a file outside code, with its line number."""
    for number, line in prose_lines(text):
        if path.name == "CLAUDE.md":
            match = CLAUDE_IMPORT.match(line)
            if match:
                yield number, match.group(1)
                continue
        match = REFERENCE_DEF.match(line)
        if match:
            yield number, match.group(1)
            continue
        for match in INLINE_LINK.finditer(INLINE_CODE.sub("", line)):
            yield number, match.group(1)


class Checker:
    def __init__(self, root: Path):
        self.root = root
        self.cache: Dict[Path, Set[str]] = {}

    def anchors_of(self, path: Path) -> Set[str]:
        if path not in self.cache:
            self.cache[path] = anchors(path.read_text(encoding="utf-8"))
        return self.cache[path]

    def problem(self, source: Path, target: str) -> Optional[str]:
        """Why a link from `source` does not resolve, or None when it does."""
        if not target or SCHEME.match(target) or target.startswith("//"):
            return None
        target, _, anchor = target.partition("#")
        target = target.split("?", 1)[0]
        if target:
            # A leading / is the repository root, as on GitHub.
            base = self.root if target.startswith("/") else source.parent
            path = (base / target.lstrip("/")).resolve()
            try:
                path.relative_to(self.root)
            except ValueError:
                return "points outside the repository"
            if not path.exists():
                return "no such file"
        else:
            path = source
        if not anchor or path.is_dir() or path.suffix.lower() != ".md":
            return None
        if anchor.lower() not in self.anchors_of(path):
            return f"no heading with the anchor #{anchor} in {path.relative_to(self.root)}"
        return None

    def check(self, path: Path) -> List[str]:
        text = path.read_text(encoding="utf-8")
        shown = path.relative_to(self.root)
        return [
            f"{shown}:{number}: {target}: {why}"
            for number, target in links(path, text)
            for why in [self.problem(path, target)]
            if why
        ]


def checked_files(root: Path) -> List[Path]:
    files = {path for pattern in CHECKED for path in root.glob(pattern)}
    return sorted(path for path in files if "node_modules" not in path.parts)


def expect(ok: bool, message: str) -> None:
    # Not `assert`: the self-test must still check under `python -O`.
    if not ok:
        raise SystemExit(f"self-test failed: {message}")


def self_test() -> None:
    import tempfile

    expect(slug("Stacked pull requests") == "stacked-pull-requests", "Stacked pull requests")
    expect(slug("The `ios/` app") == "the-ios-app", "The `ios/` app")
    expect(slug("Words in the interface") == "words-in-the-interface", "Words in the interface")
    expect(slug("What's new? (v1.2)") == "whats-new-v12", "What's new? (v1.2)")
    expect(slug("[Checks](#checks) & more") == "checks--more", "[Checks](#checks) & more")
    expect(slug("snake_case and _emphasis_") == "snake_case-and-emphasis", "snake_case and _emphasis_")

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        (root / "docs").mkdir()
        (root / "docs" / "guide.md").write_text("# Guide\n\n## Setup\n\n## Setup\n\n<a id=\"pinned\"></a>\n")
        (root / "AGENTS.md").write_text(
            "\n".join(
                [
                    "# Rules",
                    "[ok](docs/guide.md#setup) [ok](docs/guide.md#setup-1) [ok](docs/guide.md#pinned)",
                    "[ok](#rules) [ok](docs) [ok](https://example.com/missing) [ok](mailto:a@b.c)",
                    "`[code](missing.md)` is skipped",
                    "```",
                    "[fenced](missing.md)",
                    "```",
                    "[gone](docs/old.md)",
                    "[renamed](docs/guide.md#install)",
                    "[self](#nope)",
                    "[away](../outside.md)",
                    "[ref]: docs/missing.md",
                ]
            )
        )
        (root / "CLAUDE.md").write_text("@AGENTS.md\n@MISSING.md\n")
        checker = Checker(root)
        problems = checker.check(root / "AGENTS.md") + checker.check(root / "CLAUDE.md")
        expected = [
            "AGENTS.md:8: docs/old.md: no such file",
            "AGENTS.md:9: docs/guide.md#install: no heading with the anchor #install in docs/guide.md",
            "AGENTS.md:10: #nope: no heading with the anchor #nope in AGENTS.md",
            "AGENTS.md:11: ../outside.md: points outside the repository",
            "AGENTS.md:12: docs/missing.md: no such file",
            "CLAUDE.md:2: MISSING.md: no such file",
        ]
        expect(problems == expected, "\n".join(problems))
    print("self-test passed")


def main(args: List[str]) -> int:
    if args == ["--self-test"]:
        self_test()
        return 0
    files = [Path(arg).resolve() for arg in args] if args else checked_files(ROOT)
    checker = Checker(ROOT)
    problems = [problem for path in files for problem in checker.check(path)]
    for problem in problems:
        print(problem)
    if problems:
        print(f"\n{len(problems)} broken link(s). Fix the link, or the heading or path it points to.")
        return 1
    print(f"Every relative link in {len(files)} file(s) resolves.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

"""Writes the license texts of all third-party code in the released binaries.

Usage: generate.py --zig DIR OUT

DIR is the directory of the zig that links the static Linux binaries: its musl,
libc++ and compiler runtime are part of them. The crates come from the
dependency tree of each released target. A component without a license text
stops the run, because a release must not leave one out.
"""

import argparse
import json
import re
import subprocess
import sys
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TARGETS = (
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
)
LICENSE_NAME = re.compile(r"(licen[sc]e|copying|copyright|notice|unlicense)", re.IGNORECASE)
SOURCE_SUFFIXES = {".rs", ".c", ".h", ".py", ".go", ".pl", ".html"}
ZIG_PARTS = (
    ("musl", "lib/libc/musl/COPYRIGHT"),
    ("libc++", "lib/libcxx/LICENSE.TXT"),
    ("libc++abi", "lib/libcxxabi/LICENSE.TXT"),
    ("libunwind", "lib/libunwind/LICENSE.TXT"),
    ("zig compiler runtime", "LICENSE"),
)

Component = tuple[str, list[str]]


class MissingLicense(Exception):
    """A component has no license text."""


def output_of(*command: str) -> str:
    return subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True).stdout


def released_crates() -> set[tuple[str, str]]:
    """The name and version of each crate that a released binary contains."""
    crates: set[tuple[str, str]] = set()
    for target in TARGETS:
        tree = output_of(
            *("cargo", "tree", "--locked", "-p", "openrunner", "-e", "normal"),
            *("--prefix", "none", "--no-dedupe", "--target", target),
        )
        for line in tree.splitlines():
            if line:
                name, version = line.split()[:2]
                crates.add((name, version.removeprefix("v")))
    return crates


def texts_in(directory: Path) -> list[str]:
    """The texts of the license files below `directory`, each one once."""
    files = sorted(
        path
        for path in directory.rglob("*")
        if LICENSE_NAME.match(path.name) and path.suffix not in SOURCE_SUFFIXES and path.is_file()
    )
    texts = (path.read_text(encoding="utf-8", errors="replace").strip() for path in files)
    return list(dict.fromkeys(text for text in texts if text))


def crate_components() -> list[Component]:
    released = released_crates()
    metadata = json.loads(output_of("cargo", "metadata", "--locked", "--format-version", "1"))
    return [
        (f"{package['name']} {package['version']}", texts_in(Path(package["manifest_path"]).parent))
        for package in metadata["packages"]
        # A crate without a source is one of this repository.
        if package["source"] and (package["name"], package["version"]) in released
    ]


class PageText(HTMLParser):
    """The text of an HTML page."""

    def __init__(self) -> None:
        super().__init__()
        self.parts: list[str] = []

    def handle_data(self, data: str) -> None:
        self.parts.append(data)


def rust_component() -> Component:
    documents = Path(output_of("rustc", "--print", "sysroot").strip()) / "share/doc/rust"
    page = PageText()
    page.feed((documents / "COPYRIGHT-library.html").read_text(encoding="utf-8"))
    version = output_of("rustc", "--version").split()[1]
    text = re.sub(r"\n\s*\n+", "\n\n", "".join(page.parts)).strip()
    return (f"Rust standard library {version}", [text] if text else [])


def zig_components(zig: Path) -> list[Component]:
    return [(f"{name} (from zig)", [(zig / path).read_text(encoding="utf-8").strip()]) for name, path in ZIG_PARTS]


def icu_component() -> Component:
    text = (ROOT / "crates/openrunner-icu/LICENSE-ICU").read_text(encoding="utf-8")
    return ("ICU4C", [text.strip()])


def font_component() -> Component:
    """The font of the web interface, which is part of the program."""
    text = (ROOT / "crates/openrunner/LICENSE-GEIST").read_text(encoding="utf-8")
    return ("Geist (font)", [text.strip()])


def document(components: list[Component]) -> str:
    """The file with each component and its texts.

    Raises `MissingLicense` when a component has none.
    """
    missing = sorted(name for name, texts in components if not any(texts))
    if missing:
        raise MissingLicense(", ".join(missing))
    line = "=" * 80
    parts = ["The OpenRunner binaries contain the third-party software below.\n"]
    for name, texts in sorted(components):
        parts.append(f"{line}\n{name}\n{line}\n")
        parts.extend(f"{text}\n" for text in texts)
    return "\n".join(parts)


def main() -> int:
    parser = argparse.ArgumentParser(description="Writes the third-party license texts.")
    parser.add_argument("--zig", type=Path, required=True, help="the directory of zig")
    parser.add_argument("out", type=Path, help="the file to write")
    arguments = parser.parse_args()
    components = [
        *crate_components(),
        *zig_components(arguments.zig),
        rust_component(),
        icu_component(),
        font_component(),
    ]
    try:
        text = document(components)
    except MissingLicense as error:
        print(f"error: no license text for: {error}", file=sys.stderr)
        return 1
    arguments.out.parent.mkdir(parents=True, exist_ok=True)
    arguments.out.write_text(text, encoding="utf-8")
    print(f"{arguments.out}: {len(components)} components")
    return 0


if __name__ == "__main__":
    sys.exit(main())

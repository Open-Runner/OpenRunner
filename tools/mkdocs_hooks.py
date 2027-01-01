"""MkDocs hooks: links of docs/protocol*.md, shared files, search indexes."""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import TYPE_CHECKING

from mkdocs.plugins import event_priority
from mkdocs.structure.files import File

if TYPE_CHECKING:
    from mkdocs.config.defaults import MkDocsConfig
    from mkdocs.structure.files import Files
    from mkdocs.structure.pages import Page

ROOT = Path(__file__).resolve().parent.parent
# The site shows the font and the logo of the web interface. The license of
# the font asks for its text beside the font.
SHARED_FILES = {
    "assets/geist.woff2": "crates/openrunner/web/geist.woff2",
    "assets/LICENSE-GEIST.txt": "crates/openrunner/LICENSE-GEIST",
    "assets/logo.svg": "crates/openrunner/web/favicon.svg",
}

REPO_BASE = "https://github.com/Open-Runner/OpenRunner"
TURKISH = "tr/"
CELL_RE = re.compile(r"<td.*?</td>", re.DOTALL)
CODE_RE = re.compile(r"<code>([^<]*)</code>")
# After an underscore, and after a slash or a backslash inside a path.
BREAK_RE = re.compile(r"_|(?<=\w)[/\\](?=\w)")
BASE_RE = re.compile(r'("base": ?"[^"]*)"')
PARENT_LINK_RE = re.compile(r"\]\(\.\./((?:tests|tools)/[^)]+)\)")


def on_files(files: Files, *, config: MkDocsConfig) -> Files:
    """Add the files that the site shares with the web interface."""
    for uri, source in SHARED_FILES.items():
        files.append(File.generated(config, uri, abs_src_path=str(ROOT / source)))
    return files


def _rewrite_repo_link(match: re.Match[str]) -> str:
    rel_path = match.group(1)
    kind = "tree" if rel_path.endswith("/") else "blob"
    return f"]({REPO_BASE}/{kind}/main/{rel_path})"


def on_page_markdown(
    markdown: str,
    *,
    page: object,
    config: object,
    files: object,
) -> str:
    """Rewrite out-of-docs links when building the static site."""
    _ = (config, files)
    file_obj = getattr(page, "file", None)
    src_uri = getattr(file_obj, "src_uri", None)
    if src_uri not in {"protocol.md", "protocol.tr.md"}:
        return markdown

    updated = PARENT_LINK_RE.sub(_rewrite_repo_link, markdown)
    if src_uri == "protocol.md":
        return updated.replace("](protocol.tr.md)", "](../tr/protocol/)")
    return updated.replace("](protocol.md)", "](../../protocol/)")


def on_post_page(output: str, *, page: Page, config: MkDocsConfig) -> str:
    """Let long names in tables wrap, and lead the search to its language."""
    _ = config
    output = CELL_RE.sub(_wrap_names, output)
    if not page.file.src_uri.endswith(".tr.md"):
        return output
    return BASE_RE.sub(r'\g<1>/tr/"', output, count=1)


def _wrap_names(cell: re.Match[str]) -> str:
    """Allow a line break in the names and paths of a table cell."""
    return CODE_RE.sub(
        lambda code: f"<code>{BREAK_RE.sub(r'\g<0><wbr>', code[1])}</code>",
        cell[0],
    )


@event_priority(-100)
def on_post_build(*, config: MkDocsConfig) -> None:
    """Give each language a search index of its own pages."""
    site = Path(config.site_dir)
    source = site / "search" / "search_index.json"
    if not source.is_file():
        return
    index = json.loads(source.read_text(encoding="utf-8"))
    turkish = [doc for doc in index["docs"] if doc["location"].startswith(TURKISH)]
    if not turkish:
        return
    english = [doc for doc in index["docs"] if doc not in turkish]
    for doc in turkish:
        doc["location"] = doc["location"].removeprefix(TURKISH)
    _write_index(source, index, english, "en")
    _write_index(site / TURKISH / "search" / source.name, index, turkish, "tr")


def _write_index(
    path: Path,
    index: dict[str, object],
    docs: list[dict[str, object]],
    language: str,
) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    settings = index["config"]
    assert isinstance(settings, dict)
    content = {"config": settings | {"lang": [language]}, "docs": docs}
    path.write_text(json.dumps(content, ensure_ascii=False), encoding="utf-8")

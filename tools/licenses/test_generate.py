"""A release ships the license text of every component, or it stops."""

import tempfile
import unittest
from pathlib import Path

import generate


class DocumentTest(unittest.TestCase):
    def test_a_component_without_a_text_stops_the_run_and_is_named(self) -> None:
        components = [("good 1.0.0", ["MIT text"]), ("bare 2.0.0", []), ("blank 3.0.0", [""])]
        with self.assertRaisesRegex(generate.MissingLicense, r"^bare 2\.0\.0, blank 3\.0\.0$"):
            generate.document(components)

    def test_each_component_is_named_with_all_its_texts(self) -> None:
        text = generate.document([("b 2.0.0", ["MIT text", "NOTICE text"]), ("a 1.0.0", ["ISC"])])
        places = [text.index(part) for part in ("a 1.0.0", "ISC", "b 2.0.0", "MIT", "NOTICE")]
        self.assertEqual(places, sorted(places))


class TextsTest(unittest.TestCase):
    def test_license_and_notice_files_are_found_also_in_vendored_code(self) -> None:
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / "vendored").mkdir()
            (root / "LICENSE-MIT").write_text("mit\n", encoding="utf-8")
            (root / "NOTICE").write_text("notice\n", encoding="utf-8")
            (root / "vendored/COPYING").write_text("vendored\n", encoding="utf-8")
            (root / "vendored/LICENSE").write_text("mit\n", encoding="utf-8")
            (root / "license.rs").write_text("fn main() {}\n", encoding="utf-8")
            (root / "README.md").write_text("license: MIT\n", encoding="utf-8")
            self.assertEqual(generate.texts_in(root), ["mit", "notice", "vendored"])


if __name__ == "__main__":
    unittest.main()

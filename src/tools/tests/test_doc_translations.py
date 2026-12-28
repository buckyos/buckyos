import contextlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest


SCRIPT = Path(__file__).parents[1] / "doc_translations.py"
spec = importlib.util.spec_from_file_location("doc_translations_tests", SCRIPT)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class DocTranslationsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.repository = Path(temporary.name)
        original = module.REPOSITORY
        module.REPOSITORY = self.repository
        self.addCleanup(setattr, module, "REPOSITORY", original)
        self.write("doc/zh_CN/a.md", "# 甲\n")
        self.write("doc/zh_CN/b.md", "# 乙\n")
        self.write("doc/zh_CN/README.md", "[甲](a.md)\n")

    def write(self, relative, text):
        path = self.repository / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def translate(self, relative, text):
        source = self.repository / "doc/zh_CN" / relative
        self.write(f"doc/{relative}", module.header_for(source) + "\n" + text)

    def report(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = module.check(strict=True)
        return code, out.getvalue()

    def test_header_names_the_source_and_its_blob(self):
        header = module.header_for(self.repository / "doc/zh_CN/a.md")
        self.assertRegex(header, r"^<!-- source: doc/zh_CN/a\.md blob: [0-9a-f]{40} -->$")

    def test_current_stale_missing_and_orphaned(self):
        self.translate("a.md", "# A\n")
        self.translate("README.md", "[A](a.md)\n")
        self.write("doc/old.md", "<!-- source: doc/zh_CN/old.md blob: " + "0" * 40 + " -->\n# Old\n")
        code, out = self.report()
        self.assertEqual(code, 1)
        self.assertIn("doc/ en: 2 current, 0 stale, 1 missing, 0 without source line, 1 orphaned", out)
        self.assertIn("missing: b.md", out)
        self.assertIn("orphaned: old.md", out)

        self.write("doc/zh_CN/a.md", "# 甲（改）\n")
        _, out = self.report()
        self.assertIn("stale: a.md", out)

    def test_language_directories_are_not_english_articles(self):
        self.write("doc/fr/a.md", "# A\n")
        _, out = self.report()
        self.assertIn("doc/ en: 0 current, 0 stale, 3 missing", out)
        self.assertIn("doc/ fr: 0 current, 0 stale, 2 missing, 1 without source line", out)

    def test_directory_page_links_follow_what_is_translated(self):
        self.translate("a.md", "# A\n")
        self.translate("README.md", "[A](zh_CN/a.md) Chinese only\n[B](b.md)\n")
        _, out = self.report()
        self.assertIn("links a.md to the Chinese original, but a translation exists", out)
        self.assertIn("links doc/b.md, which does not exist", out)

    def test_language_switch_to_the_chinese_index_is_not_a_problem(self):
        self.translate("a.md", "# A\n")
        self.translate("README.md", "[简体中文](zh_CN/README.md)\n[A](a.md)\n")
        _, out = self.report()
        self.assertNotIn("directory page", out)


if __name__ == "__main__":
    unittest.main()

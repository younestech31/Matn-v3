#!/usr/bin/env python3
"""Tests for convert_template.py: synthetic packages, no real template needed.

Run: python3 -m unittest tools.matn.test_convert_template (from the repo root)
or:  python3 tools/matn/test_convert_template.py
"""

import io
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import convert_template as ct

NS = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'


def doc_xml(inner: str) -> bytes:
    return f"<w:document {NS}><w:body>{inner}</w:body></w:document>".encode()


def hdr_xml(inner: str) -> bytes:
    return f"<w:hdr {NS}>{inner}</w:hdr>".encode()


def ftr_xml(inner: str) -> bytes:
    return f"<w:ftr {NS}>{inner}</w:ftr>".encode()


def para(runs: list[str]) -> str:
    rs = "".join(f"<w:r><w:t>{r}</w:t></w:r>" for r in runs)
    return f"<w:p>{rs}</w:p>"


def make_docx(parts: dict[str, bytes]) -> io.BytesIO:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("[Content_Types].xml", "<Types/>")
        for name, data in parts.items():
            z.writestr(name, data)
    buf.seek(0)
    return buf


class ConvertTemplateTests(unittest.TestCase):
    def run_convert(self, parts):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        src = root / "in.docx"
        src.write_bytes(make_docx(parts).getvalue())
        out = root / "out.docx"
        manifest = root / "manifest.json"
        rc = ct.main([str(src), str(out), str(manifest), "--key", "test"])
        self.assertEqual(rc, 0)
        with zipfile.ZipFile(out) as z:
            converted = {n: z.read(n) for n in z.namelist()}
        return converted, json.loads(manifest.read_text())

    def test_document_and_header_tokens_convert_together(self):
        parts = {
            "word/document.xml": doc_xml(para(["المبلغ: ", "${amount|letters}"])),
            # Token split across two runs in the header.
            "word/header1.xml": hdr_xml(para(["مكتب ", "${office", "_name}"])),
            "word/footer1.xml": ftr_xml(para(["${office_name}"])),
        }
        converted, manifest = self.run_convert(parts)
        for part in ("word/document.xml", "word/header1.xml", "word/footer1.xml"):
            xml = converted[part].decode()
            self.assertIn("showingPlcHdr", xml, part)
            self.assertNotIn("${", xml.replace("${amount", "").replace("${office_name}", ""), part)
        by_tag = {v["tag"]: v for v in manifest["variables"]}
        self.assertEqual(by_tag["amount"]["kind"], "amount")
        self.assertEqual(by_tag["office_name"]["occurrences"], 2, "header + footer occurrences merge")
        parts_seen = {t["part"] for t in manifest["tokenInventory"]}
        self.assertEqual(parts_seen, {"word/document.xml", "word/header1.xml", "word/footer1.xml"})

    def test_footnote_and_endnote_tokens_convert(self):
        fn_xml = f'<w:footnotes {NS}><w:footnote w:id="1">{para(["هامش: ", "${footnote_var}"])}</w:footnote></w:footnotes>'.encode()
        en_xml = f'<w:endnotes {NS}><w:endnote w:id="1">{para(["${footnote_var}"])}</w:endnote></w:endnotes>'.encode()
        parts = {
            "word/document.xml": doc_xml(para(["${clause}"])),
            "word/footnotes.xml": fn_xml,
            "word/endnotes.xml": en_xml,
        }
        converted, manifest = self.run_convert(parts)
        for part in ("word/footnotes.xml", "word/endnotes.xml"):
            xml = converted[part].decode()
            self.assertIn("showingPlcHdr", xml, part)
            self.assertNotIn("${", xml.replace("${footnote_var}", ""), part)
        by_tag = {v["tag"]: v for v in manifest["variables"]}
        self.assertEqual(by_tag["footnote_var"]["occurrences"], 2, "footnote + endnote occurrences merge")
        parts_seen = {t["part"] for t in manifest["tokenInventory"]}
        self.assertIn("word/footnotes.xml", parts_seen)
        self.assertIn("word/endnotes.xml", parts_seen)

    def test_other_parts_preserved_byte_for_byte(self):
        comments = b"<w:comments><w:comment><w:p><w:r><w:t>${not_converted}</w:t></w:r></w:p></w:comment></w:comments>"
        parts = {
            "word/document.xml": doc_xml(para(["${clause}"])),
            "word/comments.xml": comments,
            "word/styles.xml": b"<w:styles/>",
        }
        converted, _ = self.run_convert(parts)
        self.assertEqual(converted["word/comments.xml"], comments)
        self.assertEqual(converted["word/styles.xml"], b"<w:styles/>")

    def test_conflicting_kinds_across_parts_abort(self):
        parts = {
            "word/document.xml": doc_xml(para(["${amount|letters}"])),
            "word/header1.xml": hdr_xml(para(["${amount}"])),
        }
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        src = root / "in.docx"
        src.write_bytes(make_docx(parts).getvalue())
        with self.assertRaises(ct.ConversionError) as cm:
            ct.main([str(src), str(root / "o.docx"), str(root / "m.json")])
        self.assertIn("conflicting kinds", str(cm.exception))

    def test_legacy_syntax_in_header_aborts(self):
        parts = {
            "word/document.xml": doc_xml(para(["${clause}"])),
            "word/header1.xml": hdr_xml(para(["{$clause}"])),
        }
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        src = root / "in.docx"
        src.write_bytes(make_docx(parts).getvalue())
        with self.assertRaises(ct.ConversionError):
            ct.main([str(src), str(root / "o.docx"), str(root / "m.json")])

    def test_block_marker_in_header_aborts(self):
        parts = {
            "word/document.xml": doc_xml(para(["${clause}"])),
            "word/header1.xml": hdr_xml(para(["${block}"])),
        }
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        src = root / "in.docx"
        src.write_bytes(make_docx(parts).getvalue())
        with self.assertRaises(ct.ConversionError):
            ct.main([str(src), str(root / "o.docx"), str(root / "m.json")])


if __name__ == "__main__":
    unittest.main()

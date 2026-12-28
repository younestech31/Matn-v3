#!/usr/bin/env python3
"""Build the YOU-206 Microsoft Word acceptance package.

Produces, next to this script's docs folder:
  - acte-approved.docx   : the converted acte template filled with acceptance
                           values, frozen (readOnly protection + locked
                           controls), carrying the matn.* custom properties.
  - acte-office.sqlite3  : a synthetic office sidecar whose approval row
                           fingerprints the exact docx bytes above.

The matn.* properties mirror what the real approval path writes (approve_finish
in crates/engine/src/cmd/matn.rs). They duplicate office-ledger data for now;
single ownership of identity/revision/approval/state is YOU-210. If the
approval output changes there, mirror it here so the synthetic package stays
faithful to production documents.

The docx is built by surgical edits of assets/templates/matn/acte.docx (the
same approach as tools/matn/convert_template.py): filled text controls, the
year tafqit field with its cached Arabic wording, documentProtection, control
locks, and docProps/custom.xml. It is a stand-in for a WordCraft-produced
approved file; the checklist documents the native WordCraft path as fallback.

Always use the pair this script just generated together: Word resaves change
the bytes (and therefore the fingerprint), by design.
"""
import hashlib
import re
import sqlite3
import sys
import zipfile
from pathlib import Path
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parents[2]
TEMPLATE = ROOT / "assets/templates/matn/acte.docx"
OUT_DIR = ROOT / "docs/word-acceptance"
OUT_DOCX = OUT_DIR / "acte-approved.docx"
OUT_DB = OUT_DIR / "acte-office.sqlite3"

APPROVED_AT = "2026-12-27T00:00:00Z"
CONTRACT_REF = "ACC-206-1"
SIGNER = "الأستاذ محمد بن يوسف"
ATTESTATION = "ATT-2026-0001"

FILLS = {
    "office_name": "الأستاذ محمد بن يوسف",
    "office_addr": "حي الاستقلال، الجزائر العاصمة",
    "type_acte": "عقد بيع عقار",
    "num_acte": "2026/0123",
    "date_acte": "2026/03/04",
    "jourmois2lettre_acte": "الرابع مارس (2026/03/04)",
    "tasjil_acte": "مسجل بالأستاذ محمد بن يوسف تحت رقم 2026/045",
    "titre": "البند الأول: التعريف بالأطراف",
    "clause": "حضر أمامنا الطرفان المذكوران أعلاه، وصرحا بقبول مضمون هذا العقد.",
}
YEAR_TAG = "anne2lettre_acte"
YEAR_INSTR = "=2026 \\* MatnYear"
YEAR_WORDS = "ألفان وستة وعشرون (2026)"

PROPS = [
    ("matn.state", "approved"),
    ("matn.revision", "1"),
    ("matn.contract_id", CONTRACT_REF),
    ("matn.approval_id", ATTESTATION),
    ("matn.signer", SIGNER),
    ("matn.approved_at", APPROVED_AT),
]

def one(text, needle, label):
    assert text.count(needle) == 1, f"{label}: expected 1 occurrence of {needle!r}, found {text.count(needle)}"
    return text


def sdt_spans(xml):
    """Every <w:sdt>...</w:sdt> span with its tag (depth-aware: the clause
    control is nested inside the clauses block)."""
    stack, spans = [], []
    for m in re.finditer(r"<w:sdt>|</w:sdt>", xml):
        if m.group(0) == "<w:sdt>":
            stack.append(m.start())
        else:
            start = stack.pop()
            block = xml[start:m.end()]
            tm = re.search(r'<w:tag\s+w:val="([^"]+)"\s*/>', block)
            spans.append((start, m.end(), tm.group(1) if tm else ""))
    assert not stack, "unbalanced w:sdt elements"
    return spans


def freeze_controls(xml):
    """Fill every variable control, drop its placeholder flag, lock it; the
    year control receives the native tafqit field with cached wording."""
    spans = sdt_spans(xml)
    assert len(spans) == 11, f"expected 11 sdt blocks (10 variables + clauses block), found {len(spans)}"
    tags = [t for _, _, t in spans]
    for expected in list(FILLS) + [YEAR_TAG, "block"]:
        assert tags.count(expected) == 1, f"tag {expected}: found {tags.count(expected)}"
    for start, end, tag in sorted(spans, reverse=True):
        if tag not in FILLS and tag != YEAR_TAG:
            continue
        block = xml[start:end]
        plc = re.findall(r"<w:showingPlcHdr\s*/>", block)
        assert len(plc) == 1, f"{tag}: showingPlcHdr found {len(plc)}"
        block = block.replace(plc[0], "", 1)
        text_els = re.findall(r"<w:text\s*/>", block)
        assert len(text_els) == 1, f"{tag}: <w:text/> anchor found {len(text_els)}"
        block = block.replace(text_els[0], '<w:lock w:val="sdtContentLocked"/>' + text_els[0], 1)
        if tag == YEAR_TAG:
            block = fill_year_field(block)
        else:
            needle = f"<w:t>${{{tag}}}</w:t>"
            one(block, needle, f"{tag} placeholder text")
            block = block.replace(needle, f"<w:t>{escape(FILLS[tag])}</w:t>", 1)
        xml = xml[:start] + block + xml[end:]
    return xml


def fill_year_field(block):
    m = re.search(r"(<w:sdtContent>)(.*?)(</w:sdtContent>)", block, re.DOTALL)
    assert m, "year control: no sdtContent"
    rpr_m = re.search(r"<w:rPr>.*?</w:rPr>", m.group(2), re.DOTALL)
    assert rpr_m, "year control: no run properties to reuse"
    rpr = rpr_m.group(0)
    fld = (
        f"<w:r>{rpr}<w:fldChar w:fldCharType=\"begin\"/></w:r>"
        f"<w:r><w:instrText xml:space=\"preserve\"> {escape(YEAR_INSTR)} </w:instrText></w:r>"
        f"<w:r>{rpr}<w:fldChar w:fldCharType=\"separate\"/></w:r>"
        f"<w:r>{rpr}<w:t>{escape(YEAR_WORDS)}</w:t></w:r>"
        f"<w:r>{rpr}<w:fldChar w:fldCharType=\"end\"/></w:r>"
    )
    return block[:m.start()] + m.group(1) + fld + m.group(3) + block[m.end():]


def protect_settings(xml):
    assert "documentProtection" not in xml, "template already carries documentProtection"
    m = re.search(r"<w:proofState[^>]*/>", xml)
    assert m, "settings: no proofState anchor"
    return xml[:m.end()] + '<w:documentProtection w:edit="readOnly" w:enforcement="1"/>' + xml[m.end():]


def custom_xml():
    props = "".join(
        f'<property fmtid="{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}" pid="{i + 2}" name="{escape(name, {chr(34): "&quot;"})}">'
        f"<vt:lpwstr>{escape(value)}</vt:lpwstr></property>"
        for i, (name, value) in enumerate(PROPS)
    )
    return (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" '
        'xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">'
        + props
        + "</Properties>"
    )


def patch_content_types(xml):
    assert "/docProps/custom.xml" not in xml
    override = (
        '<Override PartName="/docProps/custom.xml" '
        'ContentType="application/vnd.openxmlformats-officedocument.custom-properties+xml"/>'
    )
    assert xml.count("</Types>") == 1
    return xml.replace("</Types>", override + "</Types>", 1)


def patch_root_rels(xml):
    assert "custom-properties" not in xml, "template already declares custom properties"
    assert 'Id="rId4"' not in xml
    rel = (
        '<Relationship Id="rId4" '
        'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/custom-properties" '
        'Target="docProps/custom.xml"/>'
    )
    assert xml.count("</Relationships>") == 1
    return xml.replace("</Relationships>", rel + "</Relationships>", 1)


def build_docx():
    zin = zipfile.ZipFile(TEMPLATE)
    parts = {info.filename: zin.read(info.filename) for info in zin.infolist()}
    infos = {info.filename: info for info in zin.infolist()}
    zin.close()

    doc = parts["word/document.xml"].decode("utf-8")
    parts["word/document.xml"] = freeze_controls(doc).encode("utf-8")
    parts["word/settings.xml"] = protect_settings(parts["word/settings.xml"].decode("utf-8")).encode("utf-8")
    parts["[Content_Types].xml"] = patch_content_types(parts["[Content_Types].xml"].decode("utf-8")).encode("utf-8")
    parts["_rels/.rels"] = patch_root_rels(parts["_rels/.rels"].decode("utf-8")).encode("utf-8")
    parts["docProps/custom.xml"] = custom_xml().encode("utf-8")

    anchor_info = infos["word/document.xml"]
    with zipfile.ZipFile(OUT_DOCX, "w") as zout:
        for name in infos:
            src = infos[name]
            info = zipfile.ZipInfo(name, date_time=src.date_time)
            info.compress_type = src.compress_type
            info.external_attr = src.external_attr
            info.internal_attr = src.internal_attr
            info.create_system = src.create_system
            zout.writestr(info, parts[name])
        custom = zipfile.ZipInfo("docProps/custom.xml", date_time=anchor_info.date_time)
        custom.compress_type = zipfile.ZIP_DEFLATED
        zout.writestr(custom, parts["docProps/custom.xml"])
    return hashlib.sha256(OUT_DOCX.read_bytes()).hexdigest()


SCHEMA = """
CREATE TABLE contracts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ref TEXT NOT NULL UNIQUE,
    type TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'DEPOSIT',
    value_cents INTEGER,
    registration_ref TEXT NOT NULL DEFAULT '',
    publication_ref TEXT NOT NULL DEFAULT '',
    delivery_ref TEXT NOT NULL DEFAULT '',
    archive_ref TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE parties (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    contract_id INTEGER NOT NULL REFERENCES contracts(id),
    name TEXT NOT NULL,
    role TEXT NOT NULL DEFAULT ''
);
CREATE TABLE approvals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    contract_id INTEGER NOT NULL REFERENCES contracts(id),
    revision INTEGER NOT NULL,
    number TEXT NOT NULL UNIQUE,
    sha256 TEXT NOT NULL,
    file_path TEXT NOT NULL DEFAULT '',
    signer TEXT NOT NULL DEFAULT '',
    approved_at TEXT NOT NULL,
    UNIQUE(contract_id, revision)
);
CREATE TABLE audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    contract_id INTEGER,
    event TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '',
    at TEXT NOT NULL
);
CREATE TABLE attestation_counters (
    year TEXT NOT NULL,
    revision INTEGER NOT NULL,
    next INTEGER NOT NULL,
    PRIMARY KEY(year, revision)
);
"""


def build_db(sha256):
    OUT_DB.unlink(missing_ok=True)
    conn = sqlite3.connect(OUT_DB)
    conn.executescript(SCHEMA)
    conn.execute("PRAGMA user_version = 2")
    conn.execute(
        "INSERT INTO contracts(ref, type, state, value_cents, created_at, updated_at) VALUES (?, 'acte', 'APPROVED', ?, ?, ?)",
        (CONTRACT_REF, 120000000, APPROVED_AT, APPROVED_AT),
    )
    cid = conn.execute("SELECT id FROM contracts").fetchone()[0]
    conn.executemany(
        "INSERT INTO parties(contract_id, name, role) VALUES (?, ?, ?)",
        [(cid, "أحمد بن يوسف", "طرف أول"), (cid, "فاطمة بن عمر", "طرف ثانٍ")],
    )
    conn.execute(
        "INSERT INTO approvals(contract_id, revision, number, sha256, file_path, signer, approved_at) VALUES (?, 1, ?, ?, ?, ?, ?)",
        (cid, ATTESTATION, sha256, "acte-approved.docx", SIGNER, APPROVED_AT),
    )
    # Schema v2 attestation counter, past the ATT-2026-0001 row above.
    conn.execute(
        "INSERT INTO attestation_counters(year, revision, next) VALUES (?, 1, 2)",
        (APPROVED_AT[:4],),
    )
    conn.executemany(
        "INSERT INTO audit(contract_id, event, detail, at) VALUES (?, ?, ?, ?)",
        [
            (cid, "created", f"contract {CONTRACT_REF} deposited", APPROVED_AT),
            (cid, "approved", f"{ATTESTATION} revision 1 approved by {SIGNER}", APPROVED_AT),
        ],
    )
    conn.commit()
    conn.close()


def main():
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    sha = build_docx()
    build_db(sha)
    print(f"wrote {OUT_DOCX}")
    print(f"wrote {OUT_DB}")
    print(f"sha256(acte-approved.docx) = {sha}")
    print("Use the generated pair together; regenerate after any byte change.")


if __name__ == "__main__":
    main()

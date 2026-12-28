#!/usr/bin/env python3
"""Convert one official Matn template into a WordCraft template.

The official templates (younestech31/Matn, contract-engine/assets/templates/matn/)
carry `${name}` tokens, some split across several runs, plus a `${block}` ...
`${/block}` clause loop. Conversion (docs/reverse-engineering/template-migration.md):

* every data token becomes a plain-text content control whose `w:tag` is the
  variable key, showing the token itself as its placeholder (`w:showingPlcHdr`),
  so `matn.fill` / `matn.setAmount` fill every repetition and `matn.approve`
  refuses while any one still shows its placeholder;
* `${block}` ... `${/block}` becomes one block-level Rich Text content control
  wrapping the paragraphs between the markers (the titre/clause paragraphs
  keep their own tagged controls inside it);
* the same conversion runs on every `word/header*.xml` / `word/footer*.xml`
  / `word/footnotes.xml` / `word/endnotes.xml` part, so tokens in headers,
  footers, footnotes and endnotes become controls too (the `${block}`
  wrapper exists only in the document part);
* everything else in the package is preserved byte-for-byte. A variable used
  with different kinds in different parts aborts the conversion instead of
  silently picking one. The original file is never modified.

The result is a new `.docx` plus a JSON manifest (the transformation record):
original/converted fingerprints, the per-variable table the office flow reads
(kind/case/currency/mandatory/occurrences) and the full token inventory.

Fail-safe by design: anything unhandled (token syntaxes other than the primary
`${…}`, `if:`/`each:`/`req:` conditions, tokens spanning exotic run content)
aborts the conversion with the offending location instead of producing a
half-converted template. Unresolved or leftover tokens are errors, never
silently emptied (the reference rule).

Usage:
    python3 convert_template.py ORIGINAL.docx OUT.docx MANIFEST.json \
        [--key acte] [--label "أصل العقد"] \
        [--expected-sha256 <hex>] [--reference-path outputpdf/act_templates/acte.docx]
"""

from __future__ import annotations

import argparse
import copy
import hashlib
import io
import json
import re
import sys
import zipfile
import xml.etree.ElementTree as ET

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
MC = "http://schemas.openxmlformats.org/markup-compatibility/2006"


def q(tag: str) -> str:
    return f"{{{W}}}{tag}"


# Reference token syntaxes (ce/tokens.py PATTERNS). Only the primary `${…}` is
# converted; the others are inventoried and rejected so a template using them
# is reviewed by hand instead of silently half-converted.
PRIMARY = re.compile(r"\$\{(?P<inner>[^{}\n]{1,80})\}")
LEGACY = re.compile(r"\{\$(?P<inner>[^{}\n]{1,80})\}")
BRACE = re.compile(r"(?<![\$\w])\{(?P<inner>[^{}$\n]{1,80})\}")
BRACKET = re.compile(r"\[(?P<inner>[^\[\]\n]{1,60})\]")

# Reference control tokens (ce/tokens.py CONTROL_KEYS). titre/clause become
# ordinary tagged controls inside the block; the rest have no pilot binding.
BLOCK_START = "block"
BLOCK_END = "/block"
UNSUPPORTED_CONTROLS = ("else", "/if", "/each")

# Tafqit filter -> matn.setAmount kind (reference TAFQEET_KINDS in ce/tokens.py,
# with number_* named "count" in the WordCraft command).
FILTER_KINDS = {
    "letters": "amount",
    "amount_letters": "amount",
    "amount_words_with_digits": "amount",
    "date_ar": "date",
    "date_letters": "date",
    "date_words_with_digits": "date",
    "year_letters": "year",
    "area": "area",
    "area_letters": "area",
    "area_words_with_digits": "area",
    "number_letters": "count",
    "number_words_with_digits": "count",
}
DEFAULT_CURRENCY = "دينار جزائري"  # ce/letters.py default, as in matn.setAmount

# Arabic display titles (w:alias) and manifest notes for the known variables.
# Unknown tags fall back to the tag itself / no note.
TITLES = {
    "type_acte": "نوع العقد",
    "date_acte": "تاريخ العقد",
    "num_acte": "رقم الفهرس",
    "office_name": "اسم المكتب",
    "office_addr": "عنوان المكتب",
    "titre": "عنوان البند",
    "clause": "نص البند",
    "anne2lettre_acte": "السنة بالأحرف",
    "jourmois2lettre_acte": "اليوم والشهر بالأحرف",
    "tasjil_acte": "بيان التسجيل",
}
# kind overrides for tokens whose names carry no tafqit filter in the template:
# the reference build_context derives them from the signing date.
KNOWN_KINDS = {"anne2lettre_acte": "year"}
NOTES = {
    "date_acte": "numeric signing date (reference _fmt_date: YYYY/MM/DD)",
    "anne2lettre_acte": "tafqit of the signing year: matn.setAmount kind=year on the ISO date",
    "jourmois2lettre_acte": "derived: day-month words of the signing date + (YYYY/MM/DD), filled literally",
    "tasjil_acte": "registration mention (reference: مسجل بـ{office} تحت رقم {ref})",
}

# Zero-width paragraph children that may sit between the runs of one token and
# are preserved in place when the runs around them are replaced.
IGNORABLE_BETWEEN_RUNS = {q("proofErr"), q("bookmarkStart"), q("bookmarkEnd")}


class ConversionError(Exception):
    pass


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def para_text(p: ET.Element) -> str:
    return "".join(t.text or "" for t in p.iter(q("t")))


def parse_inner(inner: str) -> tuple[str, list[str]]:
    parts = [part.strip() for part in inner.strip().split("|")]
    return parts[0], parts[1:]


def is_control(name: str, inner: str) -> bool:
    return name in {"block", "/block", "titre", "clause", "else", "/if", "/each"} or bool(re.match(r"^(if|ifnot|each|req):", inner))


class Converter:
    def __init__(self, root: ET.Element, ns_by_prefix: dict[str, str]) -> None:
        self.root = root
        self.ns_by_prefix = ns_by_prefix
        self.next_id = self._first_free_id()
        self.next_placeholder = 1
        self.variables: dict[str, dict] = {}
        self.structures: list[dict] = []

    def _first_free_id(self) -> int:
        top = 0
        for sdtpr in self.root.iter(q("sdtPr")):
            id_el = sdtpr.find(q("id"))
            if id_el is not None:
                try:
                    top = max(top, int(id_el.get(q("val"), "0")))
                except ValueError:
                    pass
        return top + 1

    def _ids(self) -> tuple[int, str]:
        cid = self.next_id
        self.next_id += 1
        ph = f"DefaultPlaceholder_{self.next_placeholder}"
        self.next_placeholder += 1
        return cid, ph

    # -- inventory ---------------------------------------------------------- #
    def inventory(self) -> list[dict]:
        out: list[dict] = []
        others: list[str] = []
        for pi, p in enumerate(self.root.iter(q("p"))):
            text = para_text(p)
            for m in PRIMARY.finditer(text):
                name, filters = parse_inner(m.group("inner"))
                out.append(
                    {
                        "paragraph": pi,
                        "raw": m.group(0),
                        "syntax": "primary",
                        "name": name,
                        "filters": filters,
                        "control": is_control(name, m.group("inner")),
                    }
                )
            for syntax, pattern in (("legacy_brace", LEGACY), ("brace", BRACE), ("bracket", BRACKET)):
                for m in pattern.finditer(text):
                    others.append(f"paragraph {pi}: {m.group(0)!r} ({syntax})")
        if others:
            raise ConversionError("non-primary token syntaxes need manual review: " + "; ".join(others))
        return out

    # -- block wrapper ------------------------------------------------------ #
    def wrap_blocks(self) -> None:
        body = self.root.find(q("body"))
        if body is None:
            raise ConversionError("document.xml has no w:body")
        spans: list[tuple[int, int]] = []
        start: int | None = None
        for i, child in enumerate(list(body)):
            if child.tag != q("p"):
                continue
            text = para_text(child).strip()
            if text == "${block}":
                if start is not None:
                    raise ConversionError("nested ${block} is not supported (ADR-004)")
                start = i
            elif text == "${/block}":
                if start is None:
                    raise ConversionError("${/block} without ${block} (body child %d)" % i)
                spans.append((start, i))
                start = None
        if start is not None:
            raise ConversionError("${block} without ${/block}")
        # Replace back to front so earlier indices stay valid.
        for lo, hi in reversed(spans):
            children = list(body)
            inner = children[lo + 1 : hi]
            markers = [children[lo], children[hi]]
            cid, _ = self._ids()
            sdt = self._block_sdt(cid)
            content = sdt.find(q("sdtContent"))
            assert content is not None
            for el in inner:
                content.append(el)
                body.remove(el)
            body.insert(lo, sdt)
            for el in markers:
                body.remove(el)
            self.structures.append(
                {"token": "block", "becomes": "richTextBlock", "tag": BLOCK_START, "title": "بنود العقد", "paragraphs": len(inner)}
            )

    def _block_sdt(self, cid: int) -> ET.Element:
        sdt = ET.Element(q("sdt"))
        pr = ET.SubElement(sdt, q("sdtPr"))
        ET.SubElement(pr, q("alias"), {q("val"): "بنود العقد"})
        ET.SubElement(pr, q("tag"), {q("val"): "block"})
        ET.SubElement(pr, q("id"), {q("val"): str(cid)})
        ET.SubElement(sdt, q("sdtEndPr"))
        ET.SubElement(sdt, q("sdtContent"))
        return sdt

    # -- data tokens -------------------------------------------------------- #
    def convert_all_paragraphs(self) -> None:
        for p in list(self.root.iter(q("p"))):
            self.convert_paragraph(p)

    def _segments(self, p: ET.Element) -> list[tuple[ET.Element, str, str]]:
        """Direct children of `p` that carry text, in order: (element, text, kind).

        kind "run" is a plain `w:r` with at most one `w:t` and only `w:rPr`
        beside it — the only thing a token may span. "sdt" is an already
        converted control (its placeholder text still counts for offsets).
        "other" is anything else carrying text; a token may not span it.
        """
        out: list[tuple[ET.Element, str, str]] = []
        for child in list(p):
            if child.tag == q("r"):
                texts = child.findall(q("t"))
                others = [c for c in child if c.tag not in (q("rPr"), q("t"))]
                if others or len(texts) > 1:
                    out.append((child, "".join(t.text or "" for t in child.iter(q("t"))), "other"))
                else:
                    out.append((child, texts[0].text or "" if texts else "", "run"))
            elif child.tag == q("sdt"):
                out.append((child, "".join(t.text or "" for t in child.iter(q("t"))), "sdt"))
            elif child.find(f".//{q('t')}") is not None:
                out.append((child, "".join(t.text or "" for t in child.iter(q("t"))), "other"))
        return out

    def convert_paragraph(self, p: ET.Element) -> None:
        joined = "".join(text for _, text, _ in self._segments(p))
        matches = list(PRIMARY.finditer(joined))
        # Right to left: a replacement preserves the text before it (the
        # placeholder text is the token itself), so earlier offsets stay valid.
        for m in reversed(matches):
            name, filters = parse_inner(m.group("inner"))
            inner = m.group("inner")
            if name in (BLOCK_START, BLOCK_END):
                raise ConversionError(f"block marker {m.group(0)!r} inside mixed content; blocks are whole body paragraphs only")
            if name in UNSUPPORTED_CONTROLS or re.match(r"^(if|ifnot|each|req):", inner):
                raise ConversionError(f"control token {m.group(0)!r} has no conversion in the pilot (recorded for the office layer)")
            segs = self._segments(p)
            spans: list[tuple[int, int]] = []
            at = 0
            for _, text, _ in segs:
                spans.append((at, at + len(text)))
                at += len(text)
            first = next((i for i, (a, b) in enumerate(spans) if a <= m.start() < b), None)
            last = next((i for i, (a, b) in enumerate(spans) if a < m.end() <= b), None)
            if first is None or last is None:
                raise ConversionError(f"token {m.group(0)!r} could not be located in its paragraph runs")
            if any(segs[i][2] != "run" for i in range(first, last + 1)):
                raise ConversionError(f"token {m.group(0)!r} spans run content the converter does not split")
            first_el, first_text, _ = segs[first]
            last_el, last_text, _ = segs[last]
            items = list(p)
            lo, hi = items.index(first_el), items.index(last_el)
            exotic = [c for c in items[lo : hi + 1] if c.tag != q("r") and c.tag not in IGNORABLE_BETWEEN_RUNS]
            if exotic:
                raise ConversionError(f"token {m.group(0)!r} spans a non-run element ({exotic[0].tag})")
            prefix = first_text[: m.start() - spans[first][0]]
            suffix = last_text[m.end() - spans[last][0] :]
            sdt = self._data_sdt(name, m.group(0), first_el)
            middle_ids = {id(segs[i][0]) for i in range(first, last + 1)}
            new_children: list[ET.Element] = []
            for child in items:
                if child is first_el:
                    if prefix:
                        new_children.append(self._cloned_run(first_el, prefix))
                    new_children.append(sdt)
                    if last_el is first_el and suffix:
                        new_children.append(self._cloned_run(last_el, suffix))
                elif child is last_el:
                    if suffix:
                        new_children.append(self._cloned_run(last_el, suffix))
                elif id(child) in middle_ids:
                    continue
                else:
                    new_children.append(child)
            for child in list(p):
                p.remove(child)
            for child in new_children:
                p.append(child)
            self._record_variable(name, filters, m.group(0))

    @staticmethod
    def _cloned_run(run: ET.Element, text: str) -> ET.Element:
        clone = copy.deepcopy(run)
        t = clone.find(q("t"))
        if t is None:
            t = ET.SubElement(clone, q("t"))
        t.text = text
        return clone

    def _data_sdt(self, name: str, raw: str, first_run: ET.Element) -> ET.Element:
        cid, placeholder = self._ids()
        sdt = ET.Element(q("sdt"))
        pr = ET.SubElement(sdt, q("sdtPr"))
        ET.SubElement(pr, q("alias"), {q("val"): TITLES.get(name, name)})
        ET.SubElement(pr, q("tag"), {q("val"): name})
        ET.SubElement(pr, q("id"), {q("val"): str(cid)})
        ph = ET.SubElement(pr, q("placeholder"))
        ET.SubElement(ph, q("docPart"), {q("val"): placeholder})
        ET.SubElement(pr, q("showingPlcHdr"))
        ET.SubElement(pr, q("text"))  # plain-text control (ECMA-376 CT_SdtPr)
        ET.SubElement(sdt, q("sdtEndPr"))
        content = ET.SubElement(sdt, q("sdtContent"))
        run = ET.SubElement(content, q("r"))
        rpr = first_run.find(q("rPr"))
        if rpr is not None:
            run.append(copy.deepcopy(rpr))
        t = ET.SubElement(run, q("t"))
        t.text = raw
        return sdt

    def _record_variable(self, name: str, filters: list[str], raw: str) -> None:
        var = self.variables.get(name)
        if var is None:
            kind = KNOWN_KINDS.get(name, "text")
            case: str | None = None
            currency: str | None = None
            for spec in filters:
                fname, _, farg = spec.partition("=")
                fname = fname.strip()
                if fname in FILTER_KINDS:
                    kind = FILTER_KINDS[fname]
                    case = farg.strip() or "nom"
                elif fname == "default":
                    continue
                else:
                    raise ConversionError(f"unknown filter {fname!r} on {raw!r}")
            if kind == "amount":
                currency = DEFAULT_CURRENCY
                case = case or "nom"
            if name in KNOWN_KINDS and kind == "year":
                case = "nom"
            var = {
                "tag": name,
                "title": TITLES.get(name, name),
                "kind": kind,
                "case": case,
                "currency": currency,
                "mandatory": True,
                "occurrences": 0,
            }
            if name in NOTES:
                var["note"] = NOTES[name]
            self.variables[name] = var
        var["occurrences"] += 1

    # -- postconditions ----------------------------------------------------- #
    def verify(self) -> None:
        parent = {child: el for el in self.root.iter() for child in el}

        def inside_data_sdt(el: ET.Element) -> bool:
            cur: ET.Element | None = el
            while cur is not None:
                if cur.tag == q("sdt"):
                    pr = cur.find(q("sdtPr"))
                    if pr is not None and pr.find(q("showingPlcHdr")) is not None:
                        return True
                cur = parent.get(cur)
            return False

        for p in self.root.iter(q("p")):
            outside = "".join(t.text or "" for t in p.iter(q("t")) if not inside_data_sdt(t))
            for pattern in (PRIMARY, LEGACY, BRACE, BRACKET):
                m = pattern.search(outside)
                if m:
                    raise ConversionError(f"leftover token {m.group(0)!r} outside a converted control")
        # Every data control shows its own token as placeholder text.
        count = 0
        for sdt in self.root.iter(q("sdt")):
            pr = sdt.find(q("sdtPr"))
            if pr is None or pr.find(q("showingPlcHdr")) is None:
                continue
            tag_el = pr.find(q("tag"))
            tag = tag_el.get(q("val")) if tag_el is not None else None
            text = "".join(t.text or "" for t in sdt.iter(q("t")))
            if tag is None or not text.startswith("${" + tag):
                raise ConversionError(f"control {tag!r} placeholder text mismatch: {text!r}")
            count += 1
        expected = sum(v["occurrences"] for v in self.variables.values())
        if count != expected:
            raise ConversionError(f"converted {count} controls, variable occurrences sum to {expected}")


def serialize(root: ET.Element, ns_by_prefix: dict[str, str]) -> bytes:
    xml = ET.tostring(root, encoding="UTF-8", xml_declaration=True)
    ignorable = root.get(f"{{{MC}}}Ignorable")
    if ignorable:
        # ET emits only namespaces the tree uses; mc:Ignorable must not name an
        # undeclared prefix (Word rejects that), so re-declare any it lists.
        decl_end = xml.find(b"?>")
        root_start = xml.find(b"<", decl_end)
        root_end = xml.find(b">", root_start)
        head = xml[root_start:root_end]
        extra = b""
        for prefix in ignorable.split():
            if f"xmlns:{prefix}=".encode() not in head:
                uri = ns_by_prefix.get(prefix)
                if uri is None:
                    raise ConversionError(f"mc:Ignorable names undeclared prefix {prefix!r}")
                extra += f' xmlns:{prefix}="{uri}"'.encode()
        if extra:
            xml = xml[:root_end] + extra + xml[root_end:]
    return xml


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("original")
    ap.add_argument("output")
    ap.add_argument("manifest")
    ap.add_argument("--key", default=None)
    ap.add_argument("--label", default=None)
    ap.add_argument("--expected-sha256", default=None)
    ap.add_argument("--reference-path", default=None)
    args = ap.parse_args(argv)

    with open(args.original, "rb") as fh:
        original_bytes = fh.read()
    original_sha = sha256_hex(original_bytes)
    if args.expected_sha256 and args.expected_sha256.lower() != original_sha:
        raise ConversionError(f"original fingerprint mismatch: sha256 {original_sha} != expected {args.expected_sha256}")

    zin = zipfile.ZipFile(io.BytesIO(original_bytes))
    infos = zin.infolist()
    names = zin.namelist()
    doc_name = "word/document.xml"
    if doc_name not in names:
        raise ConversionError("no word/document.xml in the package")
    # The document part first, then every header/footer/footnote/endnote
    # part: a token in any of them becomes a control exactly like a body
    # token (the office flow reads controls in every story). Any other part
    # (styles, comments...) is preserved byte-for-byte and never inventoried.
    part_names = [doc_name] + sorted(
        n for n in names if re.fullmatch(r"word/(header|footer|footnotes|endnotes)\d*\.xml", n)
    )

    new_parts: dict[str, bytes] = {}
    inventory: list[dict] = []
    variables: dict[str, dict] = {}
    structures: list[dict] = []
    for part_name in part_names:
        part_bytes = zin.read(part_name)
        ns_by_prefix: dict[str, str] = {}
        for _, (prefix, uri) in ET.iterparse(io.BytesIO(part_bytes), events=("start-ns",)):
            if prefix and prefix != "xml":
                ns_by_prefix[prefix] = uri
        for prefix, uri in ns_by_prefix.items():
            ET.register_namespace(prefix, uri)
        root = ET.fromstring(part_bytes)
        conv = Converter(root, ns_by_prefix)
        part_inventory = conv.inventory()
        for entry in part_inventory:
            entry["part"] = part_name
        inventory.extend(part_inventory)
        if part_name == doc_name:
            conv.wrap_blocks()
        conv.convert_all_paragraphs()
        conv.verify()
        new_parts[part_name] = serialize(root, ns_by_prefix)
        structures.extend(conv.structures)
        for name, var in conv.variables.items():
            existing = variables.get(name)
            if existing is None:
                variables[name] = var
            elif existing["kind"] != var["kind"]:
                raise ConversionError(
                    f"variable {name!r} has conflicting kinds across parts "
                    f"({existing['kind']!r} vs {var['kind']!r} in {part_name}); convert manually"
                )
            else:
                existing["occurrences"] += var["occurrences"]

    out_buf = io.BytesIO()
    with zipfile.ZipFile(out_buf, "w") as zout:
        for info in infos:
            data = new_parts.get(info.filename)
            if data is None:
                data = zin.read(info.filename)
            zout.writestr(copy.copy(info), data)
    converted_bytes = out_buf.getvalue()

    key = args.key or args.original.rsplit("/", 1)[-1].removesuffix(".docx")
    # Variables in first-appearance (inventory) order, whatever order the
    # right-to-left paragraph rewriting recorded them in.
    ordered_variables: dict[str, dict] = {}
    for tok in inventory:
        if tok["name"] in variables and tok["name"] not in ordered_variables:
            ordered_variables[tok["name"]] = variables[tok["name"]]
    for name, var in variables.items():
        ordered_variables.setdefault(name, var)
    manifest = {
        "schemaVersion": 1,
        "key": key,
        "label": args.label or key,
        "source": {
            "file": args.original.rsplit("/", 1)[-1],
            "sha256": original_sha,
            "bytes": len(original_bytes),
            **({"referencePath": args.reference_path} if args.reference_path else {}),
        },
        "converted": {
            "file": args.output.rsplit("/", 1)[-1],
            "sha256": sha256_hex(converted_bytes),
            "bytes": len(converted_bytes),
        },
        "converter": {"script": "tools/matn/convert_template.py", "produces": "plain-text content controls + block Rich Text control"},
        "variables": list(ordered_variables.values()),
        "structures": structures,
        "tokenInventory": inventory,
        "transformations": [
            "each ${name} data token -> plain-text content control (tag=name, showingPlcHdr, placeholder text = the token)",
            "${block}...${/block} -> one block-level Rich Text content control (tag=block) around the inner paragraphs (document part only)",
            "header/footer/footnote/endnote parts converted the same way; all other package parts preserved byte-for-byte",
        ],
    }
    with open(args.output, "wb") as fh:
        fh.write(converted_bytes)
    with open(args.manifest, "w", encoding="utf-8") as fh:
        json.dump(manifest, fh, ensure_ascii=False, indent=2)
        fh.write("\n")
    print(
        f"{key}: {len(inventory)} tokens inventoried, {len(variables)} variables, "
        f"{sum(v['occurrences'] for v in variables.values())} data controls, "
        f"{len(structures)} block structure(s)\n"
        f"  original  sha256 {original_sha} ({len(original_bytes)} bytes, untouched)\n"
        f"  converted sha256 {manifest['converted']['sha256']} ({len(converted_bytes)} bytes)"
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except ConversionError as exc:
        print(f"convert_template: {exc}", file=sys.stderr)
        raise SystemExit(1)

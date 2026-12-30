//! Matn office commands for the live `Session`: the Algerian notarial properties of the
//! reference Matn system (younestech31/Matn), bound into WordCraft's existing Word
//! mechanisms instead of a parallel text/XML engine (ADR-0001, superseded where
//! ADR-0002 disagrees).
//!
//! Binding:
//!
//! - a Matn variable is a body content control whose **tag** is the variable key.
//!   There is exactly one source of truth per variable: for a plain-text variable
//!   it is the control's content (read back by `matn.status`, never a stored copy —
//!   the slice-1 `matn.vars` JSON duplicate is gone); for a tafqit variable it is
//!   the **field instruction** (`{ =5888.64 \* MatnAmount }` inside the control),
//!   whose cached result is the display. `matn.setAmount` writes that field, and
//!   editing its source then running `references.updateFields` recomputes the
//!   Arabic words through the native field evaluator (`wordcraft_layout::tafqit`);
//! - approval (`matn.approve`) runs the manifest gate (the conversion record
//!   beside each converted template: variables, kinds, mandatory flags), freezes
//!   the document with the real Restrict Editing plus `lockEdit`/`lockDelete` on
//!   the variable controls, and records the attestation in the office SQLite
//!   sidecar (`mod office`): contract, revision, signer, file path and the
//!   SHA-256 of the **final saved `.docx` bytes**. The freeze is Restrict
//!   Editing under a password (`password`, or one generated and never stored),
//!   so Stop Protection in Word demands a secret the file can't supply. The
//!   document itself carries only `matn.contract_id`, `matn.approval_id`,
//!   `matn.signer`, `matn.approved_at`, `matn.revision` — never a hash of
//!   itself. While approved, `Session` refuses every mutation except
//!   `matn.newVersion` (see `cmd::protect`), and `file.save` does not restamp
//!   the frozen document, so the fingerprinted bytes are the bytes that ship.
//!   `matn.verify` hashes the actual file bytes against the SQLite record. That
//!   hash is file integrity, not a legal digital signature;
//! - `matn.newVersion` never unfreezes the approved original: it transforms a
//!   clone (attestation cleared, revision + 1, controls unlocked, protection
//!   lifted), writes it as a **new working copy file**, and adopts the clone. It
//!   first re-hashes the approved file on disk and refuses a base that no longer
//!   matches the recorded fingerprint (or cannot be read) — a revision never
//!   starts from bytes the office did not approve.
//!   The approved file on disk and its SQLite approval record are untouched, so
//!   the previous revision still verifies;
//! - the office lifecycle (the reference's nine states and gates) lives in the
//!   SQLite sidecar beside the session: `matn.contract`, `matn.transition`,
//!   `matn.officeStatus`. No contract text is copied into SQLite.

pub mod letters;
pub mod office;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wordcraft_doc::control::{ControlLock, ControlRange};
use wordcraft_doc::para::{InlineObject, OBJ};
use wordcraft_doc::props::CharProps;
use wordcraft_doc::section::NumFormat;
use wordcraft_doc::{Document, Pos, StoryRef};

use crate::{CmdError, CmdResult, CommandSpec, Selection, Session, p};

const LOC: &str = "Matn › Office";

/// The DOCX side of the office link (YOU-210, ADR-0004) is only a locator:
/// `matn.contract_id` + `matn.revision` name one office row. Everything else
/// — state, signer, attestation number, approved-at date, fingerprint — lives
/// only in the office database. The three mirror properties below were the
/// pre-YOU-210 document-side truth; they are never written again, are removed
/// when a document is (re)approved or opened into a new revision, and are
/// ignored as untrusted noise if still present in an old file.
const CONTRACT_ID_PROP: &str = "matn.contract_id";
const REVISION_PROP: &str = "matn.revision";
const STATE_PROP: &str = "matn.state";
const APPROVAL_ID_PROP: &str = "matn.approval_id";
const SIGNER_PROP: &str = "matn.signer";
const APPROVED_AT_PROP: &str = "matn.approved_at";
/// The slice-1 in-document hash property: no longer written, removed when an
/// old approved document is opened into the new model.
const SHA256_PROP: &str = "matn.sha256";
/// The slice-1 duplicate variable store: no longer written or read.
const VARS_PROP: &str = "matn.vars";

const CANT_EDIT: &str = "The contents of this content control can't be edited.";

pub fn specs() -> Vec<CommandSpec> {
    const FILL: &str = r#"{"tag": string, "value": string}"#;
    const SET_AMOUNT: &str = r#"{"tag": string, "value": string | number, "kind"?: "amount" | "area" | "count" | "date" | "year", "case"?: "nom" | "gen", "currency"?: string (phase 2 fixed: only the default Algerian dinar is accepted), "withNumbers"?: bool (false is refused: tafqit fields always show the words with the digits)}"#;
    const APPROVE: &str = r#"{"signer"?: string, "office"?: string (SQLite path), "path"?: string (approved file to write), "contractId"?: string, "type"?: string, "value"?: string | number (authorized value), "parties"?: [{"name": string, "role"?: string}], "manifestPath"?: string, "manifest"?: object, "password"?: string (the Restrict Editing password recorded in the frozen file; generated and not stored when omitted)}"#;
    const NEW_VERSION: &str = r#"{"path"?: string (new working copy), "office"?: string}"#;
    vec![
        CommandSpec::new("matn.fill", "Matn: Fill Variable", LOC, fill).params(FILL).when(not_approved),
        CommandSpec::new("matn.setAmount", "Matn: Set Amount (Tafqit Field)", LOC, set_amount).params(SET_AMOUNT).when(not_approved),
        CommandSpec::new("matn.approve", "Matn: Approve (Freeze)", LOC, approve).params(APPROVE).when(not_approved),
        CommandSpec::new("matn.newVersion", "Matn: New Revision (New Copy)", LOC, new_version).params(NEW_VERSION),
        CommandSpec::new("matn.status", "Matn: Status", LOC, status).pure(),
        CommandSpec::new("matn.verify", "Matn: Verify Approval", LOC, verify).pure().params(r#"{"office"?: string, "path"?: string, "contractId"?: string, "revision"?: number}"#),
        CommandSpec::new("matn.contract", "Matn: Office Contract", LOC, contract_create).pure().params(r#"{"office"?: string, "ref"?: string, "type"?: string, "value"?: string | number, "parties"?: [{"name": string, "role"?: string}]}"#),
        CommandSpec::new("matn.transition", "Matn: Lifecycle Transition", LOC, transition).pure().params(r#"{"office"?: string, "contractId": string, "to": "DRAFTED|APPROVED|INDEXED|EXPORTED|REGISTERED|PUBLISHED|DELIVERED|ARCHIVED", "path"?: string, "type"?: string, "value"?: string | number, "parties"?: [{"name": string, "role"?: string}], "registrationRef"?: string, "publicationRef"?: string, "deliveryRef"?: string, "archiveRef"?: string}"#),
        CommandSpec::new("matn.officeStatus", "Matn: Office Status", LOC, office_status).pure().params(r#"{"office"?: string, "contractId"?: string}"#),
    ]
}

fn revision_of(s: &Session) -> i64 {
    s.doc.custom_prop(REVISION_PROP).and_then(|v| v.parse().ok()).unwrap_or(1).max(1)
}

fn not_approved(s: &Session) -> Option<&'static str> {
    match s.matn_freeze(None) {
        super::protect::MatnFreeze::Approved => {
            Some("the document is approved (frozen) in the office record: use matn.newVersion to start a new revision")
        }
        super::protect::MatnFreeze::Unknown(_) => Some("editing is locked until the office database can be consulted (see matn.status)"),
        _ => None,
    }
}

/// The office locator this document carries (YOU-210, ADR-0004): the contract
/// reference and revision naming one office row. Read from the custom
/// properties, but trusted only as a *name* — the office database decides
/// what that row says.
pub(crate) fn matn_locator(s: &Session) -> Option<super::protect::MatnLocator> {
    let contract = s.doc.custom_prop(CONTRACT_ID_PROP)?.trim();
    if contract.is_empty() {
        return None;
    }
    Some(super::protect::MatnLocator { contract: contract.to_string(), revision: revision_of(s) })
}

/// Resolve the freeze verdict for `locator` against the office database
/// (YOU-210): an approval row for (contract, revision) freezes; a known
/// contract without that approval is a registered draft; anything that
/// prevents consulting the database is `Unknown` — fail closed. The database
/// path resolves exactly like [`office_path_opt`] (`office` param, then
/// `MATN_OFFICE_PATH`, then beside the document); the database that decided
/// is returned for the session cache.
pub(crate) fn freeze_verdict(
    s: &Session,
    office_param: Option<&str>,
    locator: &Option<super::protect::MatnLocator>,
) -> (super::protect::MatnFreeze, Option<PathBuf>) {
    use super::protect::MatnFreeze;
    let v = match office_param {
        Some(p) => json!({ "office": p }),
        None => json!({}),
    };
    let Some(locator) = locator else {
        // Linked-but-incomplete: any surviving link-family property without a
        // usable locator fails closed — deleting `matn.contract_id` alone must
        // not anonymize an approved document into editability. (Deleting the
        // *entire* locator is indistinguishable from a never-linked document;
        // the office approval record itself persists regardless — ADR-0004.)
        let linked = [REVISION_PROP, STATE_PROP, APPROVAL_ID_PROP, SIGNER_PROP, APPROVED_AT_PROP]
            .iter()
            .any(|p| s.doc.custom_prop(p).is_some_and(|v| !v.trim().is_empty()));
        if !linked {
            return (MatnFreeze::NotMatn, None);
        }
        return (
            MatnFreeze::Unknown(
                "the document carries Matn link properties but no usable matn.contract_id locator: it may be an approved document whose locator was deleted — editing is locked until the locator is restored".into(),
            ),
            office_path_opt(s, &v),
        );
    };
    let Some(db_path) = office_path_opt(s, &v) else {
        return (
            MatnFreeze::Unknown(
                "no office database path can be resolved (pass `office`, set MATN_OFFICE_PATH, or open the document from a file)".into(),
            ),
            None,
        );
    };
    if let Err(e) = crate::file_access::check_read(&db_path.to_string_lossy()) {
        return (MatnFreeze::Unknown(format!("the office database {} is outside the automation roots: {e}", db_path.display())), Some(db_path));
    }
    match office::Office::open_existing(&db_path) {
        Err(e) => (MatnFreeze::Unknown(e.to_string()), Some(db_path)),
        Ok(db) => match db.find_contract(&locator.contract) {
            Err(e) => (MatnFreeze::Unknown(e.to_string()), Some(db_path)),
            Ok(None) => {
                (MatnFreeze::Unknown(format!("no contract {} in the office database {}", locator.contract, db_path.display())), Some(db_path))
            }
            Ok(Some(contract)) => match db.approval_for(contract.id, locator.revision) {
                Err(e) => (MatnFreeze::Unknown(e.to_string()), Some(db_path)),
                Ok(Some(_)) => (MatnFreeze::Approved, Some(db_path)),
                Ok(None) => (MatnFreeze::Draft, Some(db_path)),
            },
        },
    }
}

/// The office row behind a locator: the contract and its approval for the
/// locator's revision, when recorded.
fn approval_details(db_path: &Path, locator: &super::protect::MatnLocator) -> Result<(office::Contract, Option<office::Approval>), String> {
    let db = office::Office::open_existing(db_path).map_err(|e| e.to_string())?;
    let contract = db
        .find_contract(&locator.contract)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no contract {} in the office database", locator.contract))?;
    let approval = db.approval_for(contract.id, locator.revision).map_err(|e| e.to_string())?;
    Ok((contract, approval))
}

/// The formatting written text takes inside a control: the control's run properties over
/// a showing placeholder (as in Word), otherwise the formatting of the content already
/// there, without its placeholder style or revision marks — the `developer.*` rule.
fn fill_props(s: &Session, r: &ControlRange) -> CharProps {
    if r.control.showing_placeholder {
        if let Some(rp) = &r.control.run_props {
            return rp.clone();
        }
        let mut p = content_base_props(s, r);
        p.style = None;
        return p;
    }
    content_base_props(s, r)
}

fn content_base_props(s: &Session, r: &ControlRange) -> CharProps {
    let a = r.content_start();
    let mut p = match s.doc.para_at(&a) {
        Some(para) => {
            if r.is_empty() {
                para.props_of_char(r.start.off).clone()
            } else {
                para.props_of_char(a.off).clone()
            }
        }
        None => CharProps::default(),
    };
    if p.style.as_deref() == Some(super::controls::PLACEHOLDER_STYLE) {
        p.style = None;
    }
    p.ins = None;
    p.del = None;
    p.fmt_change = None;
    p
}

/// Every content control in the document: the body first, then each part
/// (headers, footers, footnotes, endnotes, text boxes) in part-id order.
/// Matn variables live in all of these stories alike — the template
/// converter turns tokens in header/footer/footnote parts into controls too
/// — so fill, status, the approval gate and the approval freeze all read
/// this one scan.
fn all_control_ranges(doc: &Document) -> Vec<ControlRange> {
    let mut out = doc.control_ranges(StoryRef::Body);
    let mut ids: Vec<u32> = doc.parts.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        out.extend(doc.control_ranges(StoryRef::Part(id)));
    }
    out
}

/// The controls tagged `tag` in any story; an error when there are none or any is locked.
fn tagged_controls(s: &mut Session, tag: &str) -> Result<Vec<ControlRange>, CmdError> {
    let ranges: Vec<ControlRange> = all_control_ranges(&s.doc).into_iter().filter(|r| r.control.tag == tag).collect();
    if ranges.is_empty() {
        return Err(CmdError::Failed(format!("matn: no content control with tag {tag:?} in the document")));
    }
    if ranges.iter().any(|r| !r.control.lock.can_edit()) {
        s.status = CANT_EDIT.to_string();
        return Err(CmdError::Failed(format!("matn: the content control {tag:?} can't be edited (locked)")));
    }
    Ok(ranges)
}

/// Fill every content control tagged `tag` (any story) with `text`, last first so earlier
/// positions stay valid. Returns the count filled and the position after the first
/// (earliest) filled control, for the caret. The control content IS the value:
/// nothing is stored anywhere else.
fn fill_tag(s: &mut Session, tag: &str, text: &str) -> Result<(usize, Pos), CmdError> {
    let mut ranges = tagged_controls(s, tag)?;
    ranges.sort_by(|a, b| b.start.cmp(&a.start));
    let mut caret = ranges[0].start.clone();
    for r in &ranges {
        let props = fill_props(s, r);
        let a = r.content_start();
        s.doc.delete_range(&a, &r.end)?;
        let end = s.doc.insert_text(&a, text, &props)?;
        if let Some(c) = s.doc.control_mut(&r.start) {
            c.showing_placeholder = false;
        }
        caret = end;
    }
    Ok((ranges.len(), caret))
}

/// The first Matn tafqit field inside a control's content: its instruction and
/// cached result. The instruction is the variable's source of truth.
fn control_field(doc: &Document, r: &ControlRange) -> Option<(String, String)> {
    let a = r.content_start();
    for path in doc.paths_between(&a, &r.end) {
        let Some(p) = doc.para(a.story, &path) else { continue };
        let from = if path == a.path { a.off } else { 0 };
        let to = if path == r.end.path { r.end.off } else { p.len() };
        let mut k = p.text.get(..from).map(|t| t.chars().filter(|c| *c == OBJ).count()).unwrap_or(0);
        for c in p.text.get(from..to.max(from)).unwrap_or("").chars() {
            if c == OBJ {
                if let Some(InlineObject::Field { instr, result, .. }) = p.objects.get(k)
                    && is_tafqit_instr(instr)
                {
                    return Some((instr.clone(), result.clone()));
                }
                k += 1;
            }
        }
    }
    None
}

/// Whether `instr` is a Matn tafqit formula field, by its `\* Matn…` switch.
fn is_tafqit_instr(instr: &str) -> bool {
    matches!(
        wordcraft_layout::fields::format_switch(instr),
        Some(
            NumFormat::ArabicAmount
                | NumFormat::ArabicAmountGen
                | NumFormat::ArabicArea
                | NumFormat::ArabicAreaGen
                | NumFormat::ArabicCount
                | NumFormat::ArabicCountGen
                | NumFormat::ArabicYear
                | NumFormat::ArabicDate
                | NumFormat::ArabicDateGen
        )
    )
}

/// The `\*` switch literal for a tafqit kind and case, with its `NumFormat`.
fn switch_for(kind: &str, genitive: bool) -> Option<(&'static str, NumFormat)> {
    Some(match (kind, genitive) {
        ("amount", false) => ("MatnAmount", NumFormat::ArabicAmount),
        ("amount", true) => ("MatnAmountGen", NumFormat::ArabicAmountGen),
        ("area", false) => ("MatnArea", NumFormat::ArabicArea),
        ("area", true) => ("MatnAreaGen", NumFormat::ArabicAreaGen),
        ("count", false) => ("MatnCount", NumFormat::ArabicCount),
        ("count", true) => ("MatnCountGen", NumFormat::ArabicCountGen),
        ("year", _) => ("MatnYear", NumFormat::ArabicYear),
        ("date", false) => ("MatnDate", NumFormat::ArabicDate),
        ("date", true) => ("MatnDateGen", NumFormat::ArabicDateGen),
        _ => return None,
    })
}

/// The switch literal a `NumFormat` came from (for status reports).
fn switch_name(fmt: NumFormat) -> Option<&'static str> {
    Some(match fmt {
        NumFormat::ArabicAmount => "MatnAmount",
        NumFormat::ArabicAmountGen => "MatnAmountGen",
        NumFormat::ArabicArea => "MatnArea",
        NumFormat::ArabicAreaGen => "MatnAreaGen",
        NumFormat::ArabicCount => "MatnCount",
        NumFormat::ArabicCountGen => "MatnCountGen",
        NumFormat::ArabicYear => "MatnYear",
        NumFormat::ArabicDate => "MatnDate",
        NumFormat::ArabicDateGen => "MatnDateGen",
        _ => return None,
    })
}

const TAFQIT_KINDS: [&str; 5] = ["amount", "area", "count", "date", "year"];

/// The numeric source a tafqit instruction carries (`=5888.64 \* MatnAmount` →
/// `5888.64`; a date source is the `YYYYMMDD` integer).
fn field_source(instr: &str) -> &str {
    let body = instr.trim_start().strip_prefix('=').unwrap_or(instr.trim_start());
    let token = body.split_whitespace().next().unwrap_or("");
    token.split('\\').next().unwrap_or(token)
}

/// What a tafqit field with this source shows, through the linguistic core the
/// native evaluator uses; `None` when the source is not a valid value of its kind.
///
/// The evaluator is floating point (Word table formulas are), so this accepts what
/// `references.updateFields` would accept. For money and area it is *not* the
/// authority on which words a source names: above about 9 × 10¹³ dinars the f64
/// holds the value a cent or two off, and `matn.setAmount` — which parses the
/// decimal exactly — would then write words this computation cannot reproduce.
/// [`tafqit_display_exact`] is the same words on the exact cents, and the approval
/// gate accepts either (see `approve_gate`).
fn tafqit_display(kind: &str, genitive: bool, source: &str) -> Option<String> {
    let value: f64 = source.trim().parse().ok()?;
    match kind {
        "amount" => wordcraft_layout::tafqit::amount_value_words(value, genitive),
        "area" => wordcraft_layout::tafqit::area_value_words(value, genitive),
        "count" => wordcraft_layout::tafqit::count_value_words(value, genitive),
        "year" => wordcraft_layout::tafqit::year_value_words(value),
        "date" => wordcraft_layout::tafqit::date_value_words(value, genitive),
        _ => None,
    }
}

/// What a tafqit field with this source shows when the source is parsed **exactly**
/// — the same parsing `matn.setAmount` writes with (`letters`), so a value the
/// command set always reads back as the words it wrote.
///
/// Only money and area need it: count, year and date sources are integers below
/// 2⁵³, which an f64 holds exactly. `None` when the reference parser refuses the
/// literal — a third decimal place, a negative amount, an unreadable string —
/// taking the same separators and digit forms `matn.setAmount` takes.
fn tafqit_display_exact(kind: &str, genitive: bool, source: &str) -> Option<String> {
    let case = if genitive { letters::Case::Gen } else { letters::Case::Nom };
    match kind {
        "amount" => {
            let cents = letters::parse_amount_cents(source).ok()?;
            Some(letters::amount_words_cents(cents, letters::DEFAULT_CURRENCY, case, true))
        }
        "area" => {
            let cents = letters::parse_amount_cents_area(source).ok()?;
            Some(letters::area_words_cents(cents, case, true))
        }
        _ => None,
    }
}

/// Every wording a tafqit field with this source may legitimately show: the native
/// evaluator's (f64) result and, for money and area, the exact-cents one.
fn tafqit_wordings(kind: &str, genitive: bool, source: &str) -> Vec<String> {
    let mut wordings: Vec<String> = Vec::new();
    if let Some(words) = tafqit_display(kind, genitive, source) {
        wordings.push(words);
    }
    if let Some(words) = tafqit_display_exact(kind, genitive, source) {
        wordings.push(words);
    }
    wordings
}

/// Whether a control content field is a valid tafqit field of exactly `kind`
/// (and case): right switch, and a source value the wording core accepts.
fn tafqit_field_valid(instr: &str, kind: &str, genitive: bool) -> bool {
    let Some((_, fmt)) = switch_for(kind, genitive) else { return false };
    if wordcraft_layout::fields::format_switch(instr) != Some(fmt) {
        return false;
    }
    !tafqit_wordings(kind, genitive, field_source(instr)).is_empty()
}

fn value_to_raw(v: &Value) -> Result<String, CmdError> {
    match v.get("value") {
        Some(Value::String(x)) => Ok(x.clone()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        _ => Err(CmdError::Params("`value` (string or number) is required".into())),
    }
}

/// `matn.fill`: set the content of every control with this tag to `value`. The
/// control content is the value — `matn.status` reads it back from the document.
fn fill(s: &mut Session, v: &Value) -> CmdResult {
    let tag = p::req_str(v, "tag")?.to_string();
    let value = p::req_str(v, "value")?.to_string();
    let (filled, end) = fill_tag(s, &tag, &value)?;
    s.sel = Selection::caret(end);
    Ok(json!({"tag": tag, "value": value, "filled": filled}))
}

/// `matn.setAmount`: write the tafqit **field** for `tag` — the instruction
/// carries the source value (`=5888.64 \* MatnAmount`), the cached result is the
/// Arabic words with the digits. Editing the field's source and running
/// `references.updateFields` recomputes the words natively; nothing numeric is
/// stored anywhere else.
fn set_amount(s: &mut Session, v: &Value) -> CmdResult {
    let tag = p::req_str(v, "tag")?.to_string();
    let raw = value_to_raw(v)?;
    let kind = p::str(v, "kind").unwrap_or("amount");
    let case = match p::str(v, "case") {
        None => letters::Case::Nom,
        Some(c) => letters::Case::parse(c).map_err(|e| CmdError::Params(format!("`case`: {e}")))?,
    };
    let genitive = case.is_gen();
    if p::bool(v, "withNumbers") == Some(false) {
        return Err(CmdError::Params("`withNumbers: false` is not supported: a Matn tafqit field always shows the words with the digits".into()));
    }
    if let Some(currency) = p::str(v, "currency")
        && currency != letters::DEFAULT_CURRENCY
    {
        return Err(CmdError::Params(format!("`currency` is fixed by the field switch in phase 2 ({})", letters::DEFAULT_CURRENCY)));
    }
    let bad = |e: String| CmdError::Failed(e);
    let (source, display) = match kind {
        "amount" => {
            let cents = letters::parse_amount_cents(&raw).map_err(bad)?;
            (letters::canonical_amount(cents), letters::amount_words_cents(cents, letters::DEFAULT_CURRENCY, case, true))
        }
        "area" => {
            let cents = letters::parse_amount_cents_area(&raw).map_err(bad)?;
            (letters::canonical_amount(cents), letters::area_words_cents(cents, case, true))
        }
        "count" => {
            let cents = letters::parse_amount_cents(&raw).map_err(bad)?;
            if cents.rem_euclid(100) != 0 {
                return Err(CmdError::Failed("العدد يجب أن يكون صحيحًا".into()));
            }
            let n = cents / 100;
            (n.to_string(), letters::number_to_words(n, case, true).map_err(bad)?)
        }
        "date" => {
            let d = letters::parse_date(&raw).map_err(bad)?;
            (format!("{:04}{:02}{:02}", d.year, d.month, d.day), letters::date_to_words(&d, case, true))
        }
        "year" => {
            let trimmed = raw.trim();
            let year = if !trimmed.is_empty() && trimmed.len() <= 4 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
                trimmed.parse::<i64>().map_err(|_| bad("ليست سنة صالحة".into()))?
            } else {
                i64::from(letters::parse_date(&raw).map_err(bad)?.year)
            };
            let display = wordcraft_layout::tafqit::year_words(year, true);
            (year.to_string(), display)
        }
        other => {
            return Err(CmdError::Params(format!("unknown `kind` {other:?}: amount, area, count, date or year")));
        }
    };
    let (switch, _) = switch_for(kind, genitive).ok_or_else(|| bad(format!("unknown `kind` {kind:?}")))?;
    let instr = format!("={source} \\* {switch}");
    let mut ranges = tagged_controls(s, &tag)?;
    ranges.sort_by(|a, b| b.start.cmp(&a.start));
    let mut caret = ranges[0].start.clone();
    for r in &ranges {
        let props = fill_props(s, r);
        let a = r.content_start();
        s.doc.delete_range(&a, &r.end)?;
        let after = s.doc.insert_object(
            &a,
            InlineObject::Field { instr: instr.clone(), result: display.clone(), locked: false, dirty: false, code: false, form: String::new() },
            &props,
        )?;
        if let Some(c) = s.doc.control_mut(&r.start) {
            c.showing_placeholder = false;
        }
        caret = after;
    }
    s.sel = Selection::caret(caret);
    Ok(json!({"tag": tag, "kind": kind, "source": source, "instr": instr, "display": display, "filled": ranges.len()}))
}

#[cfg(test)]
fn save_docx(doc: &Document) -> Result<Vec<u8>, CmdError> {
    crate::io::save_bytes_opts("contract.docx", doc, &crate::io::ExportOptions::default()).map_err(CmdError::Failed)
}

/// Where the office sidecar lives for this session, when it can be known
/// without inventing a location: the `office` param, then `MATN_OFFICE_PATH`,
/// then beside the document (`contract.matn.sqlite3`). Never a working-directory
/// default: a query command must not create a database as a side effect.
fn office_path_opt(s: &Session, v: &Value) -> Option<PathBuf> {
    if let Some(p) = p::str(v, "office")
        && !p.trim().is_empty()
    {
        return Some(PathBuf::from(p));
    }
    if let Ok(p) = std::env::var("MATN_OFFICE_PATH")
        && !p.trim().is_empty()
    {
        return Some(PathBuf::from(p));
    }
    s.path.as_ref().map(|doc_path| office_beside(doc_path))
}

/// The sidecar path beside a document file (`acte.docx` → `acte.matn.sqlite3`).
fn office_beside(file: &Path) -> PathBuf {
    let mut beside = file.to_path_buf();
    beside.set_extension("matn.sqlite3");
    beside
}

/// The pending sibling of an approval target (`contract.docx` ->
/// `contract.pending.docx`): the approved bytes are written and hashed here
/// first, recorded in SQLite, and only then promoted to the final path
/// (YOU-209 recoverable protocol).
fn pending_path(target: &Path) -> PathBuf {
    let stem = target.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "contract".into());
    target.with_file_name(format!("{stem}.pending.docx"))
}

/// Confinement for the office sidecar: the database (and its `-wal`/`-shm`
/// siblings, which live beside it) must lie inside the automation roots when
/// roots are in force, exactly like every other file a command reads or writes
/// through the io gateway. Without roots this always passes. This closes the
/// escape where an `office` param or `MATN_OFFICE_PATH` pointed the SQLite file
/// outside the folders an agent was confined to.
fn check_office(path: &Path, write: bool) -> Result<(), CmdError> {
    let s = path.to_string_lossy();
    let checked = if write { crate::file_access::check_write(&s) } else { crate::file_access::check_read(&s) };
    checked.map_err(|e| CmdError::Failed(format!("matn: the office database {} is outside the automation roots: {e}", path.display())))
}

/// The office path when the command must open (and possibly create) the sidecar,
/// confined to the automation roots for the access it needs.
fn office_required(s: &Session, v: &Value, what: &str, write: bool) -> Result<PathBuf, CmdError> {
    let path = office_path_opt(s, v).ok_or_else(|| {
        CmdError::Params(format!("{what}: no office database configured (pass `office`, set MATN_OFFICE_PATH, or open the document from a file)"))
    })?;
    check_office(&path, write)?;
    Ok(path)
}

fn parse_parties(v: &Value) -> Result<Vec<(String, String)>, CmdError> {
    let bad = |e: String| CmdError::Params(format!("`parties`: {e}"));
    let Some(raw) = v.get("parties") else { return Ok(Vec::new()) };
    let Some(list) = raw.as_array() else {
        return Err(bad("must be an array of party names or {\"name\", \"role\"} objects".into()));
    };
    let mut parties = Vec::with_capacity(list.len());
    for (i, p) in list.iter().enumerate() {
        match p {
            Value::String(name) if !name.trim().is_empty() => parties.push((name.clone(), String::new())),
            Value::String(_) => return Err(bad(format!("party {i} has an empty name"))),
            Value::Object(_) => {
                let name = p::str(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(format!("party {i} has no `name`")))?;
                parties.push((name.to_string(), p::str(p, "role").unwrap_or("").to_string()));
            }
            other => return Err(bad(format!("party {i} is a {}, expected a name or an object", other_type(other)))),
        }
    }
    Ok(parties)
}

fn other_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// The authorized (declared) value in hundredths, when the params carry one.
fn value_cents_param(v: &Value) -> Result<Option<i64>, CmdError> {
    match v.get("value") {
        None => Ok(None),
        Some(Value::String(x)) => letters::parse_amount_cents(x).map(Some).map_err(CmdError::Failed),
        Some(Value::Number(n)) => letters::parse_amount_cents(&n.to_string()).map(Some).map_err(CmdError::Failed),
        Some(_) => Err(CmdError::Params("`value` must be a string or a number".into())),
    }
}

fn contract_json(c: &office::Contract) -> Value {
    json!({
        "id": c.id,
        "contractId": c.reference,
        "ref": c.reference,
        "type": c.ctype,
        "state": c.state,
        "stateAr": office::state_label_ar(&c.state),
        "valueCents": c.value_cents,
        "registrationRef": c.registration_ref,
        "publicationRef": c.publication_ref,
        "deliveryRef": c.delivery_ref,
        "archiveRef": c.archive_ref,
        "createdAt": c.created_at,
        "updatedAt": c.updated_at,
    })
}

/// One approval row as the office-status JSON object.
fn approval_json(a: &office::Approval) -> Value {
    json!({
        "number": a.number,
        "revision": a.revision,
        "sha256": a.sha256,
        "manifestSha256": a.manifest_sha256,
        "filePath": a.file_path,
        "signer": a.signer,
        "approvedAt": a.approved_at,
    })
}

fn lock_controls(doc: &mut Document, tags: Option<&HashSet<String>>) {
    let ranges = all_control_ranges(doc);
    for r in &ranges {
        let wanted = tags.is_none_or(|t| t.contains(&r.control.tag));
        if wanted
            && r.control.lock == ControlLock::Unlocked
            && let Some(c) = doc.control_mut(&r.start)
        {
            c.lock = ControlLock::SdtContentLocked;
        }
    }
}

/// Lock (or unlock) every Matn tafqit field object in every story: a locked field
/// is skipped by `references.updateFields`, so the words frozen at approval
/// cannot be recomputed away afterwards — the cached result is part of the
/// fingerprinted bytes.
fn set_tafqit_fields_locked(doc: &mut Document, locked: bool) {
    let ranges = all_control_ranges(doc);
    for r in &ranges {
        let a = r.content_start();
        for path in doc.paths_between(&a, &r.end) {
            if let Ok(p) = doc.para_mut(a.story, &path) {
                for o in p.objects.iter_mut() {
                    if let InlineObject::Field { instr, locked: l, .. } = o
                        && is_tafqit_instr(instr)
                    {
                        *l = locked;
                    }
                }
            }
        }
    }
}

fn unlock_controls(doc: &mut Document) {
    let ranges = all_control_ranges(doc);
    for r in &ranges {
        if r.control.lock == ControlLock::SdtContentLocked
            && let Some(c) = doc.control_mut(&r.start)
        {
            c.lock = ControlLock::Unlocked;
        }
    }
}

/// One variable of a template manifest (the conversion record).
struct ManifestVar {
    tag: String,
    kind: String,
    genitive: bool,
    mandatory: bool,
}

/// The loaded manifest: its template key and its variables.
struct Manifest {
    key: String,
    vars: Vec<ManifestVar>,
    /// Tags of declared structural controls (block-level containers such as
    /// the clauses block): present in official templates, allowed by the gate
    /// alongside the variables.
    structures: HashSet<String>,
}

fn parse_manifest(value: &Value) -> Result<Manifest, CmdError> {
    let bad = |e: String| CmdError::Params(format!("matn.approve: invalid manifest: {e}"));
    let vars = value
        .get("variables")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("`variables` list is required".into()))?
        .iter()
        .map(|var| {
            let tag = var
                .get("tag")
                .or_else(|| var.get("name"))
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty())
                .ok_or_else(|| bad("a variable has no `tag`".into()))?
                .to_string();
            let kind = var.get("kind").and_then(Value::as_str).unwrap_or("text").trim().to_ascii_lowercase();
            if kind != "text" && !TAFQIT_KINDS.contains(&kind.as_str()) {
                return Err(bad(format!("variable {tag}: unknown kind {kind:?} (text, amount, area, count, date, year)")));
            }
            let genitive = match var.get("case").and_then(Value::as_str) {
                None => false,
                Some(c) if c.trim().eq_ignore_ascii_case("gen") => true,
                Some(c) if c.trim().eq_ignore_ascii_case("nom") || c.trim().is_empty() => false,
                Some(c) => return Err(bad(format!("variable {tag}: unknown case {c:?} (nom or gen)"))),
            };
            let mandatory = var.get("mandatory").and_then(Value::as_bool).or_else(|| var.get("required").and_then(Value::as_bool)).unwrap_or(true);
            Ok(ManifestVar { tag, kind, genitive, mandatory })
        })
        .collect::<Result<Vec<_>, CmdError>>()?;
    let structures: HashSet<String> = match value.get("structures") {
        None => HashSet::new(),
        Some(Value::Array(arr)) => arr
            .iter()
            .map(|st| {
                st.get("tag")
                    .and_then(Value::as_str)
                    .filter(|tag| !tag.trim().is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| bad("a structure has no `tag`".into()))
            })
            .collect::<Result<HashSet<String>, CmdError>>()?,
        Some(_) => return Err(bad("`structures` must be a list of {\"tag\": string} objects".into())),
    };
    Ok(Manifest { key: value.get("key").and_then(Value::as_str).unwrap_or("").to_string(), vars, structures })
}

/// The manifest the approval gate will apply, with the fingerprint recorded
/// beside the approval. The fingerprint is the SHA-256 of the manifest's own
/// text (the file's bytes, or the inline JSON's canonical serialisation), so the
/// office row names the exact gate that was applied — a later "the gate was
/// different" claim can be checked against the record.
struct LoadedManifest {
    manifest: Manifest,
    sha256: String,
}

/// The manifest from `manifestPath` (read from disk) or inline `manifest`,
/// never both; `None` when neither is given (the synthetic-document fallback
/// gate).
fn load_manifest(v: &Value) -> Result<Option<LoadedManifest>, CmdError> {
    let inline = v.get("manifest").filter(|m| !m.is_null());
    if let Some(path) = p::str(v, "manifestPath") {
        if inline.is_some() {
            return Err(CmdError::Params(
                "matn.approve: pass `manifestPath` or `manifest`, not both — the gate and the fingerprint must describe one manifest".into(),
            ));
        }
        let text = crate::io::read_file(path)
            .and_then(|b| String::from_utf8(b).map_err(|e| e.to_string()))
            .map_err(|e| CmdError::Failed(format!("matn.approve: cannot read manifest {path:?}: {e}")))?;
        let value: Value = serde_json::from_str(&text).map_err(|e| CmdError::Failed(format!("matn.approve: manifest {path:?} is not JSON: {e}")))?;
        let manifest = parse_manifest(&value)?;
        return Ok(Some(LoadedManifest { manifest, sha256: sha256_hex(text.as_bytes()) }));
    }
    match inline {
        Some(m) => {
            let manifest = parse_manifest(m)?;
            // serde_json maps are sorted, so the same inline manifest always
            // hashes the same regardless of the caller's key order.
            Ok(Some(LoadedManifest { manifest, sha256: sha256_hex(m.to_string().as_bytes()) }))
        }
        None => Ok(None),
    }
}

/// The conversion record that travels with a converted template
/// (`acte.docx` → `acte.manifest.json`), with the fingerprint of its bytes. A
/// file whose record sits beside it must be approved through that record: the
/// record is the conversion's own account of the gate, and an inline manifest,
/// no manifest at all, or a different file could quietly narrow it.
fn conversion_record(file: &Path) -> Option<(PathBuf, String)> {
    let stem = file.file_stem()?.to_string_lossy().into_owned();
    let candidate = file.with_file_name(format!("{stem}.manifest.json"));
    crate::io::file_stamp(&candidate)?;
    let bytes = crate::io::read_file(&candidate.to_string_lossy()).ok()?;
    Some((candidate, sha256_hex(&bytes)))
}

/// The approval gate. With a manifest: every mandatory variable must be filled
/// in its declared form (a text control holding real content; a tafqit control
/// holding a valid field of the manifest's kind and case), and the contract must
/// have real content. Without one: the slice-1 scan (synthetic documents only).
fn approve_gate(s: &Session, manifest: Option<&Manifest>) -> Result<Option<HashSet<String>>, CmdError> {
    if s.doc.plain_text(StoryRef::Body).trim().is_empty() {
        return Err(CmdError::Disabled("matn.approve: the document body is empty".into()));
    }
    let controls = all_control_ranges(&s.doc);
    match manifest {
        Some(manifest) => {
            if manifest.vars.is_empty() {
                return Err(CmdError::Disabled("matn.approve: the manifest declares no variables".into()));
            }
            let mut problems: Vec<String> = Vec::new();
            let mut tags = HashSet::new();
            for var in &manifest.vars {
                tags.insert(var.tag.clone());
                let occ: Vec<&ControlRange> = controls.iter().filter(|r| r.control.tag == var.tag).collect();
                if occ.is_empty() {
                    if var.mandatory {
                        problems.push(format!("{}: missing control", var.tag));
                    }
                    continue;
                }
                if var.kind == "text" {
                    let filled = occ
                        .iter()
                        .all(|r| !r.control.showing_placeholder && (!s.doc.control_text(r).trim().is_empty() || control_field(&s.doc, r).is_some()));
                    if var.mandatory && !filled {
                        problems.push(var.tag.clone());
                    }
                } else if TAFQIT_KINDS.contains(&var.kind.as_str()) {
                    // The field's **cached result** must be the words its source
                    // computes now — a stale or hand-edited display must not freeze
                    // under a valid-looking source (the source alone is what a
                    // Word field update would rewrite, after approval). Either
                    // wording counts: the evaluator's f64 result (what
                    // `references.updateFields` writes) and, for money and area,
                    // the exact-cents result `matn.setAmount` writes — for very
                    // large amounts those differ by a cent, and both are honest
                    // readings of the same source.
                    let field_ok = |r: &ControlRange| {
                        let Some((instr, result)) = control_field(&s.doc, r) else { return false };
                        if !tafqit_field_valid(&instr, &var.kind, var.genitive) {
                            return false;
                        }
                        let source = field_source(&instr);
                        let shown = result.trim();
                        tafqit_wordings(&var.kind, var.genitive, source).iter().any(|expected| expected.trim() == shown)
                    };
                    let valid = occ.iter().all(|r| field_ok(r));
                    if !valid {
                        // An optional tafqit variable may be left blank (placeholder
                        // showing, empty content) like an optional text one; a
                        // present-but-invalid field still blocks.
                        let all_blank = occ.iter().all(|r| r.control.showing_placeholder || r.is_empty());
                        if var.mandatory || !all_blank {
                            problems.push(format!("{}: invalid tafqit field", var.tag));
                        }
                    }
                } else {
                    problems.push(format!("{}: unknown kind {:?}", var.tag, var.kind));
                }
            }
            let declared: std::collections::BTreeSet<&str> =
                controls.iter().map(|r| r.control.tag.as_str()).filter(|t| !tags.contains(*t) && !manifest.structures.contains(*t)).collect();
            for tag in declared {
                problems.push(format!("{tag}: undeclared control (not in the manifest)"));
            }
            if problems.is_empty() {
                Ok(Some(tags))
            } else {
                Err(CmdError::Disabled(format!("matn.approve: unfilled variables: {}", problems.join(", "))))
            }
        }
        None => {
            if controls.is_empty() {
                return Err(CmdError::Disabled("matn.approve: the document has no Matn variables (content controls)".into()));
            }
            let unfilled: Vec<String> = controls.iter().filter(|r| r.control.showing_placeholder).map(|r| r.control.tag.clone()).collect();
            if unfilled.is_empty() { Ok(None) } else { Err(CmdError::Disabled(format!("matn.approve: unfilled variables: {}", unfilled.join(", ")))) }
        }
    }
}

/// A Restrict Editing password for an approval whose caller gave none: 32 hex
/// characters (128 bits — beyond guessing in Word's dialog, and inside the 255
/// that `check_password` allows) drawn from the OS-seeded hasher keys
/// ([`std::collections::hash_map::RandomState`]), so no password dependency is
/// added and nothing about it is stored. Word asks for it before it will lift the
/// protection, so an approved file cannot be unlocked by whoever merely opens it;
/// the way forward is a new revision ([`new_version`]), not an edit to the
/// approved bytes.
fn generated_password() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut out = String::with_capacity(32);
    for round in 0..8u32 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u32(round);
        hasher.write_u128(nanos);
        hasher.write_u32(std::process::id());
        out.push_str(&format!("{:04x}", hasher.finish() as u16));
    }
    out
}

/// The freeze/write/record/promote tail of `matn.approve`, split out so the
/// caller can restore the session untouched on any failure. Returns the
/// SHA-256 of the final file bytes and the recorded approval.
#[allow(clippy::too_many_arguments)]
fn approve_finish(
    s: &mut Session,
    db: &mut office::Office,
    contract: &office::Contract,
    number: &str,
    revision: i64,
    signer: &str,
    now: &str,
    lock_tags: Option<&HashSet<String>>,
    target: &Path,
    pending: &Path,
    manifest_sha256: &str,
    password: &str,
) -> Result<(String, office::Approval), CmdError> {
    // Freeze under a password, then stamp the attestation identity (never the
    // hash): "Stop Protection" in Word demands it, so a frozen file cannot be
    // opened, unlocked and edited by anyone with the bytes alone.
    s.run("review.restrict", &json!({"mode": "readOnly", "password": password}))?;
    lock_controls(&mut s.doc, lock_tags);
    // Freeze the tafqit fields too: `references.updateFields` skips locked
    // fields, so the words in the fingerprinted bytes cannot drift afterwards.
    set_tafqit_fields_locked(&mut s.doc, true);
    // YOU-210 (ADR-0004): the DOCX carries only the locator naming the office
    // row this approval creates; the approval facts go to the database (the
    // record below) and stay there. Legacy mirror properties are removed.
    s.doc.set_custom_prop(CONTRACT_ID_PROP, &contract.reference);
    s.doc.set_custom_prop(REVISION_PROP, &revision.to_string());
    s.doc.remove_custom_prop(STATE_PROP);
    s.doc.remove_custom_prop(APPROVAL_ID_PROP);
    s.doc.remove_custom_prop(SIGNER_PROP);
    s.doc.remove_custom_prop(APPROVED_AT_PROP);
    s.doc.remove_custom_prop(SHA256_PROP);
    s.doc.remove_custom_prop(VARS_PROP);

    // Write the pending file through `file.save` itself (as a copy, so nothing
    // is adopted yet) and hash exactly the bytes on disk. A later save of the
    // frozen document writes the same bytes, because an approved document is
    // never restamped.
    s.run("file.save", &json!({"path": pending.to_string_lossy(), "copy": true}))?;
    let bytes = crate::io::read_file(&pending.to_string_lossy()).map_err(|e| CmdError::Failed(format!("{}: {e}", pending.display())))?;
    let hash = sha256_hex(&bytes);

    // Record first (one SQLite transaction), expose the final file second: a
    // record failure leaves only the recoverable pending file behind, never a
    // final approved-labelled file without its record.
    let approval = db
        .record_approval(contract.id, revision, number, &hash, manifest_sha256, &target.to_string_lossy(), signer, now)
        .map_err(|e| {
            CmdError::Failed(format!(
                "matn.approve: the office record could not be written ({e}); nothing was approved. The pending file at {} was not promoted — retry the approval or remove it",
                pending.display()
            ))
        })?;

    // Promote the pending bytes to the final path atomically (safe_save). If
    // that fails, compensate by deleting the approval record — no record may
    // stand without its file — and say where the approved bytes are. The write
    // is idempotent (same bytes, atomic replace), so it is retried once: the
    // realistic failure on Windows is a transient one — a scanner or the search
    // indexer holding the target for a moment, or the file being open — and
    // spending that retry here is cheaper than the compensation below.
    let promote = || crate::io::write_file(&target.to_string_lossy(), &bytes);
    let promoted = promote().or_else(|_| promote());
    if let Err(e) = promoted {
        return match db.delete_approval(contract.id, revision, now) {
            Ok(()) => Err(CmdError::Failed(format!(
                "matn.approve: the final file {} could not be written ({e}); the approval record was rolled back. The pending file at {} holds the approved bytes",
                target.display(),
                pending.display()
            ))),
            Err(ce) => Err(CmdError::Failed(format!(
                "matn.approve: the final file {} could not be written ({e}) AND the approval record could not be rolled back ({ce}); the pending file at {} holds the approved bytes — copy it to the final path or remove the approval row for revision {revision}",
                target.display(),
                pending.display()
            ))),
        };
    }
    let _ = crate::io::remove_file(pending);
    Ok((hash, approval))
}

/// `matn.approve`: the reference approval gate, then the freeze (Restrict
/// Editing readOnly + control locks), then the external fingerprint under the
/// YOU-209 recoverable protocol: the frozen bytes are written to a pending
/// file beside the final one and hashed from disk, the attestation is recorded
/// in the office SQLite sidecar (one transaction), and only then are the bytes
/// promoted to the final path — so a failure leaves no approved-labelled final
/// file without its record (and a promotion failure compensates the record).
/// The document carries only the locator (contract id + revision) naming its
/// office row — never the approval facts, and never the final hash.
fn approve(s: &mut Session, v: &Value) -> CmdResult {
    // YOU-210: approval state comes from the office record, never a property.
    match s.matn_freeze(p::str(v, "office")) {
        super::protect::MatnFreeze::Approved => {
            return Err(CmdError::Disabled("matn.approve: already approved (office record)".into()));
        }
        super::protect::MatnFreeze::Unknown(reason) => {
            return Err(CmdError::Disabled(format!(
                "matn.approve: cannot consult the office record ({reason}); pass `office`, set MATN_OFFICE_PATH, or open the document from its folder"
            )));
        }
        _ => {}
    }
    if super::protect::enforced(&s.doc) {
        return Err(CmdError::Disabled("matn.approve: stop protection before approving".into()));
    }
    let manifest = load_manifest(v)?;
    let lock_tags = approve_gate(s, manifest.as_ref().map(|m| &m.manifest))?;
    let manifest_sha256 = manifest.as_ref().map(|m| m.sha256.clone()).unwrap_or_default();

    let signer = match p::str(v, "signer").map(str::trim).filter(|x| !x.is_empty()) {
        Some(x) => x.to_string(),
        None => {
            let author = s.author.trim();
            if author.is_empty() { "المكتب".to_string() } else { author.to_string() }
        }
    };
    let now = super::now_iso();
    let password = p::str(v, "password").filter(|p| !p.is_empty()).map(str::to_string).unwrap_or_else(generated_password);
    let revision = revision_of(s);
    let value_cents = value_cents_param(v)?;
    let parties = parse_parties(v)?;
    let ctype = p::str(v, "type").unwrap_or("").to_string();
    let manifest_type = manifest.as_ref().map(|m| m.manifest.key.clone()).unwrap_or_default();

    // The approved file's path: the fingerprint is recorded over its final bytes.
    let target = p::str(v, "path").map(PathBuf::from).or_else(|| s.path.clone());
    let Some(target) = target else {
        return Err(CmdError::Params(
            "matn.approve: `path` (or a document file already open) is required: the fingerprint is recorded over the final saved bytes".into(),
        ));
    };
    // Refuse to write over a file this session did not open: a mistyped `path`
    // would otherwise destroy an unrelated document, and its replacement bytes
    // would become the approved record. `matn.newVersion` refuses any existing
    // target for the same reason; here the session's own file is the one
    // legitimate overwrite (approving a draft opened from its path, which the
    // promotion below rewrites with the frozen bytes). A directory at the path
    // is not a file (`file_stamp` is `None`): it reaches the write and fails
    // there, as the recovery tests expect.
    if crate::io::file_stamp(&target).is_some() && s.path.as_deref() != Some(target.as_path()) {
        return Err(CmdError::Params(format!(
            "matn.approve: {} already exists and is not this session's document — refusing to overwrite it (open that file and approve it, or choose a new `path`)",
            target.display()
        )));
    }
    // A converted template carries its conversion record beside it, and that
    // record is the gate that travels with the file: an inline manifest, no
    // manifest at all, or a different file could narrow it while the approval
    // recorded the caller's word. Require the record itself (its fingerprint is
    // what the approval will store).
    let record_gate = conversion_record(&target).filter(|(_, expected)| manifest_sha256 != *expected);
    if let Some((record, _)) = record_gate {
        return Err(CmdError::Params(format!(
            "matn.approve: {} carries a conversion record ({}) — approve with that record in `manifestPath` so the recorded gate is the one that travels with the file",
            target.display(),
            record.display()
        )));
    }

    // The office identity first, in ONE transaction: the contract (found or
    // created), its terms and parties, and the attestation number are committed
    // together — never a COUNT(*) read in a separate call, which let two
    // sessions mint the same number. The reference and number are stamped into
    // the document before hashing (the fingerprint covers the bytes that carry
    // them), so they must be allocated before the freeze; the approval row
    // itself is recorded by approve_finish only after the final bytes exist,
    // and a failure there compensates it. A failure before that point leaves at
    // most the deposited contract row — no approval, no frozen document — and
    // the session snapshot below is restored either way.
    let db_path = office_path_opt(s, v).unwrap_or_else(|| office_beside(&target));
    check_office(&db_path, true)?;
    let mut db = office::Office::open(&db_path).map_err(CmdError::Failed)?;
    let ref_key = p::str(v, "contractId").map(str::to_string).or_else(|| s.doc.custom_prop(CONTRACT_ID_PROP).map(str::to_string));
    let effective_type = if ctype.is_empty() { manifest_type } else { ctype };
    let (contract, number) =
        db.prepare_approval(ref_key.as_deref(), &effective_type, value_cents, &parties, revision, &now).map_err(CmdError::Failed)?;
    // Seed the freeze cache for the locator approve_finish is about to stamp,
    // so the approval's own freeze/save steps see the registered-draft verdict
    // instead of re-resolving beside a path this session may not have.
    s.seed_matn_verdict(
        Some(super::protect::MatnLocator { contract: contract.reference.clone(), revision }),
        Some(db_path.clone()),
        super::protect::MatnFreeze::Draft,
    );

    // The recoverable approval protocol (YOU-209): freeze into a pending
    // file beside the final one, hash its on-disk bytes, record the approval
    // in SQLite, and promote the bytes last. Any failure restores the session
    // document exactly as it was before the attempt.
    let pending = pending_path(&target);
    crate::file_access::check_write(&target.to_string_lossy()).map_err(CmdError::Failed)?;
    let snapshot = (s.doc.clone(), s.path.clone(), s.dirty);
    let outcome =
        approve_finish(s, &mut db, &contract, &number, revision, &signer, &now, lock_tags.as_ref(), &target, &pending, &manifest_sha256, &password);
    let (hash, approval) = match outcome {
        Ok(done) => done,
        Err(e) => {
            s.doc = snapshot.0;
            s.path = snapshot.1;
            s.dirty = snapshot.2;
            return Err(e);
        }
    };
    s.path = Some(target.clone());
    s.dirty = false;
    // Freeze by the office record just written — never by a DOCX property
    // (YOU-210, ADR-0004).
    s.seed_matn_verdict(matn_locator(s), Some(db_path.clone()), super::protect::MatnFreeze::Approved);
    let mut out = json!({
        "state": "approved",
        "revision": revision,
        "signer": signer,
        "approvedAt": now,
        "approvalId": approval.number,
        "contractId": contract.reference,
        "sha256": hash,
        "path": target.to_string_lossy().into_owned(),
    });
    if !manifest_sha256.is_empty() {
        out["manifestSha256"] = json!(manifest_sha256);
    }
    // The freeze is password-protected: say so, without echoing a generated
    // password (it is not stored anywhere — a new revision is the way forward).
    out["passwordProtected"] = json!(true);
    Ok(out)
}

/// `matn.newVersion`: from the approved (frozen) state, open the next revision
/// as a **new working copy**. A clone is transformed (protection lifted,
/// attestation cleared, revision + 1, variable controls unlocked), written to
/// the new path (derived `-R{n}` beside the approved file when none is given),
/// and adopted as the session document. The approved original file and its
/// SQLite approval record are never touched: revision N keeps verifying.
fn new_version(s: &mut Session, v: &Value) -> CmdResult {
    // YOU-210: a new revision opens from the office record's approval,
    // resolved against the database this command names (or MATN_OFFICE_PATH /
    // beside the file) — never from a DOCX property.
    match s.matn_freeze(p::str(v, "office")) {
        super::protect::MatnFreeze::Approved => {}
        super::protect::MatnFreeze::Unknown(reason) => {
            return Err(CmdError::Disabled(format!(
                "matn.newVersion: cannot consult the office record ({reason}); pass `office`, set MATN_OFFICE_PATH, or open the document from its folder"
            )));
        }
        _ => {
            return Err(CmdError::Disabled("matn.newVersion: the office record holds no approval for this revision".into()));
        }
    }
    let revision = revision_of(s) + 1;
    let mut next = s.doc.clone();
    let st = &mut next.settings;
    st.protection = None;
    st.protect_formatting = false;
    st.protect_hash.clear();
    unlock_controls(&mut next);
    set_tafqit_fields_locked(&mut next, false);
    // The locator follows the revision; the approval facts stay in the office.
    next.set_custom_prop(REVISION_PROP, &revision.to_string());
    next.remove_custom_prop(STATE_PROP);
    next.remove_custom_prop(APPROVAL_ID_PROP);
    next.remove_custom_prop(SIGNER_PROP);
    next.remove_custom_prop(APPROVED_AT_PROP);
    next.remove_custom_prop(SHA256_PROP);
    next.remove_custom_prop(VARS_PROP);

    let target = p::str(v, "path").map(PathBuf::from).or_else(|| {
        s.path.as_ref().map(|approved| {
            let mut p = approved.clone();
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "contract".into());
            p.set_file_name(format!("{stem}-R{revision}"));
            p.set_extension("docx");
            p
        })
    });
    if let Some(path) = &target {
        if s.path.as_deref() == Some(path.as_path()) {
            return Err(CmdError::Params(
                "matn.newVersion: the new copy must not overwrite the approved original (choose a different `path`)".into(),
            ));
        }
        if crate::io::file_stamp(path).is_some() {
            return Err(CmdError::Params(format!(
                "matn.newVersion: {} already exists — refusing to overwrite it (choose a different `path`)",
                path.display()
            )));
        }
    }
    // An office-linked approved revision must update its record, loudly
    // (YOU-211): open the sidecar before writing anything and propagate
    // every failure. The session adopts the new copy only after the file is
    // written and the transition/audit are recorded; a database failure
    // deletes the just-written copy again, so the session, the R1 file and
    // the database stay consistent.
    let reference = s.doc.custom_prop(CONTRACT_ID_PROP).map(str::to_string);
    let mut linked: Option<(office::Office, i64)> = None;
    if let Some(reference) = &reference {
        let db_path = office_path_opt(s, v).ok_or_else(|| {
            CmdError::Failed(
                "matn.newVersion: this approved revision is linked to an office contract, but no office database path can be resolved (pass `office`, set MATN_OFFICE_PATH, or open the document from a file)"
                    .into(),
            )
        })?;
        check_office(&db_path, true)?;
        if !db_path.is_file() {
            return Err(CmdError::Failed(format!(
                "matn.newVersion: the office database at {} does not exist; refusing to open a new revision without its record update",
                db_path.display()
            )));
        }
        let db = office::Office::open(&db_path)
            .map_err(|e| CmdError::Failed(format!("matn.newVersion: cannot open the office database {}: {e}", db_path.display())))?;
        let contract = db.find_contract(reference).map_err(CmdError::Failed)?.ok_or_else(|| {
            CmdError::Failed(format!(
                "matn.newVersion: office contract {reference} not found in {}; refusing to open a new revision without its record update",
                db_path.display()
            ))
        })?;
        // The new revision starts from the bytes the office approved: a file
        // edited or replaced outside the app must not become the base of
        // revision N+1 while its record still claims the old fingerprint. The
        // check runs before anything is written, so a refusal changes nothing.
        let approved = db.approval_for(contract.id, revision_of(s)).map_err(CmdError::Failed)?.ok_or_else(|| {
            CmdError::Failed(format!(
                "matn.newVersion: the office record holds no approval for revision {} of {}",
                revision_of(s),
                contract.reference
            ))
        })?;
        let approved_file = PathBuf::from(&approved.file_path);
        match file_matches(Some(&approved_file), &approved.sha256) {
            Some(true) => {}
            verdict => {
                let what = if verdict == Some(false) {
                    "no longer matches its recorded fingerprint"
                } else {
                    "cannot be read to confirm its recorded fingerprint"
                };
                return Err(CmdError::Disabled(format!(
                    "matn.newVersion: the approved file at {} {what} — the new revision must start from the approved bytes (restore that file, or open the changed one and approve it as a revision)",
                    approved_file.display()
                )));
            }
        }
        linked = Some((db, contract.id));
    }
    if let Some(path) = &target {
        crate::io::save_path(path, &next).map_err(CmdError::Failed)?;
    }
    // The office follows the reference side hop APPROVED/INDEXED → DRAFTED for a
    // new revision, with its audit event — both propagated, never swallowed.
    if let Some((db, contract_id)) = &mut linked {
        // One transaction for the side hop and its audit event: a failure can no
        // longer leave the transition committed but the event lost (which would
        // strand the retry on DRAFTED → DRAFTED).
        let now = super::now_iso();
        let detail = format!("revision {revision} opened as a new working copy");
        let draft_exists = !s.doc.plain_text(StoryRef::Body).trim().is_empty();
        let recorded = db.transition_tx(
            *contract_id,
            "",
            None,
            &[],
            "",
            "",
            "",
            "",
            "DRAFTED",
            draft_exists,
            None,
            true,
            None,
            Some(("new_revision", detail.as_str())),
            &now,
        );
        if let Err(e) = recorded {
            if let Some(path) = &target {
                let _ = crate::io::remove_file(path);
            }
            return Err(CmdError::Failed(format!(
                "matn.newVersion: the office record could not be updated ({e}); the new copy was not adopted and revision {revision} was not opened"
            )));
        }
    }

    s.doc = next;
    // The adopted copy is a registered draft revision in the same office
    // database (YOU-210): seed the verdict so editing it needs no re-read.
    if s.doc.custom_prop(CONTRACT_ID_PROP).is_some() {
        let db = s.matn_verdict_db();
        let locator = matn_locator(s);
        s.seed_matn_verdict(locator, db, super::protect::MatnFreeze::Draft);
    }
    match &target {
        Some(path) => {
            s.path = Some(path.clone());
            s.dirty = false;
        }
        // No file was written: this document is no longer the approved file, so
        // a plain save must not silently overwrite it.
        None => {
            s.path = None;
            s.dirty = true;
        }
    }
    Ok(json!({
        "state": "drafted",
        "revision": revision,
        "path": target.map(|p| p.to_string_lossy().into_owned()),
    }))
}

/// `matn.status`: the Matn state read back from the document itself — control
/// contents for text variables, field instructions for tafqit ones — plus the
/// variables still showing their placeholder. Nothing is read from a stored
/// copy, so a manual edit followed by save/reopen is reflected exactly.
fn status(s: &mut Session, v: &Value) -> CmdResult {
    let controls = all_control_ranges(&s.doc);
    let mut variables = serde_json::Map::new();
    let mut unfilled: Vec<String> = Vec::new();
    for r in &controls {
        if r.control.showing_placeholder && !unfilled.contains(&r.control.tag) {
            unfilled.push(r.control.tag.clone());
        }
        if variables.contains_key(&r.control.tag) {
            continue;
        }
        let value = match control_field(&s.doc, r) {
            Some((instr, result)) => {
                let fmt = wordcraft_layout::fields::format_switch(&instr);
                json!({
                    "kind": "tafqit",
                    "switch": fmt.and_then(switch_name),
                    "source": field_source(&instr),
                    "display": result,
                })
            }
            None => json!({"kind": "text", "value": s.doc.control_text(r)}),
        };
        variables.insert(r.control.tag.clone(), value);
    }
    // YOU-210 (ADR-0004): state comes from the office database, resolved
    // through the locator (contract + revision) the document carries. The
    // database decides; a DOCX property never does. The verdict is seeded
    // into the session cache so the next mutation freezes (or fails closed)
    // on this same read.
    let locator = matn_locator(s);
    // Cache-aware: an explicit `office` param re-resolves against that
    // database; without one, the verdict this session already resolved (at
    // approval, or beside the document) stands.
    let verdict = s.matn_freeze(p::str(v, "office"));
    let db_used = s.matn_verdict_db();
    let mut out = json!({
        "state": match &verdict {
            super::protect::MatnFreeze::Approved => "approved",
            super::protect::MatnFreeze::Draft | super::protect::MatnFreeze::NotMatn => "drafted",
            super::protect::MatnFreeze::Unknown(_) => "locked",
        },
        "revision": revision_of(s),
        "contractId": locator.as_ref().map(|l| l.contract.clone()),
        "variables": variables,
        "unfilled": unfilled,
        "protection": s.doc.settings.protection,
    });
    match &verdict {
        super::protect::MatnFreeze::Unknown(reason) => {
            out["officeError"] = json!(reason);
            out["stateConsistent"] = json!(false);
            out["warning"] = json!(
                "editing is locked until the office database can be consulted: pass `office`, set MATN_OFFICE_PATH, or open the document from its folder"
            );
        }
        super::protect::MatnFreeze::Approved | super::protect::MatnFreeze::Draft => {
            // The approval facts (signer, attestation number, fingerprint)
            // are read from the office row — never from the document.
            if let (Some(loc), Some(db_path)) = (&locator, &db_used) {
                match approval_details(db_path, loc) {
                    Err(e) => out["officeError"] = json!(e),
                    Ok((contract, approval)) => {
                        out["officeState"] = json!(contract.state);
                        if let Some(approval) = approval {
                            out["approval"] = json!({
                                "number": approval.number,
                                "revision": approval.revision,
                                "sha256": approval.sha256,
                                "manifestSha256": approval.manifest_sha256,
                                "filePath": approval.file_path,
                                "signer": approval.signer,
                                "approvedAt": approval.approved_at,
                            });
                            out["signer"] = json!(approval.signer);
                            out["approvedAt"] = json!(approval.approved_at);
                            out["approvalId"] = json!(approval.number);
                        }
                    }
                }
            }
        }
        super::protect::MatnFreeze::NotMatn => {}
    }
    Ok(out)
}

/// Whether the approved file on disk still hashes to `sha256`: reads the actual
/// file bytes at `path` (the `path` param, else the session's file). `None`
/// when no file can be read.
fn file_matches(path: Option<&PathBuf>, sha256: &str) -> Option<bool> {
    let path = path?;
    let bytes = crate::io::read_file(&path.to_string_lossy()).ok()?;
    Some(sha256_hex(&bytes) == sha256)
}

/// `matn.verify`: compare the **actual file bytes** of the approved document
/// against the fingerprint recorded in the office SQLite sidecar at approval.
/// (An integrity hash, not a legal signature.)
fn verify(s: &mut Session, v: &Value) -> CmdResult {
    let reference = p::str(v, "contractId").map(str::to_string).or_else(|| s.doc.custom_prop(CONTRACT_ID_PROP).map(str::to_string));
    let Some(reference) = reference else {
        return Ok(json!({"valid": false, "reason": "not approved (no matn.contract_id)"}));
    };
    let revision = v.get("revision").and_then(Value::as_i64).unwrap_or_else(|| revision_of(s));
    let Some(db_path) = office_path_opt(s, v) else {
        return Ok(json!({"valid": false, "reason": "no office database configured", "contractId": reference, "revision": revision}));
    };
    if let Err(e) = crate::file_access::check_read(&db_path.to_string_lossy()) {
        return Ok(json!({
            "valid": false,
            "reason": format!("the office database is outside the automation roots: {e}"),
            "contractId": reference,
            "revision": revision,
        }));
    }
    let db = match office::Office::open_existing(&db_path) {
        Ok(db) => db,
        Err(e) => return Ok(json!({"valid": false, "reason": e, "contractId": reference, "revision": revision})),
    };
    let contract = match db.find_contract(&reference) {
        Ok(Some(c)) => c,
        Ok(None) => {
            return Ok(json!({"valid": false, "reason": "unknown contract in the office database", "contractId": reference, "revision": revision}));
        }
        Err(e) => return Ok(json!({"valid": false, "reason": e, "contractId": reference, "revision": revision})),
    };
    let approval = match db.approval_for(contract.id, revision) {
        Ok(Some(a)) => a,
        Ok(None) => {
            return Ok(json!({
                "valid": false,
                "reason": format!("no approval record for revision {revision}"),
                "contractId": contract.reference,
                "revision": revision,
            }));
        }
        Err(e) => return Ok(json!({"valid": false, "reason": e, "contractId": reference, "revision": revision})),
    };
    let path = p::str(v, "path").map(PathBuf::from).or_else(|| s.path.clone()).filter(|p| !p.as_os_str().is_empty());
    let Some(path) = path else {
        // Never substitute the in-memory document for the stored approved file:
        // hashing a fresh serialization and reporting the recorded file's path
        // could call a tampered-on-disk file valid. No file, no verdict.
        return Ok(json!({
            "valid": false,
            "reason": "no file to verify: pass `path` or open the approved document from its file",
            "source": "none",
            "stored": approval.sha256,
            "contractId": contract.reference,
            "revision": revision,
        }));
    };
    let computed = match crate::io::read_file(&path.to_string_lossy()) {
        Ok(bytes) => sha256_hex(&bytes),
        Err(e) => {
            return Ok(json!({
                "valid": false,
                "reason": format!("cannot read {}: {e}", path.display()),
                "stored": approval.sha256,
                "contractId": contract.reference,
                "revision": revision,
            }));
        }
    };
    Ok(json!({
        "valid": computed == approval.sha256,
        "stored": approval.sha256,
        "computed": computed,
        "manifestSha256": approval.manifest_sha256,
        "source": "file",
        "approvalId": approval.number,
        "contractId": contract.reference,
        "revision": revision,
        "path": path.to_string_lossy().into_owned(),
    }))
}

/// `matn.contract`: deposit a new contract in the office sidecar (state
/// `DEPOSIT`), with its type, authorized value and parties when given.
fn contract_create(s: &mut Session, v: &Value) -> CmdResult {
    let mut db = office::Office::open(&office_required(s, v, "matn.contract", true)?).map_err(CmdError::Failed)?;
    let ctype = p::str(v, "type").unwrap_or("");
    let value_cents = value_cents_param(v)?;
    let parties = parse_parties(v)?;
    let reference = p::str(v, "ref").or_else(|| p::str(v, "contractId"));
    let contract = db.create_contract(reference, ctype, value_cents, &parties, &super::now_iso()).map_err(CmdError::Failed)?;
    Ok(contract_json(&contract))
}

/// `matn.transition`: move a contract along the nine-state lifecycle, applying
/// the params (type, value, parties, integration refs) and enforcing the
/// reference gate of the target state. Pure with respect to the document: the
/// export gate hashes the approved file; the draft gate reads the session body.
/// It moves the register forward only (`DEPOSIT → DRAFTED` needs a saved draft):
/// the hop back to `DRAFTED` from `APPROVED`/`INDEXED` is the new-revision step
/// and belongs to `matn.newVersion`, which also clones the document and bumps
/// its revision.
fn transition(s: &mut Session, v: &Value) -> CmdResult {
    let key = match v.get("contractId") {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err(CmdError::Params("`contractId` (string) is required".into())),
    };
    let to = p::req_str(v, "to")?;
    let parties = parse_parties(v)?;
    let value_cents = value_cents_param(v)?;
    let mut db = office::Office::open(&office_required(s, v, "matn.transition", true)?).map_err(CmdError::Failed)?;
    let contract =
        db.find_contract(&key).map_err(CmdError::Failed)?.ok_or_else(|| CmdError::Failed(format!("matn.transition: unknown contract {key:?}")))?;
    // The revision of the document this session holds, when it names *this*
    // contract: the record a target state may follow is the one for that
    // revision, not an older one a `matn.newVersion` left behind (ADR-0004). A
    // session with no document, or one linked to another contract, passes
    // `None` and the office is held to the record it has.
    let current_revision = matn_locator(s).filter(|l| l.contract == contract.reference).map(|l| l.revision);
    // The export gate hashes the approved file (read-only checks, before the
    // transaction); the draft gate reads the session body. Both are pure reads.
    // The file may be any approved revision's — an older session driving the
    // register exports the release it was reopened for — so the fingerprint
    // comes from the latest record, while the gate still requires the caller's
    // own revision to be approved.
    let hash_valid = if to.eq_ignore_ascii_case("EXPORTED") {
        match db.latest_approval(contract.id).map_err(CmdError::Failed)? {
            Some(approval) => {
                let path = p::str(v, "path").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
                let path = path.or_else(|| s.path.clone()).filter(|p| !p.as_os_str().is_empty());
                let path = path.or_else(|| if approval.file_path.is_empty() { None } else { Some(PathBuf::from(&approval.file_path)) });
                file_matches(path.as_ref(), &approval.sha256)
            }
            None => None,
        }
    } else {
        None
    };
    let draft_exists = !s.doc.plain_text(StoryRef::Body).trim().is_empty();
    // Params, gate and state move commit together: a refused transition leaves
    // the contract row (type, value, parties, refs) exactly as it was.
    let updated = db
        .transition_tx(
            contract.id,
            p::str(v, "type").unwrap_or(""),
            value_cents,
            &parties,
            p::str(v, "registrationRef").unwrap_or(""),
            p::str(v, "publicationRef").unwrap_or(""),
            p::str(v, "deliveryRef").unwrap_or(""),
            p::str(v, "archiveRef").unwrap_or(""),
            to,
            draft_exists,
            hash_valid,
            false,
            current_revision,
            None,
            &super::now_iso(),
        )
        .map_err(CmdError::Failed)?;
    Ok(contract_json(&updated))
}

/// `matn.officeStatus`: a contract with its parties, approvals and audit trail,
/// or every contract in the sidecar.
fn office_status(s: &mut Session, v: &Value) -> CmdResult {
    let db = office::Office::open_existing(&office_required(s, v, "matn.officeStatus", false)?).map_err(CmdError::Failed)?;
    let key_param = match v.get("contractId") {
        Some(Value::String(x)) => Some(x.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    match key_param {
        Some(key) => {
            let contract = db
                .find_contract(&key)
                .map_err(CmdError::Failed)?
                .ok_or_else(|| CmdError::Failed(format!("matn.officeStatus: unknown contract {key:?}")))?;
            let parties: Vec<Value> =
                db.parties(contract.id).map_err(CmdError::Failed)?.into_iter().map(|p| json!({"name": p.name, "role": p.role})).collect();
            let approvals: Vec<Value> = db.approvals(contract.id).map_err(CmdError::Failed)?.iter().map(approval_json).collect();
            let audit: Vec<Value> = db
                .audit_trail(contract.id, 50)
                .map_err(CmdError::Failed)?
                .into_iter()
                .map(|a| json!({"event": a.event, "detail": a.detail, "at": a.at}))
                .collect();
            Ok(json!({"contract": contract_json(&contract), "parties": parties, "approvals": approvals, "audit": audit}))
        }
        _ => {
            let contracts: Vec<Value> = db.contracts().map_err(CmdError::Failed)?.iter().map(contract_json).collect();
            Ok(json!({"contracts": contracts, "count": contracts.len()}))
        }
    }
}

/// SHA-256 (FIPS 180-4) over `data`, lowercase hex — the `sha2` crate, the same
/// digest implementation the rest of the engine's formats use. (Attestation
/// timestamps come from [`super::now_iso`]; no hand-rolled calendar or digest
/// code lives here.)
fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    use serde_json::{Value, json};
    use wordcraft_doc::{Document, StoryRef};

    use super::*;
    use crate::Session;

    const AMOUNT_WORDS: &str = "خمسة آلاف وثمانمائة وثمانية وثمانون دينار جزائري وأربعة وستون سنتيم (5,888.64 دج)";
    const DATE_WORDS: &str = "الرابع مارس عام ألفان وستة وعشرون (2026-03-04)";
    const YEAR_WORDS: &str = "ألفان وستة وعشرون (2026)";
    const TEST_NAME: &str = "أحمد بن يوسف";
    const TEST_SIGNER: &str = "الأستاذ محمد";

    fn tmp_dir(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("matn-v3-test-{}-{tag}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn run(s: &mut Session, id: &str, v: Value) -> Value {
        s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn body_text(s: &Session) -> String {
        s.doc.plain_text(StoryRef::Body)
    }

    /// A small act form: amount, name and date variables in body order. The caret
    /// steps past each control (document end) before the next label is typed.
    fn session_with_form() -> Session {
        let mut s = Session::new(Document::new());
        run(&mut s, "text.insert", json!({"text": "amount: "}));
        run(&mut s, "developer.plainText", json!({"tag": "amount"}));
        run(&mut s, "caret.docEnd", json!({}));
        run(&mut s, "text.insert", json!({"text": ", name: "}));
        run(&mut s, "developer.plainText", json!({"tag": "name"}));
        run(&mut s, "caret.docEnd", json!({}));
        run(&mut s, "text.insert", json!({"text": ", date: "}));
        run(&mut s, "developer.plainText", json!({"tag": "date"}));
        run(&mut s, "caret.docEnd", json!({}));
        run(&mut s, "text.insert", json!({"text": "."}));
        s
    }

    fn filled_form() -> Session {
        let mut s = session_with_form();
        run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": "5888.64"}));
        run(&mut s, "matn.fill", json!({"tag": "name", "value": TEST_NAME}));
        run(&mut s, "matn.setAmount", json!({"tag": "date", "value": "2026-03-04", "kind": "date"}));
        s
    }

    /// Approve a filled form into `dir`, returning the approval result.
    fn approve_form(s: &mut Session, dir: &Path) -> Value {
        run(
            s,
            "matn.approve",
            json!({
                "signer": TEST_SIGNER,
                "office": dir.join("office.sqlite3"),
                "path": dir.join("contract.docx"),
                "type": "acte",
                "value": "5888.64",
                "parties": [{"name": TEST_NAME, "role": "طرف أول"}],
            }),
        )
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(sha256_hex(&vec![b'a'; 1_000_000]), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    }

    #[test]
    fn now_iso_is_rfc3339_utc() {
        // The shared clock ([`crate::cmd::now_iso`]): second-precision UTC with a
        // `Z` suffix, the shape the office timestamps and attestation years parse.
        let now = crate::cmd::now_iso();
        assert_eq!(now.len(), 20, "{now}");
        assert!(now.ends_with('Z'), "{now}");
        assert!(chrono::NaiveDateTime::parse_from_str(&now, "%Y-%m-%dT%H:%M:%SZ").is_ok(), "{now}");
    }

    #[test]
    fn matn_save_is_deterministic() {
        let mut s = filled_form();
        let first = save_docx(&s.doc).unwrap();
        let second = save_docx(&s.doc).unwrap();
        assert_eq!(first, second);
        run(&mut s, "text.insert", json!({"text": " "}));
        let third = save_docx(&s.doc).unwrap();
        assert_ne!(sha256_hex(&first), sha256_hex(&third));
    }

    #[test]
    fn matn_end_to_end() {
        let dir = tmp_dir("e2e");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("contract.docx");
        let r2_path = dir.join("contract-R2.docx");
        let mut s = session_with_form();
        let r = run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": "5888.64"}));
        assert_eq!(r["source"], "5888.64");
        assert_eq!(r["instr"], "=5888.64 \\* MatnAmount");
        assert_eq!(r["display"], AMOUNT_WORDS);
        assert_eq!(r["filled"], 1);
        run(&mut s, "matn.fill", json!({"tag": "name", "value": TEST_NAME}));
        let r = run(&mut s, "matn.setAmount", json!({"tag": "date", "value": "2026-03-04", "kind": "date"}));
        assert_eq!(r["source"], "20260304");
        assert_eq!(r["display"], DATE_WORDS);

        // One source of truth: no matn.vars duplicate is ever written.
        assert!(s.doc.custom_prop("matn.vars").is_none());
        let st = run(&mut s, "matn.status", json!({}));
        assert_eq!(st["state"], "drafted");
        assert_eq!(st["variables"]["amount"]["kind"], "tafqit");
        assert_eq!(st["variables"]["amount"]["source"], "5888.64");
        assert_eq!(st["variables"]["amount"]["display"], AMOUNT_WORDS);
        assert_eq!(st["variables"]["date"]["source"], "20260304");
        assert_eq!(st["variables"]["name"], json!({"kind": "text", "value": TEST_NAME}));
        assert!(st["unfilled"].as_array().is_some_and(|a| a.is_empty()));
        let body = body_text(&s);
        assert!(body.contains(AMOUNT_WORDS), "body: {body}");
        assert!(body.contains(TEST_NAME), "body: {body}");
        assert!(body.contains(DATE_WORDS), "body: {body}");

        let ap = approve_form(&mut s, &dir);
        assert_eq!(ap["state"], "approved");
        assert_eq!(ap["revision"], 1);
        assert_eq!(ap["signer"], TEST_SIGNER);
        assert_eq!(ap["sha256"].as_str().unwrap().len(), 64);
        assert!(ap["approvalId"].as_str().unwrap().starts_with("ATT-"), "approvalId: {ap}");
        assert!(!ap["contractId"].as_str().unwrap().is_empty());
        // The fingerprint is external: the document never carries its own hash.
        assert!(s.doc.custom_prop("matn.sha256").is_none());
        assert_eq!(s.doc.settings.protection.as_deref(), Some("readOnly"));
        let r1_bytes = std::fs::read(&docx).expect("approved file written");
        assert_eq!(sha256_hex(&r1_bytes), ap["sha256"].as_str().unwrap(), "hash is over the final file bytes");

        // Frozen centrally in Session: edits, fills, undo/redo and unprotect refuse.
        let frozen = body_text(&s);
        assert!(s.run("text.insert", &json!({"text": "X"})).is_err());
        assert!(s.run("matn.fill", &json!({"tag": "name", "value": "Y"})).is_err());
        assert!(s.run("matn.setAmount", &json!({"tag": "amount", "value": "1"})).is_err());
        assert!(s.run("edit.undo", &json!({})).is_err());
        assert!(s.run("edit.redo", &json!({})).is_err());
        assert!(s.run("review.restrict", &json!({"stop": true})).is_err());
        assert_eq!(body_text(&s), frozen);

        let v = run(&mut s, "matn.verify", json!({"office": office}));
        assert_eq!(v["valid"], true);
        assert_eq!(v["stored"], ap["sha256"]);

        // Saving the approved document writes the same bytes (no restamp).
        run(&mut s, "file.save", json!({}));
        assert_eq!(std::fs::read(&docx).unwrap(), r1_bytes);
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office}))["valid"], true);

        // New version: a new working copy; the approved original is untouched.
        let nv = run(&mut s, "matn.newVersion", json!({"office": office, "path": r2_path}));
        assert_eq!(nv["state"], "drafted");
        assert_eq!(nv["revision"], 2);
        assert!(s.doc.settings.protection.is_none());
        assert_eq!(std::fs::read(&docx).unwrap(), r1_bytes, "R1 file must not change");
        assert!(r2_path.is_file(), "R2 working copy written");
        run(&mut s, "text.insert", json!({"text": "!"}));
        let st = run(&mut s, "matn.status", json!({"office": office}));
        assert_eq!(st["state"], "drafted");
        assert_eq!(st["revision"], 2);
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office}))["valid"], false, "no approval for revision 2 yet");
        let v1 = run(&mut s, "matn.verify", json!({"office": office, "revision": 1, "path": docx}));
        assert_eq!(v1["valid"], true, "R1 still verifies from the R2 session: {v1}");

        // The office row followed the new revision to DRAFTED (loudly recorded);
        // approving R2 moves it back to APPROVED before indexing may proceed.
        let ap2 = run(
            &mut s,
            "matn.approve",
            json!({
                "signer": TEST_SIGNER,
                "office": office,
                "path": r2_path,
                "type": "acte",
                "value": "5888.64",
                "parties": [{"name": TEST_NAME, "role": "طرف أول"}],
            }),
        );
        assert_eq!(ap2["revision"], 2);
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office}))["valid"], true);

        // Reopened R1: still approved, still verifies, lifecycle gates advance.
        let doc = crate::io::open_bytes("contract.docx", &r1_bytes).expect("reopen R1");
        let mut s1 = Session::new(doc);
        // YOU-210: a bare reopened file names no office database and fails
        // closed; naming the office resolves the R1 approval from its record.
        assert_eq!(run(&mut s1, "matn.status", json!({}))["state"], "locked");
        assert_eq!(run(&mut s1, "matn.status", json!({"office": office}))["state"], "approved");
        assert_eq!(run(&mut s1, "matn.verify", json!({"office": office, "path": docx}))["valid"], true);
        let t = run(&mut s1, "matn.transition", json!({"office": office, "contractId": ap["contractId"], "to": "INDEXED"}));
        assert_eq!(t["state"], "INDEXED");
        let t = run(&mut s1, "matn.transition", json!({"office": office, "contractId": ap["contractId"], "to": "EXPORTED", "path": r2_path}));
        assert_eq!(t["state"], "EXPORTED");
        assert!(s1.run("matn.transition", &json!({"office": office, "contractId": ap["contractId"], "to": "REGISTERED"})).is_err());
        let t = run(
            &mut s1,
            "matn.transition",
            json!({"office": office, "contractId": ap["contractId"], "to": "REGISTERED", "registrationRef": "REG-2026-1"}),
        );
        assert_eq!(t["state"], "REGISTERED");
        assert!(
            s1.run("matn.transition", &json!({"office": office, "contractId": ap["contractId"], "to": "ARCHIVED"})).is_err(),
            "skipping states is invalid"
        );
    }

    #[test]
    fn matn_approve_refuses_unfilled() {
        let dir = tmp_dir("unfilled");
        let mut s = session_with_form();
        run(&mut s, "matn.fill", json!({"tag": "name", "value": TEST_NAME}));
        let err = s.run("matn.approve", &json!({"office": dir.join("office.sqlite3"), "path": dir.join("c.docx")})).unwrap_err();
        assert!(err.to_string().contains("unfilled variables: amount, date"), "err: {err}");
        assert!(s.doc.settings.protection.is_none());
        let st = run(&mut s, "matn.status", json!({}));
        assert_eq!(st["state"], "drafted");
        assert_eq!(st["unfilled"], json!(["amount", "date"]));
    }

    #[test]
    fn matn_verify_detects_tampering() {
        let dir = tmp_dir("tamper");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("contract.docx");
        let mut s = filled_form();
        let ap = approve_form(&mut s, &dir);
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office}))["valid"], true);
        // Tamper with the approved file bytes behind the attestation's back.
        let tampered = dir.join("tampered.docx");
        let mut bytes = std::fs::read(&docx).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xFF;
        std::fs::write(&tampered, &bytes).unwrap();
        let mut s2 = Session::new(s.doc.clone());
        let v = run(&mut s2, "matn.verify", json!({"office": office, "path": tampered}));
        assert_eq!(v["valid"], false);
        assert_eq!(v["stored"], ap["sha256"]);
        assert_eq!(run(&mut s2, "matn.verify", json!({"office": office, "path": docx}))["valid"], true);
    }

    #[test]
    fn matn_fill_repeats_tag() {
        let mut s = Session::new(Document::new());
        run(&mut s, "text.insert", json!({"text": "a: "}));
        run(&mut s, "developer.plainText", json!({"tag": "x"}));
        run(&mut s, "caret.docEnd", json!({}));
        run(&mut s, "text.insert", json!({"text": " b: "}));
        run(&mut s, "developer.plainText", json!({"tag": "x"}));
        run(&mut s, "caret.docEnd", json!({}));
        let r = run(&mut s, "matn.fill", json!({"tag": "x", "value": "filled-value"}));
        assert_eq!(r["filled"], 2);
        assert_eq!(body_text(&s).matches("filled-value").count(), 2);
        assert!(no_placeholder_showing(&s));
        // Status reads both occurrences' shared value from the document itself.
        let st = run(&mut s, "matn.status", json!({}));
        assert_eq!(st["variables"]["x"]["value"], "filled-value");
    }

    fn no_placeholder_showing(s: &Session) -> bool {
        all_control_ranges(&s.doc).into_iter().all(|r| !r.control.showing_placeholder)
    }

    /// YOU-209: if the SQLite record cannot be written after the document bytes
    /// exist, no final approved-labelled file may be exposed — only the pending
    /// file beside it — and the session must not be left stamped approved.
    #[test]
    fn approve_db_failure_leaves_no_final_file() {
        let dir = tmp_dir("approve-db-fail");
        let office = dir.join("office.sqlite3");
        let mut s1 = filled_form();
        let ap = approve_form(&mut s1, &dir);
        let contract_id = ap["contractId"].as_str().unwrap().to_string();

        // A second approval of the same contract+revision must fail on the
        // UNIQUE(contract_id, revision) record — after its bytes are written.
        let mut s2 = filled_form();
        let second = dir.join("second.docx");
        let pending = dir.join("second.pending.docx");
        let err = s2
            .run(
                "matn.approve",
                &json!({
                    "signer": TEST_SIGNER,
                    "office": office,
                    "path": second,
                    "contractId": contract_id,
                    "type": "acte",
                    "value": "5888.64",
                    "parties": [{"name": TEST_NAME, "role": "طرف أول"}],
                }),
            )
            .unwrap_err();
        assert!(err.to_string().contains("second.pending.docx"), "err names the pending file: {err}");
        assert!(!second.exists(), "no final approved-labelled file without a record");
        assert!(pending.is_file(), "the pending file is kept for recovery");
        // The session is not left stamped approved/frozen by the failed attempt.
        assert_eq!(run(&mut s2, "matn.status", json!({}))["state"], "drafted");
        assert!(s2.doc.settings.protection.is_none());
        // The first approval still verifies.
        assert_eq!(run(&mut s1, "matn.verify", json!({"office": office}))["valid"], true);
    }

    /// A `path` that already holds someone else's file is never overwritten: the
    /// approved bytes would replace an unrelated document and become the record.
    #[test]
    fn approve_refuses_to_overwrite_a_file_it_did_not_open() {
        let dir = tmp_dir("approve-overwrite");
        let office = dir.join("office.sqlite3");
        let occupied = dir.join("another-contract.docx");
        std::fs::write(&occupied, b"another contract").unwrap();
        let mut s = filled_form();
        let err = s.run("matn.approve", &json!({"signer": TEST_SIGNER, "office": office, "path": occupied})).unwrap_err();
        assert!(err.to_string().contains("refusing to overwrite"), "{err}");
        assert_eq!(std::fs::read(&occupied).unwrap(), b"another contract", "the existing file is untouched");
        // The session's own file stays the one legitimate overwrite even though it exists.
        let mut s2 = filled_form();
        let own = dir.join("own.docx");
        s2.path = Some(own.clone());
        std::fs::write(&own, b"an earlier save of this session").unwrap();
        let params = json!({"signer": TEST_SIGNER, "office": office, "path": own});
        let ok = run(&mut s2, "matn.approve", params);
        assert_eq!(ok["state"], "approved");
    }

    /// YOU-209: a DOCX write failure leaves no approval record behind.
    #[test]
    fn approve_write_failure_leaves_no_approval_row() {
        let dir = tmp_dir("approve-write-fail");
        let office = dir.join("office.sqlite3");
        // The approved path is an existing directory: writing it must fail.
        let target = dir.join("blocked.docx");
        std::fs::create_dir(&target).unwrap();
        let mut s = filled_form();
        let err = s
            .run(
                "matn.approve",
                &json!({
                    "signer": TEST_SIGNER,
                    "office": office,
                    "path": target,
                    "type": "acte",
                    "value": "5888.64",
                    "parties": [{"name": TEST_NAME, "role": "طرف أول"}],
                }),
            )
            .unwrap_err();
        assert!(!err.to_string().trim().is_empty(), "err: {err}");
        // No approval record may exist for the contract the attempt created.
        let db = office::Office::open_existing(&office).expect("office db");
        let contracts = db.contracts().expect("contracts");
        assert_eq!(contracts.len(), 1);
        assert!(db.approvals(contracts[0].id).expect("approvals").is_empty(), "no approval row after a write failure");
        assert_eq!(run(&mut s, "matn.status", json!({}))["state"], "drafted");
        assert!(s.doc.settings.protection.is_none());
    }

    /// YOU-209 happy path: the pending file is promoted and removed; the hash
    /// matches the final bytes on disk.
    #[test]
    fn approve_promotes_pending_file() {
        let dir = tmp_dir("approve-promote");
        let mut s = filled_form();
        let ap = approve_form(&mut s, &dir);
        let docx = dir.join("contract.docx");
        assert!(docx.is_file());
        assert!(!dir.join("contract.pending.docx").exists(), "pending file must not survive a successful approval");
        let bytes = std::fs::read(&docx).unwrap();
        assert_eq!(sha256_hex(&bytes), ap["sha256"].as_str().unwrap());
    }

    /// YOU-211: newVersion refuses any existing file at the chosen R2 path.
    #[test]
    fn new_version_refuses_existing_target() {
        let dir = tmp_dir("newver-exists");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        let r1 = std::fs::read(dir.join("contract.docx")).unwrap();
        let occupied = dir.join("occupied.docx");
        std::fs::write(&occupied, b"keep me").unwrap();
        let err = s.run("matn.newVersion", &json!({"office": office, "path": occupied})).unwrap_err();
        assert!(err.to_string().contains("occupied.docx"), "err: {err}");
        assert_eq!(std::fs::read(&occupied).unwrap(), b"keep me", "existing file must not be overwritten");
        assert_eq!(std::fs::read(dir.join("contract.docx")).unwrap(), r1, "R1 unchanged");
        assert_eq!(run(&mut s, "matn.status", json!({}))["state"], "approved");
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office}))["valid"], true);
    }

    /// YOU-211: when the office-linked database cannot be updated, newVersion
    /// fails loudly and changes nothing: session, R1 file, no orphan R2 file.
    #[test]
    fn new_version_db_failure_keeps_session_and_r1() {
        let dir = tmp_dir("newver-db-fail");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        let r1_path = dir.join("contract.docx");
        let r1 = std::fs::read(&r1_path).unwrap();
        // Sabotage the sidecar: a directory where the database file was.
        std::fs::rename(&office, dir.join("office-backup.sqlite3")).unwrap();
        std::fs::create_dir(&office).unwrap();
        let r2 = dir.join("contract-R2.docx");
        let err = s.run("matn.newVersion", &json!({"office": office, "path": r2})).unwrap_err();
        assert!(err.to_string().contains("office"), "err explains the office failure: {err}");
        assert_eq!(run(&mut s, "matn.status", json!({}))["state"], "approved");
        assert!(!r2.exists(), "no orphan R2 file left behind");
        assert_eq!(std::fs::read(&r1_path).unwrap(), r1, "R1 bytes unchanged");
    }

    /// YOU-211 happy path: the office row moves to DRAFTED with a new_revision
    /// audit event, and R1 still verifies.
    #[test]
    fn new_version_records_drafted_and_audit_event() {
        let dir = tmp_dir("newver-audit");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        let ap = approve_form(&mut s, &dir);
        let r2 = dir.join("contract-R2.docx");
        run(&mut s, "matn.newVersion", json!({"office": office, "path": r2}));
        let db = office::Office::open_existing(&office).expect("office db");
        let contract = db.find_contract(ap["contractId"].as_str().unwrap()).expect("find").expect("contract");
        assert_eq!(contract.state, "DRAFTED");
        let trail = db.audit_trail(contract.id, 50).expect("audit trail");
        assert!(trail.iter().any(|r| r.event == "new_revision"), "audit trail must record new_revision");
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office, "revision": 1, "path": dir.join("contract.docx")}))["valid"], true);
    }

    /// Manifest gate: a control the manifest does not declare refuses approval
    /// (template/document mismatch), instead of being silently ignored.
    #[test]
    fn approve_manifest_rejects_undeclared_control() {
        let dir = tmp_dir("manifest-extra");
        let mut s = filled_form();
        run(&mut s, "caret.docEnd", json!({}));
        run(&mut s, "text.insert", json!({"text": " extra: "}));
        run(&mut s, "developer.plainText", json!({"tag": "extra"}));
        run(&mut s, "matn.fill", json!({"tag": "extra", "value": "undeclared"}));
        // A declared structural control is allowed beside the variables.
        run(&mut s, "caret.docEnd", json!({}));
        run(&mut s, "text.insert", json!({"text": " clauses: "}));
        run(&mut s, "developer.plainText", json!({"tag": "clauses"}));
        run(&mut s, "matn.fill", json!({"tag": "clauses", "value": "declared structure"}));
        let manifest = json!({
            "key": "t",
            "structures": [{"tag": "clauses", "becomes": "richTextBlock"}],
            "variables": [
                {"tag": "amount", "kind": "amount", "mandatory": true},
                {"tag": "name", "kind": "text", "mandatory": true},
                {"tag": "date", "kind": "date", "mandatory": true},
            ],
        });
        let err = s
            .run(
                "matn.approve",
                &json!({
                    "signer": TEST_SIGNER,
                    "office": dir.join("office.sqlite3"),
                    "path": dir.join("c.docx"),
                    "manifest": manifest,
                }),
            )
            .unwrap_err();
        assert!(err.to_string().contains("extra"), "err names the undeclared control: {err}");
        assert_eq!(run(&mut s, "matn.status", json!({}))["state"], "drafted");
    }

    /// Does the document's protection hash accept `password`?
    fn password_accepted(hash: &[(String, String)], password: &str) -> bool {
        matches!(wordcraft_docx::check_protection_password(hash, password), wordcraft_docx::PasswordCheck::Correct)
    }

    /// The freeze is Restrict Editing **with a password**: Word asks for it
    /// before it will lift the protection, so the approved file cannot be
    /// unlocked by whoever merely opens it.
    #[test]
    fn approve_protects_the_frozen_file_with_a_password() {
        let dir = tmp_dir("approve-password");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("contract.docx");
        let mut s = filled_form();
        let ap = run(&mut s, "matn.approve", json!({"signer": TEST_SIGNER, "office": office, "path": docx, "password": "Matn-2026!"}));
        assert_eq!(ap["passwordProtected"], true);
        assert_eq!(s.doc.settings.protection.as_deref(), Some("readOnly"));
        assert!(password_accepted(&s.doc.settings.protect_hash, "Matn-2026!"), "the freeze takes the given password");
        // The bytes on disk carry the same hash: reopening the frozen file keeps it locked.
        let bytes = std::fs::read(&docx).unwrap();
        let doc = crate::io::open_bytes("contract.docx", &bytes).expect("reopen the approved file");
        assert_eq!(doc.settings.protection.as_deref(), Some("readOnly"));
        assert!(password_accepted(&doc.settings.protect_hash, "Matn-2026!"), "the saved file keeps the password");
        assert!(!password_accepted(&doc.settings.protect_hash, "Matn-2025!"), "a wrong password is refused");
    }

    /// Without a `password` the freeze still gets one, generated and never
    /// stored: the approved file cannot be unprotected, and the way forward is a
    /// new revision — the fingerprint of the bytes stays valid either way.
    #[test]
    fn approve_generates_a_freeze_password_when_none_is_given() {
        let dir = tmp_dir("approve-generated-password");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("contract.docx");
        let mut s = filled_form();
        let ap = approve_form(&mut s, &dir);
        assert_eq!(ap["passwordProtected"], true);
        assert!(!s.doc.settings.protect_hash.is_empty(), "the freeze carries a password hash");
        assert!(!password_accepted(&s.doc.settings.protect_hash, ""), "an empty password must not lift it");
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office, "path": docx}))["valid"], true, "the password changes no fingerprint");
    }

    /// The new revision starts from the approved bytes: a file edited outside the
    /// app is refused as a base, loudly, and nothing is written.
    #[test]
    fn new_version_refuses_a_tampered_approved_file() {
        let dir = tmp_dir("newver-tampered");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        let r1 = dir.join("contract.docx");
        let mut tampered = std::fs::read(&r1).unwrap();
        tampered.push(b' ');
        std::fs::write(&r1, &tampered).unwrap();
        let r2 = dir.join("contract-R2.docx");
        let err = s.run("matn.newVersion", &json!({"office": office, "path": r2})).unwrap_err();
        assert!(err.to_string().contains("recorded fingerprint"), "err: {err}");
        assert!(!r2.exists(), "no copy is written from unapproved bytes");
        assert_eq!(run(&mut s, "matn.status", json!({}))["state"], "approved");
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office, "path": r1}))["valid"], false, "the tampered file no longer verifies");
    }

    /// A missing approved file is not a base either: its fingerprint cannot be
    /// confirmed, so the revision is refused instead of derived from guesswork.
    #[test]
    fn new_version_refuses_a_missing_approved_file() {
        let dir = tmp_dir("newver-missing");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        std::fs::remove_file(dir.join("contract.docx")).unwrap();
        let r2 = dir.join("contract-R2.docx");
        let err = s.run("matn.newVersion", &json!({"office": office, "path": r2})).unwrap_err();
        assert!(err.to_string().contains("cannot be read"), "err: {err}");
        assert!(!r2.exists(), "nothing is written when the base cannot be confirmed");
        assert_eq!(run(&mut s, "matn.status", json!({}))["state"], "approved");
    }

    /// The hop back to `DRAFTED` is the new-revision step, not an office edit:
    /// letting `matn.transition` take it would rewind a register entry while the
    /// approved bytes and their record stay frozen and valid — and the next
    /// `to: "APPROVED"` would then be satisfied by the old revision's record.
    #[test]
    fn transition_cannot_rewind_an_approved_contract_to_drafted() {
        let dir = tmp_dir("transition-drafted-hop");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        let ap = approve_form(&mut s, &dir);
        let contract = ap["contractId"].as_str().unwrap().to_string();
        let params = json!({"office": office, "contractId": contract, "to": "DRAFTED"});
        let err = s.run("matn.transition", &params).unwrap_err();
        assert!(err.to_string().contains("matn.newVersion"), "err: {err}");
        let status = run(&mut s, "matn.officeStatus", json!({"office": office, "contractId": contract}));
        assert_eq!(status["contract"]["state"], "APPROVED", "the row did not move");
        let audit = status["audit"].as_array().unwrap();
        let events: Vec<&str> = audit.iter().map(|a| a["event"].as_str().unwrap()).collect();
        assert!(!events.contains(&"transition"), "no transition event was written: {events:?}");
    }

    /// Revision 2 is not approved by revision 1's record (ADR-0004): after
    /// `matn.newVersion` the row is DRAFTED while revision 1's approval stays
    /// frozen and valid, so a bare `matn.transition` to `APPROVED` would mark the
    /// new revision approved with nothing approved at it — the row would claim a
    /// freeze over bytes nobody signed, and everything downstream of APPROVED
    /// would follow it.
    #[test]
    fn transition_needs_the_record_for_the_documents_own_revision() {
        let dir = tmp_dir("transition-stale-record");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        let ap = approve_form(&mut s, &dir);
        let contract = ap["contractId"].as_str().unwrap().to_string();
        // Revision 2: the row hops back to DRAFTED, revision 1's record stays.
        let r2 = dir.join("contract-R2.docx");
        let nv = run(&mut s, "matn.newVersion", json!({"office": office, "path": r2}));
        assert_eq!(nv["revision"], 2);

        let params = json!({"office": office, "contractId": contract, "to": "APPROVED"});
        let err = s.run("matn.transition", &params).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("المراجعة 2 غير معتمدة"), "err: {text}");
        assert!(text.contains("آخر اعتماد مسجّل للمراجعة 1"), "the refusal names the record it will not lean on: {text}");
        let st = run(&mut s, "matn.officeStatus", json!({"office": office, "contractId": contract}));
        assert_eq!(st["contract"]["state"], "DRAFTED", "the row did not move");

        // And the state machine does not let the caller walk around it: from
        // DRAFTED the only legal next state is APPROVED.
        let params = json!({"office": office, "contractId": contract, "to": "INDEXED"});
        let err = s.run("matn.transition", &params).unwrap_err();
        assert!(err.to_string().contains("invalid transition DRAFTED → INDEXED"), "err: {err}");

        // With revision 2 approved, the row may follow — and only then.
        let ap2 = run(
            &mut s,
            "matn.approve",
            json!({
                "signer": TEST_SIGNER,
                "office": office,
                "path": r2,
                "type": "acte",
                "value": "5888.64",
                "parties": [{"name": TEST_NAME, "role": "طرف أول"}],
            }),
        );
        assert_eq!(ap2["revision"], 2);
        let st = run(&mut s, "matn.officeStatus", json!({"office": office, "contractId": contract}));
        assert_eq!(st["contract"]["state"], "APPROVED", "approving revision 2 moves the row");
    }

    /// A manifest for the three controls of [`filled_form`], mandatory.
    fn form_manifest() -> Value {
        json!({
            "key": "t",
            "variables": [
                {"tag": "amount", "kind": "amount", "mandatory": true},
                {"tag": "name", "kind": "text", "mandatory": true},
                {"tag": "date", "kind": "date", "mandatory": true},
            ],
        })
    }

    /// The approval row records the fingerprint of the manifest the gate
    /// applied, so the record names its own gate after the fact instead of
    /// trusting the caller's account of it.
    #[test]
    fn approve_records_the_manifest_fingerprint() {
        let dir = tmp_dir("manifest-sha");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("c.docx");
        let record = dir.join("c.manifest.json");
        std::fs::write(&record, form_manifest().to_string()).expect("manifest");
        let expected = sha256_hex(&std::fs::read(&record).unwrap());
        let mut s = filled_form();
        let ap = run(&mut s, "matn.approve", json!({"signer": TEST_SIGNER, "office": office, "path": docx, "manifestPath": record}));
        assert_eq!(ap["manifestSha256"].as_str(), Some(expected.as_str()), "the approval result names the applied gate");
        let status = run(&mut s, "matn.status", json!({"office": office}));
        assert_eq!(status["approval"]["manifestSha256"].as_str(), Some(expected.as_str()), "the office row keeps it");
        let ver = run(&mut s, "matn.verify", json!({"office": office, "path": docx}));
        assert_eq!(ver["valid"], true);
        assert_eq!(ver["manifestSha256"].as_str(), Some(expected.as_str()), "verify reports the recorded gate");
    }

    /// Both manifest forms at once are ambiguous — the gate would apply one and
    /// the fingerprint the other — so the pair is refused before anything moves.
    #[test]
    fn approve_refuses_two_manifest_forms_at_once() {
        let dir = tmp_dir("manifest-both");
        let record = dir.join("c.manifest.json");
        let manifest = form_manifest();
        std::fs::write(&record, manifest.to_string()).expect("manifest");
        let mut s = filled_form();
        let err = s
            .run(
                "matn.approve",
                &json!({
                    "signer": TEST_SIGNER,
                    "office": dir.join("office.sqlite3"),
                    "path": dir.join("c.docx"),
                    "manifestPath": record,
                    "manifest": manifest,
                }),
            )
            .unwrap_err();
        assert!(err.to_string().contains("not both"), "{err}");
        assert_eq!(run(&mut s, "matn.status", json!({}))["state"], "drafted");
    }

    /// A converted template carries its conversion record beside it: approving it
    /// through an inline manifest would apply a gate that record does not
    /// describe, so the approval is refused and the record named.
    #[test]
    fn approve_refuses_an_inline_manifest_for_a_recorded_template() {
        let dir = tmp_dir("manifest-beside");
        let docx = dir.join("c.docx");
        let record = dir.join("c.manifest.json");
        std::fs::write(&record, b"{\"key\":\"t\",\"variables\":[]}").expect("record");
        let mut s = filled_form();
        let err = s
            .run(
                "matn.approve",
                &json!({
                    "signer": TEST_SIGNER,
                    "office": dir.join("office.sqlite3"),
                    "path": docx,
                    "manifest": form_manifest(),
                }),
            )
            .unwrap_err();
        assert!(err.to_string().contains("conversion record"), "{err}");
        assert!(err.to_string().contains("c.manifest.json"), "the refusal names the record: {err}");
        // No manifest at all is the same hole: the record is still the gate that
        // travels with the file, and the weak synthetic gate is not offered.
        let err = s.run("matn.approve", &json!({"signer": TEST_SIGNER, "office": dir.join("office.sqlite3"), "path": docx})).unwrap_err();
        assert!(err.to_string().contains("conversion record"), "{err}");
        assert_eq!(run(&mut s, "matn.status", json!({}))["state"], "drafted");
    }

    #[test]
    fn matn_set_amount_repeats_tag() {
        let mut s = Session::new(Document::new());
        run(&mut s, "text.insert", json!({"text": "a: "}));
        run(&mut s, "developer.plainText", json!({"tag": "amount"}));
        run(&mut s, "caret.docEnd", json!({}));
        run(&mut s, "text.insert", json!({"text": " b: "}));
        run(&mut s, "developer.plainText", json!({"tag": "amount"}));
        run(&mut s, "caret.docEnd", json!({}));
        let r = run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": "5888.64"}));
        assert_eq!(r["filled"], 2);
        assert_eq!(body_text(&s).matches(AMOUNT_WORDS).count(), 2);
        let st = run(&mut s, "matn.status", json!({}));
        assert_eq!(st["variables"]["amount"]["source"], "5888.64");
    }

    /// YOU-215: a manual edit inside a text control is the only truth \u2014 after
    /// save/reopen, `matn.status` reads the edited content (no stored copy).
    #[test]
    fn matn_status_reflects_manual_text_edit_after_reopen() {
        let mut s = filled_form();
        let ranges = s.doc.control_ranges(StoryRef::Body);
        let r = ranges.iter().find(|r| r.control.tag == "name").expect("name control").clone();
        let props = fill_props(&s, &r);
        let a = r.content_start();
        s.doc.delete_range(&a, &r.end).expect("clear name control");
        s.doc.insert_text(&a, "Edited Manually", &props).expect("type into name control");

        let bytes = save_docx(&s.doc).expect("save");
        let doc = crate::io::open_bytes("contract.docx", &bytes).expect("reopen");
        let mut s2 = Session::new(doc);
        let st = run(&mut s2, "matn.status", json!({}));
        assert_eq!(st["variables"]["name"], json!({"kind": "text", "value": "Edited Manually"}));
        assert!(st["unfilled"].as_array().is_some_and(|a| a.is_empty()), "unfilled must stay empty: {st}");
    }

    /// YOU-215: repeated occurrences must agree at approval \u2014 clearing one
    /// occurrence manually refuses the manifest gate even though the other is
    /// filled and neither shows a placeholder.
    #[test]
    fn matn_approve_refuses_diverged_repeated_control() {
        let dir = tmp_dir("repeat-diverged");
        let mut s = Session::new(Document::new());
        run(&mut s, "text.insert", json!({"text": "a: "}));
        run(&mut s, "developer.plainText", json!({"tag": "x"}));
        run(&mut s, "caret.docEnd", json!({}));
        run(&mut s, "text.insert", json!({"text": " b: "}));
        run(&mut s, "developer.plainText", json!({"tag": "x"}));
        run(&mut s, "caret.docEnd", json!({}));
        run(&mut s, "matn.fill", json!({"tag": "x", "value": "filled-value"}));

        let mut ranges: Vec<_> = s.doc.control_ranges(StoryRef::Body).into_iter().filter(|r| r.control.tag == "x").collect();
        ranges.sort_by(|a, b| a.start.cmp(&b.start));
        let second = ranges[1].clone();
        let a = second.content_start();
        s.doc.delete_range(&a, &second.end).expect("clear second occurrence");

        let manifest = json!({"key": "t", "variables": [{"tag": "x", "kind": "text", "mandatory": true}]});
        let err =
            s.run("matn.approve", &json!({"office": dir.join("office.sqlite3"), "path": dir.join("c.docx"), "manifest": manifest})).unwrap_err();
        assert!(err.to_string().contains("unfilled variables: x"), "err: {err}");
        assert_eq!(run(&mut s, "matn.status", json!({}))["state"], "drafted");
    }

    /// YOU-215: the new-revision side hop also works from INDEXED, and the
    /// office row records DRAFTED while R1 bytes stay untouched.
    #[test]
    fn matn_new_version_from_indexed_moves_office_to_drafted() {
        let dir = tmp_dir("newver-indexed");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        let ap = approve_form(&mut s, &dir);
        let r1_path = dir.join("contract.docx");
        let r1 = std::fs::read(&r1_path).unwrap();
        let t = run(&mut s, "matn.transition", json!({"office": office, "contractId": ap["contractId"], "to": "INDEXED"}));
        assert_eq!(t["state"], "INDEXED");

        let r2 = dir.join("contract-R2.docx");
        let nv = run(&mut s, "matn.newVersion", json!({"office": office, "path": r2}));
        assert_eq!(nv["revision"], 2);
        let db = office::Office::open_existing(&office).expect("office db");
        let contract = db.find_contract(ap["contractId"].as_str().unwrap()).expect("find").expect("contract");
        assert_eq!(contract.state, "DRAFTED");
        assert_eq!(std::fs::read(&r1_path).unwrap(), r1, "R1 bytes unchanged");
    }

    /// YOU-215: a refused lifecycle transition writes nothing \u2014 the office
    /// state and the audit trail are exactly as before the attempt.
    #[test]
    fn matn_refused_transition_leaves_state_and_audit_unchanged() {
        let dir = tmp_dir("transition-refused");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        let c = run(&mut s, "matn.contract", json!({"office": office, "ref": "T-REFUSED-1"}));
        assert_eq!(c["state"], "DEPOSIT");
        assert!(s.run("matn.transition", &json!({"office": office, "contractId": "T-REFUSED-1", "to": "INDEXED"})).is_err());

        let db = office::Office::open_existing(&office).expect("office db");
        let contract = db.find_contract("T-REFUSED-1").expect("find").expect("contract");
        assert_eq!(contract.state, "DEPOSIT", "refused transition must not move the state");
        let trail = db.audit_trail(contract.id, 50).expect("audit trail");
        assert_eq!(trail.len(), 1, "only the creation event may be recorded: {trail:?}");
        assert_eq!(trail[0].event, "created");
    }

    /// YOU-215: the approval freeze inside a live session \u2014 typing, undo/redo,
    /// Stop Protection and `matn.fill` are all refused, and the approved state
    /// plus variable values are untouched afterwards.
    #[test]
    fn matn_approved_session_refuses_typing_undo_redo_unprotect_and_fill() {
        let dir = tmp_dir("freeze-bypass");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        let before = run(&mut s, "matn.status", json!({}));

        let typing = s.run("text.insert", &json!({"text": "bypass"})).unwrap_err();
        assert!(typing.to_string().contains("frozen"), "typing: {typing}");
        assert!(s.run("edit.undo", &json!({})).is_err());
        assert!(s.run("edit.redo", &json!({})).is_err());
        let stop = s.run("review.restrict", &json!({"stop": true})).unwrap_err();
        assert!(stop.to_string().contains("frozen"), "stop: {stop}");
        let fill = s.run("matn.fill", &json!({"tag": "name", "value": "Bypass"})).unwrap_err();
        assert!(fill.to_string().contains("approved"), "fill: {fill}");

        let after = run(&mut s, "matn.status", json!({}));
        assert_eq!(after, before);
        assert_eq!(after["variables"]["name"]["value"].as_str(), Some(TEST_NAME));
    }

    /// YOU-215: an approved document reopened from disk stays frozen \u2014 typing,
    /// Stop Protection and `matn.fill` are refused, and the office fingerprint
    /// still verifies against the database.
    #[test]
    fn matn_reopened_approved_document_refuses_edits() {
        let dir = tmp_dir("reopened-approved");
        let mut s = filled_form();
        approve_form(&mut s, &dir);

        let bytes = std::fs::read(dir.join("contract.docx")).unwrap();
        let doc = crate::io::open_bytes("contract.docx", &bytes).expect("reopen approved");
        let mut s = Session::new(doc);
        assert!(s.run("text.insert", &json!({"text": "bypass"})).is_err());
        assert!(s.run("review.restrict", &json!({"stop": true})).is_err());
        assert!(s.run("matn.fill", &json!({"tag": "name", "value": "Bypass"})).is_err());

        // Without the office database named, the same file fails closed:
        // locked (never "drafted" by property), with the reason reported.
        let st = run(&mut s, "matn.status", json!({}));
        assert_eq!(st["state"], "locked", "status without the office: {st}");
        assert!(st["officeError"].as_str().unwrap().contains("office"), "{st}");
        // With the correct database named, the approval record decides again.
        let st = run(&mut s, "matn.status", json!({"office": dir.join("office.sqlite3")}));
        assert_eq!(st["state"], "approved");
        assert_eq!(st["variables"]["name"]["value"].as_str(), Some(TEST_NAME));
        let v = run(&mut s, "matn.verify", json!({"office": dir.join("office.sqlite3"), "path": dir.join("contract.docx")}));
        assert_eq!(v["valid"], json!(true), "verify: {v}");
    }

    /// Variables living in headers/footers (the converter turns tokens there
    /// into controls) are first-class: status inventories them, fill reaches
    /// them, the manifest gate refuses approval while a mandatory story
    /// variable is unfilled, and approval locks story controls and tafqit
    /// fields exactly like body ones.
    #[test]
    fn matn_header_footer_variables_fill_gate_and_freeze() {
        let dir = tmp_dir("stories");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        let header_para = std::sync::Arc::new(wordcraft_doc::Block::Para(wordcraft_doc::Paragraph::with_text("", Default::default())));
        let header = s.doc.add_part(wordcraft_doc::PartKind::Header, vec![header_para]);
        s.doc.last_section.headers.default = Some(header);
        let header_end = s.doc.end_of(StoryRef::Part(header));
        run(&mut s, "caret.set", json!({"pos": header_end}));
        run(&mut s, "text.insert", json!({"text": "مكتب: "}));
        run(&mut s, "developer.plainText", json!({"tag": "office_name"}));
        let footer_para = std::sync::Arc::new(wordcraft_doc::Block::Para(wordcraft_doc::Paragraph::with_text("", Default::default())));
        let footer = s.doc.add_part(wordcraft_doc::PartKind::Footer, vec![footer_para]);
        s.doc.last_section.footers.default = Some(footer);
        let footer_end = s.doc.end_of(StoryRef::Part(footer));
        run(&mut s, "caret.set", json!({"pos": footer_end}));
        run(&mut s, "text.insert", json!({"text": "المبلغ: "}));
        run(&mut s, "developer.plainText", json!({"tag": "amount_words"}));
        let body_end = s.doc.end_of(StoryRef::Body);
        run(&mut s, "caret.set", json!({"pos": body_end}));

        // Status inventories story variables alongside body ones.
        let st = run(&mut s, "matn.status", json!({}));
        assert!(st["variables"]["office_name"].is_object(), "header variable inventoried: {st}");
        assert!(st["variables"]["amount_words"].is_object(), "footer variable inventoried: {st}");
        let unfilled = st["unfilled"].as_array().unwrap();
        assert!(unfilled.iter().any(|u| u.as_str() == Some("office_name")), "{st}");
        assert!(unfilled.iter().any(|u| u.as_str() == Some("amount_words")), "{st}");

        // Fill where they live: text in the header, tafqit words in the footer.
        run(&mut s, "matn.fill", json!({"tag": "office_name", "value": TEST_NAME}));
        let r = run(&mut s, "matn.setAmount", json!({"tag": "amount_words", "value": "5888.64"}));
        assert_eq!(r["display"], AMOUNT_WORDS);

        let manifest = json!({"key": "stories", "variables": [
            {"tag": "amount", "kind": "amount", "mandatory": true},
            {"tag": "name", "kind": "text", "mandatory": true},
            {"tag": "date", "kind": "date", "mandatory": true},
            {"tag": "office_name", "kind": "text", "mandatory": true},
            {"tag": "amount_words", "kind": "amount", "mandatory": true},
        ]});
        let approve_params = json!({"signer": TEST_SIGNER, "office": office, "path": dir.join("contract.docx"), "manifest": manifest});

        // Clearing the footer control by hand blocks the gate even though
        // every body variable is filled.
        let fr = s.doc.control_ranges(StoryRef::Part(footer)).into_iter().find(|r| r.control.tag == "amount_words").expect("footer control");
        let a = fr.content_start();
        s.doc.delete_range(&a, &fr.end).expect("clear footer control");
        let err = s.run("matn.approve", &approve_params).unwrap_err();
        assert!(err.to_string().contains("amount_words"), "gate must name the story variable: {err}");

        // Refill and approve: story controls and the footer tafqit field lock.
        run(&mut s, "matn.setAmount", json!({"tag": "amount_words", "value": "5888.64"}));
        let ap = run(&mut s, "matn.approve", approve_params);
        assert_eq!(ap["state"], "approved");
        let hr = s.doc.control_ranges(StoryRef::Part(header));
        assert!(!hr.is_empty() && hr.iter().all(|r| r.control.lock == ControlLock::SdtContentLocked), "header control locked at approval");
        let fr = s.doc.control_ranges(StoryRef::Part(footer)).into_iter().find(|r| r.control.tag == "amount_words").expect("footer control");
        let a = fr.content_start();
        let field_locked =
            s.doc.paths_between(&a, &fr.end).iter().any(|p| {
                s.doc.para(a.story, p).is_some_and(|para| para.objects.iter().any(|o| matches!(o, InlineObject::Field { locked: true, .. })))
            });
        assert!(field_locked, "footer tafqit field locked at approval");
        assert!(s.run("matn.fill", &json!({"tag": "office_name", "value": "x"})).is_err());

        // Reopened: the freeze and the locks survive the round trip.
        let bytes = std::fs::read(dir.join("contract.docx")).unwrap();
        let doc = crate::io::open_bytes("contract.docx", &bytes).expect("reopen");
        let mut s2 = Session::new(doc);
        let st = run(&mut s2, "matn.status", json!({"office": office.clone()}));
        assert_eq!(st["state"], "approved");
        let header_locked = s2
            .doc
            .parts
            .iter()
            .filter(|(_, p)| p.kind == wordcraft_doc::PartKind::Header)
            .any(|(id, _)| s2.doc.control_ranges(StoryRef::Part(*id)).iter().any(|r| r.control.lock == ControlLock::SdtContentLocked));
        assert!(header_locked, "header lock persisted in the saved file");
        let v = run(&mut s2, "matn.verify", json!({"office": office.clone(), "path": dir.join("contract.docx")}));
        assert_eq!(v["valid"], json!(true), "verify: {v}");
    }

    fn reopened(bytes: &[u8], path: &Path) -> Session {
        let doc = crate::io::open_bytes("contract.docx", bytes).expect("reopen");
        let mut s = Session::new(doc);
        s.path = Some(path.to_path_buf());
        s
    }

    /// YOU-210: a copied/moved document reopens approved when its office
    /// database travels beside it (`contract.matn.sqlite3`).
    #[test]
    fn matn_moved_document_reopens_approved_beside_its_database() {
        let dir = tmp_dir("moved-approved");
        let mut s = filled_form();
        run(
            &mut s,
            "matn.approve",
            json!({
                "signer": TEST_SIGNER,
                "office": dir.join("contract.matn.sqlite3"),
                "path": dir.join("contract.docx"),
                "type": "acte",
                "value": "5888.64",
                "parties": [{"name": TEST_NAME, "role": "طرف أول"}],
            }),
        );
        let moved = dir.join("moved");
        std::fs::create_dir(&moved).unwrap();
        std::fs::copy(dir.join("contract.docx"), moved.join("contract.docx")).unwrap();
        std::fs::copy(dir.join("contract.matn.sqlite3"), moved.join("contract.matn.sqlite3")).unwrap();
        let bytes = std::fs::read(moved.join("contract.docx")).unwrap();
        let mut s2 = reopened(&bytes, &moved.join("contract.docx"));
        assert!(s2.run("text.insert", &json!({"text": "x"})).is_err(), "moved approved document stays frozen");
        let st = run(&mut s2, "matn.status", json!({}));
        assert_eq!(st["state"], "approved", "{st}");
        assert_eq!(st["approval"]["signer"], TEST_SIGNER);
    }

    /// YOU-210: a document copied without its database fails closed — locked,
    /// never editable — until the correct database is named. A different
    /// database does not unlock it either.
    #[test]
    fn matn_document_without_its_database_fails_closed() {
        let dir = tmp_dir("orphaned");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        let orphan = dir.join("orphan");
        std::fs::create_dir(&orphan).unwrap();
        std::fs::copy(dir.join("contract.docx"), orphan.join("contract.docx")).unwrap();
        let bytes = std::fs::read(orphan.join("contract.docx")).unwrap();
        let mut s2 = reopened(&bytes, &orphan.join("contract.docx"));
        assert!(s2.run("text.insert", &json!({"text": "x"})).is_err(), "missing database must fail closed");
        let st = run(&mut s2, "matn.status", json!({}));
        assert_eq!(st["state"], "locked", "{st}");
        let other = orphan.join("other.sqlite3");
        office::Office::open(&other).expect("create other db");
        let st = run(&mut s2, "matn.status", json!({"office": other}));
        assert_eq!(st["state"], "locked", "{st}");
        assert!(st["officeError"].as_str().unwrap().contains("no contract"), "{st}");
        let st = run(&mut s2, "matn.status", json!({"office": dir.join("office.sqlite3")}));
        assert_eq!(st["state"], "approved", "{st}");
    }

    /// YOU-210: deleting `matn.contract_id` (the locator) from an approved
    /// document does not anonymize it into editability — the surviving link
    /// properties fail closed.
    #[test]
    fn matn_deleted_locator_fails_closed() {
        let dir = tmp_dir("locator-deleted");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        s.doc.remove_custom_prop(CONTRACT_ID_PROP);
        assert!(s.run("text.insert", &json!({"text": "x"})).is_err(), "deleted locator must fail closed");
        let st = run(&mut s, "matn.status", json!({"office": dir.join("office.sqlite3")}));
        assert_eq!(st["state"], "locked", "{st}");
    }

    #[test]
    fn matn_set_amount_kinds_and_errors() {
        let mut s = session_with_form();
        let r = run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": 1500, "kind": "count"}));
        assert_eq!(r["source"], "1500");
        assert_eq!(r["instr"], "=1500 \\* MatnCount");
        assert!(r["display"].as_str().unwrap().contains("(1,500)"));
        let r = run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": "132.46", "kind": "area"}));
        assert_eq!(r["source"], "132.46");
        assert_eq!(r["instr"], "=132.46 \\* MatnArea");
        let r = run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": "2026", "kind": "year"}));
        assert_eq!(r["source"], "2026");
        assert_eq!(r["display"], YEAR_WORDS);
        assert!(s.run("matn.setAmount", &json!({"tag": "amount", "value": "abc"})).is_err());
        assert!(s.run("matn.setAmount", &json!({"tag": "amount", "value": "1.5", "kind": "count"})).is_err());
        assert!(s.run("matn.setAmount", &json!({"tag": "missing", "value": "1"})).is_err());
        assert!(s.run("matn.setAmount", &json!({"tag": "amount", "value": "1", "withNumbers": false})).is_err());
        assert!(s.run("matn.setAmount", &json!({"tag": "amount", "value": "1", "currency": "دولار"})).is_err());
        assert!(s.run("matn.fill", &json!({"tag": "missing", "value": "v"})).is_err());
        assert!(s.run("matn.newVersion", &json!({})).is_err());
    }

    /// Locate a field object by a needle in its instruction: (paragraph path,
    /// byte offset of its object character).
    fn find_field(s: &Session, needle: &str) -> (wordcraft_doc::Path, usize) {
        for path in s.doc.para_paths(StoryRef::Body) {
            let Some(p) = s.doc.para(StoryRef::Body, &path) else { continue };
            let mut k = 0usize;
            let mut byte = 0usize;
            for c in p.text.chars() {
                if c == OBJ {
                    if let Some(InlineObject::Field { instr, .. }) = p.objects.get(k)
                        && instr.contains(needle)
                    {
                        return (path, byte);
                    }
                    k += 1;
                }
                byte += c.len_utf8();
            }
        }
        panic!("field {needle:?} not found");
    }

    fn field_at(s: &Session, path: &wordcraft_doc::Path, off: usize) -> (String, String) {
        match s.doc.para(StoryRef::Body, path).and_then(|p| p.object_at(off)) {
            Some(InlineObject::Field { instr, result, .. }) => (instr.clone(), result.clone()),
            other => panic!("expected a field at {path:?}:{off}, got {other:?}"),
        }
    }

    #[test]
    fn matn_tafqit_field_source_edit_and_update() {
        let mut s = filled_form();
        let (path, off) = find_field(&s, "MatnAmount");
        assert_eq!(field_at(&s, &path, off), ("=5888.64 \\* MatnAmount".to_string(), AMOUNT_WORDS.to_string()));
        // Edit the source inside the instruction (what a field-code edit does):
        // the cached result is stale until the fields are updated.
        {
            let para = s.doc.para_mut(StoryRef::Body, &path).expect("paragraph");
            match para.object_at_mut(off) {
                Some(InlineObject::Field { instr, .. }) => *instr = "=100 \\* MatnAmount".to_string(),
                other => panic!("expected a field, got {other:?}"),
            }
        }
        assert_eq!(field_at(&s, &path, off).1, AMOUNT_WORDS);
        run(&mut s, "references.updateFields", json!({"all": true}));
        let (instr, result) = field_at(&s, &path, off);
        assert_eq!(instr, "=100 \\* MatnAmount");
        assert!(result.contains("(100 دج)"), "recomputed result: {result}");
        assert_ne!(result, AMOUNT_WORDS);
        assert!(body_text(&s).contains(&result));

        // The field (instruction = source of truth) survives save/reopen.
        let bytes = save_docx(&s.doc).expect("save");
        let doc = crate::io::open_bytes("contract.docx", &bytes).expect("reopen");
        let mut s2 = Session::new(doc);
        let (path2, off2) = find_field(&s2, "MatnAmount");
        assert_eq!(field_at(&s2, &path2, off2), (instr.clone(), result.clone()));
        run(&mut s2, "references.updateFields", json!({"all": true}));
        assert_eq!(field_at(&s2, &path2, off2).1, result);
        let st = run(&mut s2, "matn.status", json!({}));
        assert_eq!(st["variables"]["amount"]["source"], "100");
    }

    #[test]
    fn matn_status_reads_manual_edit() {
        let mut s = filled_form();
        // A manual edit inside the name control, bypassing matn.fill entirely.
        let range = s.doc.control_ranges(StoryRef::Body).into_iter().find(|r| r.control.tag == "name").expect("name control");
        let a = range.content_start();
        s.doc.delete_range(&a, &range.end).expect("clear");
        s.doc.insert_text(&a, "يدويًا بعد التحرير", &CharProps::default()).expect("type");
        // Save, reopen, read: status follows the document, not a stored copy.
        let bytes = save_docx(&s.doc).expect("save");
        let doc = crate::io::open_bytes("contract.docx", &bytes).expect("reopen");
        let mut s2 = Session::new(doc);
        let st = run(&mut s2, "matn.status", json!({}));
        assert_eq!(st["variables"]["name"]["value"], "يدويًا بعد التحرير");
        assert_eq!(st["variables"]["amount"]["source"], "5888.64");
        assert!(s2.doc.custom_prop("matn.vars").is_none());
    }

    #[test]
    fn matn_approval_freeze_bypasses() {
        let dir = tmp_dir("freeze");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        // Every entry point into a mutation is refused by the one Session invariant.
        for (id, params) in [
            ("text.insert", json!({"text": "X"})),
            ("matn.fill", json!({"tag": "name", "value": "Y"})),
            ("matn.setAmount", json!({"tag": "amount", "value": "2"})),
            ("edit.undo", json!({})),
            ("edit.redo", json!({})),
            ("review.restrict", json!({"stop": true})),
            ("developer.properties", json!({"lockEdit": false})),
            ("file.properties", json!({"title": "x"})),
        ] {
            let err = s.run(id, &params).unwrap_err();
            assert!(err.to_string().contains("approved (frozen)") || id == "edit.redo", "{id} must refuse while approved, got: {err}");
        }
        // Reads still work.
        assert_eq!(run(&mut s, "matn.status", json!({"office": office}))["state"], "approved");
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office}))["valid"], true);
    }

    #[test]
    fn matn_lifecycle_indexing_gate() {
        let dir = tmp_dir("lifecycle");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("contract.docx");
        let mut s = filled_form();
        // Approve WITHOUT value/parties: the contract is APPROVED but not indexable.
        let ap = run(
            &mut s,
            "matn.approve",
            json!({
                "signer": TEST_SIGNER, "office": office, "path": docx, "type": "acte",
            }),
        );
        let contract = ap["contractId"].as_str().unwrap().to_string();
        let err = s.run("matn.transition", &json!({"office": office, "contractId": contract, "to": "INDEXED"})).unwrap_err();
        assert!(err.to_string().contains("القيمة المصرحة"), "value gate: {err}");
        assert!(err.to_string().contains("الطرف الأول"), "party gate: {err}");
        // Supplying the authorized value and a party through the transition opens the gate.
        let t = run(
            &mut s,
            "matn.transition",
            json!({
                "office": office, "contractId": contract, "to": "INDEXED",
                "value": "5888.64", "parties": [{"name": TEST_NAME, "role": "طرف أول"}],
            }),
        );
        assert_eq!(t["state"], "INDEXED");
        // Export needs the fingerprint to verify against the file on disk.
        let t = run(&mut s, "matn.transition", json!({"office": office, "contractId": contract, "to": "EXPORTED", "path": docx}));
        assert_eq!(t["state"], "EXPORTED");
        // A standalone deposited contract with no draft cannot move to DRAFTED, and
        // skipping states is invalid.
        let c = run(&mut s, "matn.contract", json!({"office": office, "type": "acte"}));
        let bare = c["contractId"].as_str().unwrap().to_string();
        assert!(s.run("matn.transition", &json!({"office": office, "contractId": bare, "to": "INDEXED"})).is_err());
        let st = run(&mut s, "matn.officeStatus", json!({"office": office, "contractId": contract}));
        assert_eq!(st["contract"]["state"], "EXPORTED");
        assert_eq!(st["approvals"][0]["number"], ap["approvalId"]);
        assert_eq!(st["approvals"][0]["sha256"], ap["sha256"]);
        assert_eq!(st["parties"][0]["name"], TEST_NAME);
    }

    fn acte_manifest_path() -> String {
        format!("{}/../../assets/templates/matn/acte.manifest.json", env!("CARGO_MANIFEST_DIR"))
    }

    /// The pilot-converted official template (`assets/templates/matn/acte.docx`,
    /// manifest beside it): the converted control set must match the manifest
    /// variables exactly, the manifest gate must refuse a partial fill, and the
    /// full office flow must run on the real template — tafqit as a field,
    /// external fingerprint, R1/R2, lifecycle.
    #[test]
    fn pilot_acte_template_acceptance() {
        let bytes = include_bytes!("../../../../assets/templates/matn/acte.docx");
        let dir = tmp_dir("acte");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("acte-approved.docx");
        let r2_path = dir.join("acte-R2.docx");
        let doc = crate::io::open_bytes("acte.docx", bytes).expect("converted acte opens");
        let mut s = Session::new(doc);
        let expected = [
            "anne2lettre_acte",
            "clause",
            "date_acte",
            "jourmois2lettre_acte",
            "num_acte",
            "office_addr",
            "office_name",
            "tasjil_acte",
            "titre",
            "type_acte",
        ];
        let status = run(&mut s, "matn.status", json!({}));
        let mut unfilled: Vec<&str> = status["unfilled"].as_array().expect("unfilled list").iter().filter_map(Value::as_str).collect();
        unfilled.sort_unstable();
        assert_eq!(unfilled, expected, "converted controls must match the manifest variables");

        // The manifest gate refuses approval with only one variable filled.
        run(&mut s, "matn.fill", json!({"tag": "office_name", "value": "الأستاذ محمد بن يوسف"}));
        let err = s.run("matn.approve", &json!({"office": office, "path": docx, "manifestPath": acte_manifest_path()})).unwrap_err();
        assert!(err.to_string().contains("type_acte"), "manifest gate lists the unfilled: {err}");
        assert!(err.to_string().contains("anne2lettre_acte"), "manifest gate lists the tafqit var: {err}");

        let fill = |s: &mut Session, tag: &str, value: &str| {
            run(s, "matn.fill", json!({"tag": tag, "value": value}));
        };
        fill(&mut s, "office_addr", "حي الاستقلال، الجزائر العاصمة");
        fill(&mut s, "type_acte", "عقد بيع عقار");
        fill(&mut s, "num_acte", "2026/0123");
        fill(&mut s, "date_acte", "2026/03/04");
        fill(&mut s, "jourmois2lettre_acte", "الرابع مارس (2026/03/04)");
        fill(&mut s, "tasjil_acte", "مسجل بالأستاذ محمد بن يوسف تحت رقم 2026/045");
        fill(&mut s, "titre", "البند الأول: التعريف بالأطراف");
        fill(&mut s, "clause", "حضر أمامنا الطرفان المذكوران أعلاه، وصرحا بقبول مضمون هذا العقد.");
        let year = run(&mut s, "matn.setAmount", json!({"tag": "anne2lettre_acte", "value": "2026-03-04", "kind": "year"}));
        assert_eq!(year["display"].as_str(), Some(YEAR_WORDS));
        assert_eq!(year["source"].as_str(), Some("2026"));
        assert_eq!(year["instr"].as_str(), Some("=2026 \\* MatnYear"));
        let status = run(&mut s, "matn.status", json!({}));
        assert_eq!(status["unfilled"].as_array().expect("unfilled list").len(), 0);
        assert_eq!(status["variables"]["anne2lettre_acte"]["kind"], "tafqit");

        let ap = run(
            &mut s,
            "matn.approve",
            json!({
                "signer": "الأستاذ محمد بن يوسف",
                "office": office,
                "path": docx,
                "manifestPath": acte_manifest_path(),
                "value": "1200000.00",
                "parties": [{"name": "أحمد بن يوسف", "role": "طرف أول"}, {"name": "فاطمة بن عمر", "role": "طرف ثانٍ"}],
            }),
        );
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office}))["valid"], true);
        let text = body_text(&s);
        assert!(text.contains("الأستاذ محمد بن يوسف"), "office name in body: {text}");
        assert!(text.contains(YEAR_WORDS), "year tafqit field result in body: {text}");
        assert!(text.contains("الرابع مارس (2026/03/04)"), "day-month words in body: {text}");
        assert!(text.contains("البند الأول: التعريف بالأطراف"), "clause title in body: {text}");
        let r1_bytes = std::fs::read(&docx).unwrap();
        assert_eq!(sha256_hex(&r1_bytes), ap["sha256"].as_str().unwrap());

        // R2 is a new file; R1 on disk and in SQLite does not move.
        run(&mut s, "matn.newVersion", json!({"office": office, "path": r2_path}));
        fill(&mut s, "num_acte", "2026/0124");
        let ap2 = run(
            &mut s,
            "matn.approve",
            json!({
                "signer": "الأستاذ محمد بن يوسف",
                "office": office,
                "path": r2_path,
                "manifestPath": acte_manifest_path(),
                "contractId": ap["contractId"],
            }),
        );
        assert!(ap2["approvalId"].as_str().unwrap().ends_with("-R2"), "R2 attestation number: {ap2}");
        assert_eq!(run(&mut s, "matn.verify", json!({"office": office}))["valid"], true);
        assert_eq!(std::fs::read(&docx).unwrap(), r1_bytes, "R1 bytes untouched by R2");

        // Reopen R1 and verify from its actual bytes; the record is still there.
        let doc = crate::io::open_bytes("acte.docx", &r1_bytes).expect("reopen R1 acte");
        let mut s1 = Session::new(doc);
        assert_eq!(run(&mut s1, "matn.status", json!({"office": office}))["state"], "approved");
        assert_eq!(run(&mut s1, "matn.verify", json!({"office": office, "path": docx}))["valid"], true);
        let (path, off) = find_field(&s1, "MatnYear");
        assert_eq!(field_at(&s1, &path, off), ("=2026 \\* MatnYear".to_string(), YEAR_WORDS.to_string()));
    }

    #[test]
    fn matn_gate_rejects_stale_cached_tafqit_words() {
        let dir = tmp_dir("stale");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("contract.docx");
        let manifest = json!({"variables": [
            {"tag": "amount", "kind": "amount", "mandatory": true},
            {"tag": "name", "kind": "text", "mandatory": true},
            {"tag": "date", "kind": "date", "mandatory": true},
        ]});
        let mut s = filled_form();
        // Edit the field source without updating fields: the cached words still
        // show the old amount. The source alone parses, but what would freeze is
        // the stale display — the gate must refuse.
        let (path, off) = find_field(&s, "MatnAmount");
        {
            let para = s.doc.para_mut(StoryRef::Body, &path).expect("paragraph");
            match para.object_at_mut(off) {
                Some(InlineObject::Field { instr, .. }) => *instr = "=100 \\* MatnAmount".to_string(),
                other => panic!("expected a field, got {other:?}"),
            }
        }
        let params = json!({"signer": TEST_SIGNER, "office": office, "path": docx, "manifest": manifest});
        let err = s.run("matn.approve", &params).unwrap_err();
        assert!(err.to_string().contains("invalid tafqit field"), "{err}");
        // Updating the fields recomputes the words from the source: approval passes.
        run(&mut s, "references.updateFields", json!({"all": true}));
        let ok = run(&mut s, "matn.approve", params);
        assert_eq!(ok["state"], "approved");
    }

    #[test]
    fn matn_gate_accepts_the_words_set_amount_wrote_for_the_largest_amount() {
        let dir = tmp_dir("bigamount");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("contract.docx");
        let manifest = json!({"variables": [
            {"tag": "amount", "kind": "amount", "mandatory": true},
            {"tag": "name", "kind": "text", "mandatory": true},
            {"tag": "date", "kind": "date", "mandatory": true},
        ]});
        // The largest amount the reference parser accepts — the same
        // `999999999999999.99` in `letters`' own golden. `matn.setAmount` writes the
        // exact-cents words; the gate recomputed them through the field evaluator's
        // f64, which lands a cent off up there, so a field the command had just
        // written was refused as "invalid tafqit field" and could never be approved.
        let mut s = session_with_form();
        run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": "999999999999999.99"}));
        run(&mut s, "matn.fill", json!({"tag": "name", "value": TEST_NAME}));
        run(&mut s, "matn.setAmount", json!({"tag": "date", "value": "2026-03-04", "kind": "date"}));
        let params = json!({"signer": TEST_SIGNER, "office": office, "path": docx, "manifest": manifest});
        let ok = run(&mut s, "matn.approve", params);
        assert_eq!(ok["state"], "approved");
    }

    #[test]
    fn tafqit_wordings_cover_both_the_exact_and_the_evaluator_reading() {
        // The exact wording is the one `matn.setAmount` writes, for every amount.
        for source in ["5888.64", "0.05", "1", "999999999999999.99"] {
            let cents = letters::parse_amount_cents(source).expect("a canonical amount");
            let written = letters::amount_words_cents(cents, letters::DEFAULT_CURRENCY, letters::Case::Nom, true);
            assert_eq!(tafqit_display_exact("amount", false, source).as_deref(), Some(written.as_str()), "{source}");
            assert!(tafqit_wordings("amount", false, source).iter().any(|w| w == &written), "{source}");
        }
        // Count, year and date sources are integers an f64 holds exactly: the
        // evaluator's reading is the only one, and it is still checked.
        assert_eq!(tafqit_display_exact("count", false, "12"), None);
        assert_eq!(tafqit_wordings("count", false, "12").len(), 1);
        // A source that is not a canonical amount has no exact reading at all.
        assert_eq!(tafqit_display_exact("amount", false, "1.005"), None);
        assert_eq!(tafqit_display_exact("amount", false, "1e3"), None);
    }

    #[test]
    fn matn_gate_allows_blank_optional_tafqit_but_refuses_invalid() {
        let dir = tmp_dir("optional");
        let manifest = json!({"variables": [
            {"tag": "name", "kind": "text", "mandatory": true},
            {"tag": "amount", "kind": "amount", "mandatory": false},
            {"tag": "date", "kind": "date", "mandatory": false},
        ]});
        let params = |dir: &Path| json!({"signer": TEST_SIGNER, "office": dir.join("office.sqlite3"), "path": dir.join("c.docx"), "manifest": manifest.clone()});
        // Blank optional tafqit variables (placeholder showing) approve fine.
        let mut s = session_with_form();
        run(&mut s, "matn.fill", json!({"tag": "name", "value": TEST_NAME}));
        let ok = run(&mut s, "matn.approve", params(&dir));
        assert_eq!(ok["state"], "approved");
        // A present-but-invalid optional field (hand-edited cached words) still blocks.
        let mut s2 = session_with_form();
        run(&mut s2, "matn.fill", json!({"tag": "name", "value": TEST_NAME}));
        run(&mut s2, "matn.setAmount", json!({"tag": "amount", "value": "10"}));
        let (path, off) = find_field(&s2, "MatnAmount");
        {
            let para = s2.doc.para_mut(StoryRef::Body, &path).expect("paragraph");
            match para.object_at_mut(off) {
                Some(InlineObject::Field { result, .. }) => *result = "tampered words".to_string(),
                other => panic!("expected a field, got {other:?}"),
            }
        }
        let err = s2.run("matn.approve", &params(&dir)).unwrap_err();
        assert!(err.to_string().contains("invalid tafqit field"), "{err}");
    }

    #[test]
    fn matn_verify_without_a_file_never_passes_as_the_stored_approval() {
        let dir = tmp_dir("verifyfile");
        let office = dir.join("office.sqlite3");
        let docx = dir.join("contract.docx");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        // The session no longer knows a file: verify must refuse to hash the
        // in-memory document and report it as the stored approved file.
        s.path = None;
        let v = run(&mut s, "matn.verify", json!({"office": office}));
        assert_eq!(v["valid"], false);
        assert_eq!(v["source"], "none");
        // With the file named, the verdict is over its actual bytes.
        let v = run(&mut s, "matn.verify", json!({"office": office, "path": docx}));
        assert_eq!(v["valid"], true);
        assert_eq!(v["source"], "file");
        assert_eq!(v["path"], docx.to_string_lossy().to_string());
    }

    #[test]
    fn matn_forged_state_property_neither_freezes_nor_unfreezes() {
        let dir = tmp_dir("tamper");
        let office = dir.join("office.sqlite3");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        let st = run(&mut s, "matn.status", json!({"office": office}));
        assert_eq!(st["state"], "approved");
        assert_eq!(st["approval"]["signer"], TEST_SIGNER);
        // Forge the legacy property backwards (edited outside matn.approve):
        // the office approval still decides — state stays approved, edits stay
        // refused (YOU-210: only the database is consulted).
        s.doc.set_custom_prop(STATE_PROP, "drafted");
        let st = run(&mut s, "matn.status", json!({"office": office}));
        assert_eq!(st["state"], "approved", "the property cannot unfreeze: {st}");
        assert!(s.run("text.insert", &json!({"text": "x"})).is_err());
        // A never-approved document naming an unknown contract: fail closed —
        // locked, the office error reported, edits refused.
        let mut forged = filled_form();
        forged.doc.set_custom_prop(CONTRACT_ID_PROP, "C-404");
        let st = run(&mut forged, "matn.status", json!({"office": office}));
        assert_eq!(st["state"], "locked");
        assert_eq!(st["stateConsistent"], false);
        assert!(st["officeError"].as_str().unwrap().contains("no contract"), "{st}");
        assert!(forged.run("text.insert", &json!({"text": "x"})).is_err(), "unknown office record must fail closed");
        // A forged legacy 'approved' property changes nothing either way.
        forged.doc.set_custom_prop(STATE_PROP, "approved");
        let st = run(&mut forged, "matn.status", json!({"office": office}));
        assert_eq!(st["state"], "locked", "{st}");
    }

    #[test]
    fn matn_office_database_is_confined_to_automation_roots() {
        let inside = tmp_dir("inside");
        let outside = tmp_dir("outside");
        let roots = crate::file_access::AutomationRoots::new(Some(&inside), Some(&inside)).expect("roots").expect("some roots");
        let inside_db = inside.join("office.sqlite3");
        let outside_db = outside.join("office.sqlite3");
        crate::file_access::confine(Some(&roots), || {
            let mut s = filled_form();
            let err = s.run("matn.contract", &json!({"office": outside_db})).unwrap_err();
            assert!(err.to_string().contains("outside the automation roots"), "{err}");
            assert!(!outside_db.exists(), "no database may be created outside the roots");
            let ok = run(&mut s, "matn.contract", json!({"office": inside_db}));
            assert_eq!(ok["state"], "DEPOSIT");
        });
    }

    #[test]
    fn matn_approved_document_refuses_pure_file_mutations() {
        let dir = tmp_dir("rename");
        let mut s = filled_form();
        approve_form(&mut s, &dir);
        // Pure commands that would move, re-encrypt, or re-author the frozen
        // file are refused beside the freeze (they change what a save writes,
        // and the mutates-based freeze cannot see them).
        for (id, params) in [
            ("file.rename", json!({"name": "moved"})),
            ("file.encrypt", json!({"password": "secret123"})),
            ("file.setAuthor", json!({"name": "Mallory"})),
        ] {
            let err = s.run(id, &params).unwrap_err();
            assert!(err.to_string().contains("approved (frozen)"), "{id}: {err}");
        }
        assert!(dir.join("contract.docx").exists(), "the approved file must not move");
        // Restoring a snapshot (or a recovered copy) replaces the whole session
        // document — refused too. Listing/saving a version changes nothing in
        // the document and stays available.
        run(&mut s, "file.versions", json!({"save": "before"}));
        let err = s.run("file.versions", &json!({"restore": 0})).unwrap_err();
        assert!(err.to_string().contains("approved (frozen)"), "file.versions restore: {err}");
        let err = s.run("file.recover", &json!({"restore": "any"})).unwrap_err();
        assert!(err.to_string().contains("approved (frozen)"), "file.recover restore: {err}");
    }

    #[test]
    fn matn_freeze_audit_pure_file_commands_are_reviewed() {
        // The approval freeze refuses mutating commands, so every **pure**
        // `file.*` command is beside the frozen document by design (pure here
        // means "no undo step", not "read-only"). This reviewed set is the
        // audit: a new pure file.* command fails until it is reviewed against
        // the freeze — handler guard (file.rename/encrypt/setAuthor and the
        // restore modes of file.versions/file.recover), or a deliberate place
        // on this list with its reasoning. file.save writes
        // the frozen bytes unchanged (an approved document is never
        // restamped); the rest only read, export, print, switch documents,
        // recover, or write somewhere other than the approved file. (The
        // fingerprint would catch silent rewrites regardless.)
        const REVIEWED: &[&str] = &[
            "file.accessibility",
            "file.autosave",
            "file.close",
            "file.closeDocument",
            "file.compatibility",
            "file.encrypt",
            "file.exportPdf",
            "file.exportPng",
            "file.info",
            "file.listDirectory",
            "file.listTemplates",
            "file.new",
            "file.newFromTemplate",
            "file.open",
            "file.options",
            "file.print",
            "file.printMarkup",
            "file.printPdf",
            "file.privacy",
            "file.recover",
            "file.rename",
            "file.save",
            "file.saveAs",
            "file.saveTemplate",
            "file.setAuthor",
            "file.share",
            "file.strictReport",
            "file.versions",
        ];
        let reg = crate::cmd::registry();
        let mut pure: Vec<&str> = reg.all().iter().filter(|spec| spec.id.starts_with("file.") && !spec.mutates).map(|spec| spec.id).collect();
        pure.sort_unstable();
        assert_eq!(pure.as_slice(), REVIEWED, "pure file.* commands changed: review each against the Matn approval freeze");
    }

    #[test]
    fn matn_parties_are_validated_loudly() {
        let dir = tmp_dir("parties");
        let office = dir.join("office.sqlite3");
        let mut s = Session::new(Document::new());
        for bad in [
            json!({"office": office, "parties": [{"role": "x"}]}),
            json!({"office": office, "parties": "name"}),
            json!({"office": office, "parties": [""]}),
            json!({"office": office, "parties": [42]}),
        ] {
            let err = s.run("matn.contract", &bad).unwrap_err();
            assert!(err.to_string().contains("`parties`"), "{bad}: {err}");
        }
    }

    #[test]
    fn matn_manifest_unknown_kind_or_case_is_an_error() {
        let mut s = filled_form();
        for manifest in [
            json!({"variables": [{"tag": "amount", "kind": "money", "mandatory": true}]}),
            json!({"variables": [{"tag": "amount", "kind": "amount", "case": "genn", "mandatory": true}]}),
            json!({"variables": [{"tag": "amount", "kind": "amount", "mandatory": true}], "structures": [{"token": "block"}]}),
        ] {
            let err = s.run("matn.approve", &json!({"manifest": manifest, "path": "x.docx", "office": "x.sqlite3"})).unwrap_err();
            assert!(err.to_string().contains("invalid manifest"), "{err}");
        }
    }
}

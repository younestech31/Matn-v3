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
//!   SHA-256 of the **final saved `.docx` bytes**. The document itself carries
//!   only `matn.contract_id`, `matn.approval_id`, `matn.signer`,
//!   `matn.approved_at`, `matn.revision` — never a hash of itself. While approved,
//!   `Session` refuses every mutation except `matn.newVersion` (see
//!   `cmd::protect`), and `file.save` does not restamp the frozen document, so
//!   the fingerprinted bytes are the bytes that ship. `matn.verify` hashes the
//!   actual file bytes against the SQLite record. That hash is file integrity,
//!   not a legal digital signature;
//! - `matn.newVersion` never unfreezes the approved original: it transforms a
//!   clone (attestation cleared, revision + 1, controls unlocked, protection
//!   lifted), writes it as a **new working copy file**, and adopts the clone.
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
use wordcraft_doc::control::{ControlLock, ControlRange};
use wordcraft_doc::para::{InlineObject, OBJ};
use wordcraft_doc::props::CharProps;
use wordcraft_doc::section::NumFormat;
use wordcraft_doc::{Document, Pos, StoryRef};

use crate::{CmdError, CmdResult, CommandSpec, Selection, Session, p};

const LOC: &str = "Matn › Office";

const STATE_PROP: &str = "matn.state";
const REVISION_PROP: &str = "matn.revision";
const CONTRACT_ID_PROP: &str = "matn.contract_id";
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
    const SET_AMOUNT: &str =
        r#"{"tag": string, "value": string | number, "kind"?: "amount" | "area" | "count" | "date" | "year", "case"?: "nom" | "gen"}"#;
    const APPROVE: &str = r#"{"signer"?: string, "office"?: string (SQLite path), "path"?: string (approved file to write), "contractId"?: string, "type"?: string, "value"?: string | number (authorized value), "parties"?: [{"name": string, "role"?: string}], "manifestPath"?: string, "manifest"?: object}"#;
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

fn state_of(s: &Session) -> String {
    s.doc.custom_prop(STATE_PROP).unwrap_or("drafted").to_string()
}

fn revision_of(s: &Session) -> i64 {
    s.doc.custom_prop(REVISION_PROP).and_then(|v| v.parse().ok()).unwrap_or(1).max(1)
}

fn not_approved(s: &Session) -> Option<&'static str> {
    if state_of(s) == "approved" { Some("the document is approved (frozen): use matn.newVersion to start a new revision") } else { None }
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

/// The body controls tagged `tag`; an error when there are none or any is locked.
fn tagged_controls(s: &mut Session, tag: &str) -> Result<Vec<ControlRange>, CmdError> {
    let ranges: Vec<ControlRange> = s.doc.control_ranges(StoryRef::Body).into_iter().filter(|r| r.control.tag == tag).collect();
    if ranges.is_empty() {
        return Err(CmdError::Failed(format!("matn: no content control with tag {tag:?} in the document body")));
    }
    if ranges.iter().any(|r| !r.control.lock.can_edit()) {
        s.status = CANT_EDIT.to_string();
        return Err(CmdError::Failed(format!("matn: the content control {tag:?} can't be edited (locked)")));
    }
    Ok(ranges)
}

/// Fill every body content control tagged `tag` with `text`, last first so earlier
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

/// Whether a control content field is a valid tafqit field of exactly `kind`
/// (and case): right switch, and a source value the wording core accepts.
fn tafqit_field_valid(instr: &str, kind: &str, genitive: bool) -> bool {
    let Some((_, fmt)) = switch_for(kind, genitive) else { return false };
    wordcraft_layout::fields::format_switch(instr) == Some(fmt) && tafqit_display(kind, genitive, field_source(instr)).is_some()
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
    let (switch, _) = switch_for(kind, genitive).expect("kind checked above");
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

/// The office path when the command must open (and possibly create) the sidecar.
fn office_required(s: &Session, v: &Value, what: &str) -> Result<PathBuf, CmdError> {
    office_path_opt(s, v).ok_or_else(|| {
        CmdError::Params(format!("{what}: no office database configured (pass `office`, set MATN_OFFICE_PATH, or open the document from a file)"))
    })
}

fn parse_parties(v: &Value) -> Vec<(String, String)> {
    match v.get("parties").and_then(Value::as_array) {
        Some(list) => list
            .iter()
            .filter_map(|p| match p {
                Value::String(name) => Some((name.clone(), String::new())),
                Value::Object(_) => {
                    let name = p::str(p, "name")?;
                    Some((name.to_string(), p::str(p, "role").unwrap_or("").to_string()))
                }
                _ => None,
            })
            .collect(),
        None => Vec::new(),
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

fn lock_controls(doc: &mut Document, tags: Option<&HashSet<String>>) {
    let ranges = doc.control_ranges(StoryRef::Body);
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

fn unlock_controls(doc: &mut Document) {
    let ranges = doc.control_ranges(StoryRef::Body);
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
            let kind = var.get("kind").and_then(Value::as_str).unwrap_or("text").to_string();
            let genitive = var.get("case").and_then(Value::as_str).is_some_and(|c| c.eq_ignore_ascii_case("gen"));
            let mandatory = var.get("mandatory").and_then(Value::as_bool).or_else(|| var.get("required").and_then(Value::as_bool)).unwrap_or(true);
            Ok(ManifestVar { tag, kind, genitive, mandatory })
        })
        .collect::<Result<Vec<_>, CmdError>>()?;
    let structures: HashSet<String> = value
        .get("structures")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|st| st.get("tag").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default();
    Ok(Manifest { key: value.get("key").and_then(Value::as_str).unwrap_or("").to_string(), vars, structures })
}

/// The manifest from `manifestPath` (read from disk) or inline `manifest`;
/// `None` when neither is given (the synthetic-document fallback gate).
fn load_manifest(v: &Value) -> Result<Option<Manifest>, CmdError> {
    if let Some(path) = p::str(v, "manifestPath") {
        let text = crate::io::read_file(path)
            .and_then(|b| String::from_utf8(b).map_err(|e| e.to_string()))
            .map_err(|e| CmdError::Failed(format!("matn.approve: cannot read manifest {path:?}: {e}")))?;
        let value: Value = serde_json::from_str(&text).map_err(|e| CmdError::Failed(format!("matn.approve: manifest {path:?} is not JSON: {e}")))?;
        return parse_manifest(&value).map(Some);
    }
    match v.get("manifest") {
        Some(m) if !m.is_null() => parse_manifest(m).map(Some),
        _ => Ok(None),
    }
}

/// The approval gate. With a manifest: every mandatory variable must be filled
/// in its declared form (a text control holding real content; a tafqit control
/// holding a valid field of the manifest's kind and case), and the contract must
/// have real content. Without one: the slice-1 scan (synthetic documents only).
fn approve_gate(s: &Session, manifest: Option<&Manifest>) -> Result<Option<HashSet<String>>, CmdError> {
    if s.doc.plain_text(StoryRef::Body).trim().is_empty() {
        return Err(CmdError::Disabled("matn.approve: the document body is empty".into()));
    }
    let controls = s.doc.control_ranges(StoryRef::Body);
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
                    let valid =
                        occ.iter().all(|r| control_field(&s.doc, r).is_some_and(|(instr, _)| tafqit_field_valid(&instr, &var.kind, var.genitive)));
                    if !valid {
                        problems.push(format!("{}: invalid tafqit field", var.tag));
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

/// The freeze/write/record/promote tail of `matn.approve`, split out so the
/// caller can restore the session untouched on any failure. Returns the
/// SHA-256 of the final file bytes and the recorded approval.
#[allow(clippy::too_many_arguments)]
fn approve_finish(
    s: &mut Session,
    db: &mut office::Office,
    contract_id: i64,
    reference: &str,
    revision: i64,
    number: &str,
    signer: &str,
    now: &str,
    lock_tags: Option<&HashSet<String>>,
    target: &Path,
    pending: &Path,
) -> Result<(String, office::Approval), CmdError> {
    // Freeze, then stamp the attestation identity (never the hash).
    s.run("review.restrict", &json!({"mode": "readOnly"}))?;
    lock_controls(&mut s.doc, lock_tags);
    s.doc.set_custom_prop(STATE_PROP, "approved");
    s.doc.set_custom_prop(REVISION_PROP, &revision.to_string());
    s.doc.set_custom_prop(CONTRACT_ID_PROP, reference);
    s.doc.set_custom_prop(APPROVAL_ID_PROP, number);
    s.doc.set_custom_prop(SIGNER_PROP, signer);
    s.doc.set_custom_prop(APPROVED_AT_PROP, now);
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
        .record_approval(contract_id, revision, number, &hash, &target.to_string_lossy(), signer, now)
        .map_err(|e| {
            CmdError::Failed(format!(
                "matn.approve: the office record could not be written ({e}); nothing was approved. The pending file at {} was not promoted — retry the approval or remove it",
                pending.display()
            ))
        })?;

    // Promote the pending bytes to the final path atomically (safe_save). If
    // that fails, compensate by deleting the approval record — no record may
    // stand without its file — and say where the approved bytes are.
    if let Err(e) = crate::io::write_file(&target.to_string_lossy(), &bytes) {
        return match db.delete_approval(contract_id, revision, now) {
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
/// The document carries the contract id, attestation number, signer, time and
/// revision — never the final hash.
fn approve(s: &mut Session, v: &Value) -> CmdResult {
    if state_of(s) == "approved" {
        return Err(CmdError::Disabled("matn.approve: already approved".into()));
    }
    if super::protect::enforced(&s.doc) {
        return Err(CmdError::Disabled("matn.approve: stop protection before approving".into()));
    }
    let manifest = load_manifest(v)?;
    let lock_tags = approve_gate(s, manifest.as_ref())?;

    let signer = match p::str(v, "signer").map(str::trim).filter(|x| !x.is_empty()) {
        Some(x) => x.to_string(),
        None => {
            let author = s.author.trim();
            if author.is_empty() { "المكتب".to_string() } else { author.to_string() }
        }
    };
    let now = now_iso();
    let revision = revision_of(s);
    let value_cents = value_cents_param(v)?;
    let parties = parse_parties(v);
    let ctype = p::str(v, "type").unwrap_or("").to_string();
    let manifest_type = manifest.as_ref().map(|m| m.key.clone()).unwrap_or_default();

    // The approved file's path: the fingerprint is recorded over its final bytes.
    let target = p::str(v, "path").map(PathBuf::from).or_else(|| s.path.clone());
    let Some(target) = target else {
        return Err(CmdError::Params(
            "matn.approve: `path` (or a document file already open) is required: the fingerprint is recorded over the final saved bytes".into(),
        ));
    };

    // The office record first: a contract must exist before its approval can be
    // recorded, and opening the database must not leave a half-frozen document.
    // The sidecar defaults beside the approved file, never in the working directory.
    let db_path = office_path_opt(s, v).unwrap_or_else(|| office_beside(&target));
    let mut db = office::Office::open(&db_path).map_err(CmdError::Failed)?;
    let ref_key = p::str(v, "contractId").map(str::to_string).or_else(|| s.doc.custom_prop(CONTRACT_ID_PROP).map(str::to_string));
    let contract = match &ref_key {
        Some(key) => match db.find_contract(key).map_err(CmdError::Failed)? {
            Some(c) => c,
            None => db.create_contract(Some(key), &ctype, value_cents, &parties, &now).map_err(CmdError::Failed)?,
        },
        None => db.create_contract(None, &ctype, value_cents, &parties, &now).map_err(CmdError::Failed)?,
    };
    db.update_terms(contract.id, if ctype.is_empty() { &manifest_type } else { &ctype }, value_cents, &now).map_err(CmdError::Failed)?;
    db.ensure_parties(contract.id, &parties, &now).map_err(CmdError::Failed)?;
    let year = now.get(..4).unwrap_or("0000").to_string();
    let number = db.next_attestation_number(&year, revision).map_err(CmdError::Failed)?;

    // The recoverable approval protocol (YOU-209): freeze into a pending
    // file beside the final one, hash its on-disk bytes, record the approval
    // in SQLite, and promote the bytes last. Any failure restores the session
    // document exactly as it was before the attempt.
    let pending = pending_path(&target);
    crate::file_access::check_write(&target.to_string_lossy()).map_err(CmdError::Failed)?;
    let snapshot = (s.doc.clone(), s.path.clone(), s.dirty);
    let outcome =
        approve_finish(s, &mut db, contract.id, &contract.reference, revision, &number, &signer, &now, lock_tags.as_ref(), &target, &pending);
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
    Ok(json!({
        "state": "approved",
        "revision": revision,
        "signer": signer,
        "approvedAt": now,
        "approvalId": approval.number,
        "contractId": contract.reference,
        "sha256": hash,
        "path": target.to_string_lossy().into_owned(),
    }))
}

/// `matn.newVersion`: from the approved (frozen) state, open the next revision
/// as a **new working copy**. A clone is transformed (protection lifted,
/// attestation cleared, revision + 1, variable controls unlocked), written to
/// the new path (derived `-R{n}` beside the approved file when none is given),
/// and adopted as the session document. The approved original file and its
/// SQLite approval record are never touched: revision N keeps verifying.
fn new_version(s: &mut Session, v: &Value) -> CmdResult {
    if state_of(s) != "approved" {
        return Err(CmdError::Disabled("matn.newVersion: the document is not approved".into()));
    }
    let revision = revision_of(s) + 1;
    let mut next = s.doc.clone();
    let st = &mut next.settings;
    st.protection = None;
    st.protect_formatting = false;
    st.protect_hash.clear();
    unlock_controls(&mut next);
    next.set_custom_prop(STATE_PROP, "drafted");
    next.set_custom_prop(REVISION_PROP, &revision.to_string());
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
        if !db_path.is_file() {
            return Err(CmdError::Failed(format!(
                "matn.newVersion: the office database at {} does not exist; refusing to open a new revision without its record update",
                db_path.display()
            )));
        }
        let mut db = office::Office::open(&db_path)
            .map_err(|e| CmdError::Failed(format!("matn.newVersion: cannot open the office database {}: {e}", db_path.display())))?;
        let contract = db.find_contract(reference).map_err(CmdError::Failed)?.ok_or_else(|| {
            CmdError::Failed(format!(
                "matn.newVersion: office contract {reference} not found in {}; refusing to open a new revision without its record update",
                db_path.display()
            ))
        })?;
        linked = Some((db, contract.id));
    }
    if let Some(path) = &target {
        crate::io::save_path(path, &next).map_err(CmdError::Failed)?;
    }
    // The office follows the reference side hop APPROVED/INDEXED → DRAFTED for a
    // new revision, with its audit event — both propagated, never swallowed.
    if let Some((db, contract_id)) = &mut linked {
        let now = now_iso();
        let recorded = db
            .transition(*contract_id, "DRAFTED", false, None, &now)
            .and_then(|_| db.record_event(*contract_id, "new_revision", &format!("revision {revision} opened as a new working copy"), &now));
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
    let controls = s.doc.control_ranges(StoryRef::Body);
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
    let mut out = json!({
        "state": state_of(s),
        "revision": revision_of(s),
        "signer": s.doc.custom_prop(SIGNER_PROP),
        "approvedAt": s.doc.custom_prop(APPROVED_AT_PROP),
        "contractId": s.doc.custom_prop(CONTRACT_ID_PROP),
        "approvalId": s.doc.custom_prop(APPROVAL_ID_PROP),
        "variables": variables,
        "unfilled": unfilled,
        "protection": s.doc.settings.protection,
    });
    // The approval record, when the sidecar exists for this contract.
    if let Some(reference) = s.doc.custom_prop(CONTRACT_ID_PROP).map(str::to_string)
        && let Some(db_path) = office_path_opt(s, v)
        && let Ok(db) = office::Office::open_existing(&db_path)
        && let Ok(Some(contract)) = db.find_contract(&reference)
        && let Ok(Some(approval)) = db.latest_approval(contract.id)
    {
        out["approval"] = json!({
            "number": approval.number,
            "revision": approval.revision,
            "sha256": approval.sha256,
            "filePath": approval.file_path,
            "signer": approval.signer,
            "approvedAt": approval.approved_at,
        });
        out["officeState"] = json!(contract.state);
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
    let computed = match &path {
        Some(p) => match crate::io::read_file(&p.to_string_lossy()) {
            Ok(bytes) => Some(sha256_hex(&bytes)),
            Err(e) => {
                return Ok(json!({
                    "valid": false,
                    "reason": format!("cannot read {}: {e}", p.display()),
                    "stored": approval.sha256,
                    "contractId": contract.reference,
                    "revision": revision,
                }));
            }
        },
        None => Some(sha256_hex(&save_docx(&s.doc)?)),
    };
    Ok(json!({
        "valid": computed.as_deref() == Some(approval.sha256.as_str()),
        "stored": approval.sha256,
        "computed": computed,
        "approvalId": approval.number,
        "contractId": contract.reference,
        "revision": revision,
        "path": path.map(|p| p.to_string_lossy().into_owned()).or_else(|| Some(approval.file_path.clone())).filter(|p| !p.is_empty()),
    }))
}

/// `matn.contract`: deposit a new contract in the office sidecar (state
/// `DEPOSIT`), with its type, authorized value and parties when given.
fn contract_create(s: &mut Session, v: &Value) -> CmdResult {
    let mut db = office::Office::open(&office_required(s, v, "matn.contract")?).map_err(CmdError::Failed)?;
    let ctype = p::str(v, "type").unwrap_or("");
    let value_cents = value_cents_param(v)?;
    let parties = parse_parties(v);
    let reference = p::str(v, "ref").or_else(|| p::str(v, "contractId"));
    let contract = db.create_contract(reference, ctype, value_cents, &parties, &now_iso()).map_err(CmdError::Failed)?;
    Ok(contract_json(&contract))
}

/// `matn.transition`: move a contract along the nine-state lifecycle, applying
/// the params (type, value, parties, integration refs) and enforcing the
/// reference gate of the target state. Pure with respect to the document: the
/// export gate hashes the approved file; the draft gate reads the session body.
fn transition(s: &mut Session, v: &Value) -> CmdResult {
    let key = match v.get("contractId") {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err(CmdError::Params("`contractId` (string) is required".into())),
    };
    let to = p::req_str(v, "to")?;
    let mut db = office::Office::open(&office_required(s, v, "matn.transition")?).map_err(CmdError::Failed)?;
    let contract =
        db.find_contract(&key).map_err(CmdError::Failed)?.ok_or_else(|| CmdError::Failed(format!("matn.transition: unknown contract {key:?}")))?;
    db.update_terms(contract.id, p::str(v, "type").unwrap_or(""), value_cents_param(v)?, &now_iso()).map_err(CmdError::Failed)?;
    db.ensure_parties(contract.id, &parse_parties(v), &now_iso()).map_err(CmdError::Failed)?;
    db.update_refs(
        contract.id,
        p::str(v, "registrationRef").unwrap_or(""),
        p::str(v, "publicationRef").unwrap_or(""),
        p::str(v, "deliveryRef").unwrap_or(""),
        p::str(v, "archiveRef").unwrap_or(""),
        &now_iso(),
    )
    .map_err(CmdError::Failed)?;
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
    let updated = db.transition(contract.id, to, draft_exists, hash_valid, &now_iso()).map_err(CmdError::Failed)?;
    Ok(contract_json(&updated))
}

/// `matn.officeStatus`: a contract with its parties, approvals and audit trail,
/// or every contract in the sidecar.
fn office_status(s: &mut Session, v: &Value) -> CmdResult {
    let db = office::Office::open_existing(&office_required(s, v, "matn.officeStatus")?).map_err(CmdError::Failed)?;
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
            let approvals: Vec<Value> = db
                .approvals(contract.id).map_err(CmdError::Failed)?
                .into_iter()
                .map(|a| json!({"number": a.number, "revision": a.revision, "sha256": a.sha256, "filePath": a.file_path, "signer": a.signer, "approvedAt": a.approved_at}))
                .collect();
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

/// The current UTC time as `YYYY-MM-DDTHH:MM:SSZ`.
fn now_iso() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    iso_from_unix(secs)
}

/// Seconds since the Unix epoch → `YYYY-MM-DDTHH:MM:SSZ` (proleptic Gregorian civil
/// conversion).
fn iso_from_unix(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (hour, minute, second) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// SHA-256 (FIPS 180-4) over `data`, lowercase hex. Implemented here so the approval
/// attestation needs no new dependency; the round constants are the fractional parts of
/// the cube roots of the first 64 primes times 2^32 (generated exactly, one per line),
/// and the initial state below comes from the square roots of the first 8 primes.
const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256(data);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    let mut w = [0u32; 64];
    for block in msg.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) = (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(SHA256_K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_be_bytes());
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
    fn iso_from_unix_known_instants() {
        assert_eq!(iso_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_from_unix(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_from_unix(1_767_225_600), "2026-01-01T00:00:00Z");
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
        assert_eq!(run(&mut s1, "matn.status", json!({}))["state"], "approved");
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
        s.doc.control_ranges(StoryRef::Body).into_iter().all(|r| !r.control.showing_placeholder)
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

        let st = run(&mut s, "matn.status", json!({}));
        assert_eq!(st["state"], "approved");
        assert_eq!(st["variables"]["name"]["value"].as_str(), Some(TEST_NAME));
        let v = run(
            &mut s,
            "matn.verify",
            json!({"office": dir.join("office.sqlite3"), "path": dir.join("contract.docx")}),
        );
        assert_eq!(v["valid"], json!(true), "verify: {v}");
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
}

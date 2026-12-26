//! Matn office commands for the live `Session`: the Algerian notarial properties of the
//! reference Matn system (younestech31/Matn), bound into WordCraft's existing Word
//! mechanisms instead of a parallel text/XML engine.
//!
//! Binding (see `docs/reverse-engineering/word-mechanisms-map.md` and
//! `docs/adr/0001-matn-live-session-binding.md`):
//!
//! - a Matn variable is a body content control whose **tag** is the variable key;
//!   `matn.fill` / `matn.setAmount` write the control's content (once per repetition)
//!   and record the canonical value in the `matn.vars` document custom property;
//! - tafqit (تفقيط) renders the words **with the digits** into the control while the
//!   numeric value stays available in `matn.vars` — never a pasted text run that loses
//!   the number;
//! - approval (`matn.approve`) refuses while a variable still shows its placeholder,
//!   records signer/time/revision and the SHA-256 of the saved `.docx` bytes in custom
//!   properties (`matn.state`, `matn.signer`, `matn.approved_at`, `matn.revision`,
//!   `matn.sha256`), then freezes the document with the real Restrict Editing
//!   (`review.restrict`, readOnly); `matn.verify` recomputes the hash on a clone with
//!   the stored hash blanked and the save stamps (core properties, zoom) normalized
//!   away — `file.save` restamps them on every write, like Word — so the attestation
//!   agrees in-session and after the approved file is saved and reopened;
//! - `matn.newVersion` starts the next revision (the reference `-R2` step): it stops
//!   the protection, clears the attestation and bumps `matn.revision`, keeping the
//!   variable values for editing.
//!
//! The office data that in Matn lives in SQLite (persons, vault, audit, attestation
//! numbering) is a later side layer; the document in the session stays the contract.

pub mod letters;

use serde_json::{Value, json};
use wordcraft_doc::control::ControlRange;
use wordcraft_doc::props::CharProps;
use wordcraft_doc::{Document, Pos, StoryRef};

use crate::{CmdError, CmdResult, CommandSpec, Selection, Session, p};

const LOC: &str = "Matn › Office";

const STATE_PROP: &str = "matn.state";
const REVISION_PROP: &str = "matn.revision";
const VARS_PROP: &str = "matn.vars";
const SIGNER_PROP: &str = "matn.signer";
const APPROVED_AT_PROP: &str = "matn.approved_at";
const SHA256_PROP: &str = "matn.sha256";

const CANT_EDIT: &str = "The contents of this content control can't be edited.";

pub fn specs() -> Vec<CommandSpec> {
    const FILL: &str = r#"{"tag": string, "value": string}"#;
    const SET_AMOUNT: &str = r#"{"tag": string, "value": string | number, "kind"?: "amount" | "area" | "count" | "date" | "year", "case"?: "nom" | "gen", "withNumbers"?: bool, "currency"?: string}"#;
    const APPROVE: &str = r#"{"signer"?: string}"#;
    vec![
        CommandSpec::new("matn.fill", "Matn: Fill Variable", LOC, fill).params(FILL).when(not_approved),
        CommandSpec::new("matn.setAmount", "Matn: Set Amount (Tafqit)", LOC, set_amount).params(SET_AMOUNT).when(not_approved),
        CommandSpec::new("matn.approve", "Matn: Approve (Freeze)", LOC, approve).params(APPROVE).when(not_approved),
        CommandSpec::new("matn.newVersion", "Matn: New Revision", LOC, new_version),
        CommandSpec::new("matn.status", "Matn: Status", LOC, status).pure(),
        CommandSpec::new("matn.verify", "Matn: Verify Approval", LOC, verify).pure(),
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

fn vars_of(s: &Session) -> serde_json::Map<String, Value> {
    s.doc.custom_prop(VARS_PROP).and_then(|v| serde_json::from_str::<Value>(v).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn store_var(s: &mut Session, tag: &str, stored: &str) {
    let mut vars = vars_of(s);
    vars.insert(tag.to_string(), Value::String(stored.to_string()));
    s.doc.set_custom_prop(VARS_PROP, &Value::Object(vars).to_string());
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

/// Fill every body content control tagged `tag` with `text`, last first so earlier
/// positions stay valid. Returns the count filled and the position after the first
/// (earliest) filled control, for the caret.
fn fill_tag(s: &mut Session, tag: &str, text: &str) -> Result<(usize, Pos), CmdError> {
    let mut ranges: Vec<ControlRange> = s.doc.control_ranges(StoryRef::Body).into_iter().filter(|r| r.control.tag == tag).collect();
    if ranges.is_empty() {
        return Err(CmdError::Failed(format!("matn: no content control with tag {tag:?} in the document body")));
    }
    if ranges.iter().any(|r| !r.control.lock.can_edit()) {
        s.status = CANT_EDIT.to_string();
        return Err(CmdError::Failed(format!("matn: the content control {tag:?} can't be edited (locked)")));
    }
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

fn value_to_raw(v: &Value) -> Result<String, CmdError> {
    match v.get("value") {
        Some(Value::String(x)) => Ok(x.clone()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        _ => Err(CmdError::Params("`value` (string or number) is required".into())),
    }
}

/// `matn.fill`: set the content of every control with this tag to `value`, and record
/// `value` as the variable's stored value.
fn fill(s: &mut Session, v: &Value) -> CmdResult {
    let tag = p::req_str(v, "tag")?.to_string();
    let value = p::req_str(v, "value")?.to_string();
    let (filled, end) = fill_tag(s, &tag, &value)?;
    store_var(s, &tag, &value);
    s.sel = Selection::caret(end);
    Ok(json!({"tag": tag, "value": value, "filled": filled}))
}

/// `matn.setAmount`: tafqit a value into the control(s) tagged `tag`. The control shows
/// the words with the digits; `matn.vars` keeps the canonical numeric value.
fn set_amount(s: &mut Session, v: &Value) -> CmdResult {
    let tag = p::req_str(v, "tag")?.to_string();
    let raw = value_to_raw(v)?;
    let kind = p::str(v, "kind").unwrap_or("amount");
    let case = match p::str(v, "case") {
        None => letters::Case::Nom,
        Some(c) => letters::Case::parse(c).map_err(|e| CmdError::Params(format!("`case`: {e}")))?,
    };
    let with_numbers = p::bool(v, "withNumbers").unwrap_or(true);
    let currency = p::str(v, "currency").unwrap_or(letters::DEFAULT_CURRENCY);
    let bad = |e: String| CmdError::Failed(e);
    let (stored, display) = match kind {
        "amount" => {
            let cents = letters::parse_amount_cents(&raw).map_err(bad)?;
            (letters::canonical_amount(cents), letters::amount_words_cents(cents, currency, case, with_numbers))
        }
        "area" => {
            let cents = letters::parse_amount_cents_area(&raw).map_err(bad)?;
            (letters::canonical_amount(cents), letters::area_words_cents(cents, case, with_numbers))
        }
        "count" => {
            let cents = letters::parse_amount_cents(&raw).map_err(bad)?;
            if cents.rem_euclid(100) != 0 {
                return Err(CmdError::Failed("العدد يجب أن يكون صحيحًا".into()));
            }
            let n = cents / 100;
            (n.to_string(), letters::number_to_words(n, case, with_numbers).map_err(bad)?)
        }
        "date" => {
            let d = letters::parse_date(&raw).map_err(bad)?;
            (letters::iso_date(&d), letters::date_to_words(&d, case, with_numbers))
        }
        "year" => {
            let d = letters::parse_date(&raw).map_err(bad)?;
            (d.year.to_string(), letters::year_to_words(&d, with_numbers))
        }
        other => {
            return Err(CmdError::Params(format!("unknown `kind` {other:?}: amount, area, count, date or year")));
        }
    };
    let (filled, end) = fill_tag(s, &tag, &display)?;
    store_var(s, &tag, &stored);
    s.sel = Selection::caret(end);
    Ok(json!({"tag": tag, "kind": kind, "stored": stored, "display": display, "filled": filled}))
}

fn save_docx(doc: &Document) -> Result<Vec<u8>, CmdError> {
    crate::io::save_bytes_opts("contract.docx", doc, &crate::io::ExportOptions::default()).map_err(CmdError::Failed)
}

/// The approval digest: SHA-256 over the saved `.docx` bytes with the stored hash
/// blanked and the save stamps normalized away. `file.save` restamps the core
/// properties (modified/created/last modified by/revision) and the zoom on every
/// write, as Word does; blanking them here — in the approval preimage and in every
/// verification alike — is what lets `matn.verify` agree in-session and after the
/// approved file is saved and reopened.
fn attestation_digest(doc: &Document) -> Result<String, CmdError> {
    let mut doc = doc.clone();
    doc.set_custom_prop(SHA256_PROP, "");
    doc.core.modified.clear();
    doc.core.created.clear();
    doc.core.last_modified_by.clear();
    doc.core.revision = 0;
    doc.settings.zoom = None;
    Ok(sha256_hex(&save_docx(&doc)?))
}

/// `matn.approve`: the reference approval gate (no variable left at its placeholder, a
/// non-empty body), then signer/time/revision + the SHA-256 of the saved bytes into
/// custom properties, then the real Restrict Editing freeze (readOnly, no password).
fn approve(s: &mut Session, v: &Value) -> CmdResult {
    if state_of(s) == "approved" {
        return Err(CmdError::Disabled("matn.approve: already approved".into()));
    }
    if super::protect::enforced(&s.doc) {
        return Err(CmdError::Disabled("matn.approve: stop protection before approving".into()));
    }
    let controls = s.doc.control_ranges(StoryRef::Body);
    if controls.is_empty() {
        return Err(CmdError::Disabled("matn.approve: the document has no Matn variables (content controls)".into()));
    }
    let unfilled: Vec<String> = controls.iter().filter(|r| r.control.showing_placeholder).map(|r| r.control.tag.clone()).collect();
    if !unfilled.is_empty() {
        return Err(CmdError::Disabled(format!("matn.approve: unfilled variables: {}", unfilled.join(", "))));
    }
    if s.doc.plain_text(StoryRef::Body).trim().is_empty() {
        return Err(CmdError::Disabled("matn.approve: the document body is empty".into()));
    }
    let signer = match p::str(v, "signer").map(str::trim).filter(|x| !x.is_empty()) {
        Some(x) => x.to_string(),
        None => {
            let author = s.author.trim();
            if author.is_empty() { "المكتب".to_string() } else { author.to_string() }
        }
    };
    let revision = revision_of(s);
    s.run("review.restrict", &json!({"mode": "readOnly"}))?;
    let approved_at = now_iso();
    s.doc.set_custom_prop(STATE_PROP, "approved");
    s.doc.set_custom_prop(REVISION_PROP, &revision.to_string());
    s.doc.set_custom_prop(SIGNER_PROP, &signer);
    s.doc.set_custom_prop(APPROVED_AT_PROP, &approved_at);
    let hash = attestation_digest(&s.doc)?;
    s.doc.set_custom_prop(SHA256_PROP, &hash);
    Ok(json!({
        "state": "approved",
        "revision": revision,
        "signer": signer,
        "approvedAt": approved_at,
        "sha256": hash,
    }))
}

/// `matn.newVersion`: from the approved (frozen) state, stop the protection, clear the
/// attestation and bump the revision, keeping the variable values — the reference
/// `APPROVED → DRAFTED` new-revision step (its `-R2` suffix).
fn new_version(s: &mut Session, _v: &Value) -> CmdResult {
    if state_of(s) != "approved" {
        return Err(CmdError::Disabled("matn.newVersion: the document is not approved".into()));
    }
    let revision = revision_of(s) + 1;
    s.run("review.restrict", &json!({"stop": true}))?;
    s.doc.set_custom_prop(STATE_PROP, "drafted");
    s.doc.set_custom_prop(REVISION_PROP, &revision.to_string());
    s.doc.remove_custom_prop(SHA256_PROP);
    s.doc.remove_custom_prop(APPROVED_AT_PROP);
    s.doc.remove_custom_prop(SIGNER_PROP);
    Ok(json!({"state": "drafted", "revision": revision}))
}

/// `matn.status`: the Matn state recorded in the document, its variables and what is
/// still unfilled.
fn status(s: &mut Session, _v: &Value) -> CmdResult {
    let variables = vars_of(s);
    let unfilled: Vec<String> =
        s.doc.control_ranges(StoryRef::Body).into_iter().filter(|r| r.control.showing_placeholder).map(|r| r.control.tag).collect();
    Ok(json!({
        "state": state_of(s),
        "revision": revision_of(s),
        "signer": s.doc.custom_prop(SIGNER_PROP),
        "approvedAt": s.doc.custom_prop(APPROVED_AT_PROP),
        "sha256": s.doc.custom_prop(SHA256_PROP),
        "variables": variables,
        "unfilled": unfilled,
        "protection": s.doc.settings.protection,
    }))
}

/// `matn.verify`: recompute the approval hash exactly as approval computed it
/// (stored hash blanked, save stamps normalized — see [`attestation_digest`]) and
/// compare.
fn verify(s: &mut Session, _v: &Value) -> CmdResult {
    let stored = s.doc.custom_prop(SHA256_PROP).unwrap_or("").to_string();
    if stored.is_empty() {
        return Ok(json!({"valid": false, "reason": "not approved (no matn.sha256)"}));
    }
    let computed = attestation_digest(&s.doc)?;
    Ok(json!({"valid": computed == stored, "stored": stored, "computed": computed}))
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
    use serde_json::{Value, json};
    use wordcraft_doc::{Document, StoryRef};

    use super::*;
    use crate::Session;

    const AMOUNT_WORDS: &str = "خمسة آلاف وثمانمائة وثمانية وثمانون دينار جزائري وأربعة وستون سنتيم (5,888.64 دج)";
    const DATE_WORDS: &str = "الرابع مارس عام ألفان وستة وعشرون (2026-03-04)";
    const TEST_NAME: &str = "أحمد بن يوسف";
    const TEST_SIGNER: &str = "الأستاذ محمد";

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
        // `matn.verify` recomputes the approval hash over a re-save, so the `.docx`
        // writer must produce identical bytes for an unchanged document.
        let mut s = filled_form();
        let first = save_docx(&s.doc).unwrap();
        let second = save_docx(&s.doc).unwrap();
        assert_eq!(first, second);
        assert_eq!(sha256_hex(&first), sha256_hex(&second));
        run(&mut s, "text.insert", json!({"text": " "}));
        let third = save_docx(&s.doc).unwrap();
        assert_ne!(sha256_hex(&first), sha256_hex(&third));
    }

    #[test]
    fn matn_end_to_end() {
        let mut s = session_with_form();
        let r = run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": "5888.64"}));
        assert_eq!(r["display"], AMOUNT_WORDS);
        assert_eq!(r["stored"], "5888.64");
        assert_eq!(r["filled"], 1);
        run(&mut s, "matn.fill", json!({"tag": "name", "value": TEST_NAME}));
        let r = run(&mut s, "matn.setAmount", json!({"tag": "date", "value": "2026-03-04", "kind": "date"}));
        assert_eq!(r["display"], DATE_WORDS);
        assert_eq!(r["stored"], "2026-03-04");

        let st = run(&mut s, "matn.status", json!({}));
        assert_eq!(st["state"], "drafted");
        assert_eq!(st["variables"]["amount"], "5888.64");
        assert_eq!(st["variables"]["date"], "2026-03-04");
        assert_eq!(st["variables"]["name"], TEST_NAME);
        assert!(st["unfilled"].as_array().is_some_and(|a| a.is_empty()));
        let body = body_text(&s);
        assert!(body.contains(AMOUNT_WORDS), "body: {body}");
        assert!(body.contains(TEST_NAME), "body: {body}");
        assert!(body.contains(DATE_WORDS), "body: {body}");

        let ap = run(&mut s, "matn.approve", json!({"signer": TEST_SIGNER}));
        assert_eq!(ap["state"], "approved");
        assert_eq!(ap["revision"], 1);
        assert_eq!(ap["signer"], TEST_SIGNER);
        assert_eq!(ap["sha256"].as_str().unwrap().len(), 64);
        assert_eq!(s.doc.settings.protection.as_deref(), Some("readOnly"));

        // Frozen: typing and Matn fills are both refused, the document is unchanged.
        let frozen = body_text(&s);
        assert!(s.run("text.insert", &json!({"text": "X"})).is_err());
        assert!(s.run("matn.fill", &json!({"tag": "name", "value": "Y"})).is_err());
        assert_eq!(body_text(&s), frozen);

        let v = run(&mut s, "matn.verify", json!({}));
        assert_eq!(v["valid"], true);
        assert_eq!(v["stored"], ap["sha256"]);

        let nv = run(&mut s, "matn.newVersion", json!({}));
        assert_eq!(nv["state"], "drafted");
        assert_eq!(nv["revision"], 2);
        assert!(s.doc.settings.protection.is_none());
        run(&mut s, "text.insert", json!({"text": "!"}));
        let st = run(&mut s, "matn.status", json!({}));
        assert_eq!(st["state"], "drafted");
        assert_eq!(st["revision"], 2);
        assert!(st["sha256"].is_null());
        assert_eq!(st["variables"]["amount"], "5888.64");
    }

    #[test]
    fn matn_approve_refuses_unfilled() {
        let mut s = session_with_form();
        run(&mut s, "matn.fill", json!({"tag": "name", "value": TEST_NAME}));
        let err = s.run("matn.approve", &json!({})).unwrap_err();
        assert!(err.to_string().contains("unfilled variables: amount, date"), "err: {err}");
        assert!(s.doc.settings.protection.is_none());
        let st = run(&mut s, "matn.status", json!({}));
        assert_eq!(st["state"], "drafted");
        assert_eq!(st["unfilled"], json!(["amount", "date"]));
    }

    #[test]
    fn matn_verify_detects_tampering() {
        let mut s = filled_form();
        run(&mut s, "matn.approve", json!({"signer": TEST_SIGNER}));
        assert_eq!(run(&mut s, "matn.verify", json!({}))["valid"], true);
        // Change the recorded variables behind the attestation's back.
        s.doc.set_custom_prop(VARS_PROP, "{}");
        assert_eq!(run(&mut s, "matn.verify", json!({}))["valid"], false);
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
    }

    fn no_placeholder_showing(s: &Session) -> bool {
        s.doc.control_ranges(StoryRef::Body).into_iter().all(|r| !r.control.showing_placeholder)
    }

    #[test]
    fn matn_set_amount_kinds_and_errors() {
        let mut s = session_with_form();
        let r = run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": 1500, "kind": "count"}));
        assert_eq!(r["stored"], "1500");
        assert!(r["display"].as_str().unwrap().contains("(1,500)"));
        let r = run(&mut s, "matn.setAmount", json!({"tag": "amount", "value": "132.46", "kind": "area"}));
        assert_eq!(r["stored"], "132.46");
        assert!(s.run("matn.setAmount", &json!({"tag": "amount", "value": "abc"})).is_err());
        assert!(s.run("matn.setAmount", &json!({"tag": "amount", "value": "1.5", "kind": "count"})).is_err());
        assert!(s.run("matn.setAmount", &json!({"tag": "missing", "value": "1"})).is_err());
        assert!(s.run("matn.fill", &json!({"tag": "missing", "value": "v"})).is_err());
        assert!(s.run("matn.newVersion", &json!({})).is_err());
    }

    /// The pilot-converted official template (`assets/templates/matn/acte.docx`,
    /// manifest beside it): the converted control set must match the manifest
    /// variables exactly, and the full office flow must run on the real template.
    #[test]
    fn pilot_acte_template_acceptance() {
        let bytes = include_bytes!("../../../../assets/templates/matn/acte.docx");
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
        let fill = |s: &mut Session, tag: &str, value: &str| {
            run(s, "matn.fill", json!({"tag": tag, "value": value}));
        };
        fill(&mut s, "office_name", "الأستاذ محمد بن يوسف");
        fill(&mut s, "office_addr", "حي الاستقلال، الجزائر العاصمة");
        fill(&mut s, "type_acte", "عقد بيع عقار");
        fill(&mut s, "num_acte", "2026/0123");
        fill(&mut s, "date_acte", "2026/03/04");
        fill(&mut s, "jourmois2lettre_acte", "الرابع مارس (2026/03/04)");
        fill(&mut s, "tasjil_acte", "مسجل بالأستاذ محمد بن يوسف تحت رقم 2026/045");
        fill(&mut s, "titre", "البند الأول: التعريف بالأطراف");
        fill(&mut s, "clause", "حضر أمامنا الطرفان المذكوران أعلاه، وصرحا بقبول مضمون هذا العقد.");
        let amount = run(&mut s, "matn.setAmount", json!({"tag": "anne2lettre_acte", "value": "2026-03-04", "kind": "year"}));
        assert_eq!(amount["display"].as_str(), Some("ألفان وستة وعشرون (2026)"));
        assert_eq!(amount["stored"].as_str(), Some("2026"));
        let status = run(&mut s, "matn.status", json!({}));
        assert_eq!(status["unfilled"].as_array().expect("unfilled list").len(), 0);
        run(&mut s, "matn.approve", json!({"signer": "الأستاذ محمد بن يوسف"}));
        assert_eq!(run(&mut s, "matn.verify", json!({}))["valid"], true);
        let text = body_text(&s);
        assert!(text.contains("الأستاذ محمد بن يوسف"), "office name in body: {text}");
        assert!(text.contains("ألفان وستة وعشرون (2026)"), "year tafqit in body: {text}");
        assert!(text.contains("الرابع مارس (2026/03/04)"), "day-month words in body: {text}");
        assert!(text.contains("البند الأول: التعريف بالأطراف"), "clause title in body: {text}");
        run(&mut s, "matn.newVersion", json!({}));
        fill(&mut s, "num_acte", "2026/0124");
        run(&mut s, "matn.approve", json!({"signer": "الأستاذ محمد بن يوسف"}));
        assert_eq!(run(&mut s, "matn.verify", json!({}))["valid"], true);
        // The attestation must also survive a stamped save (`file.save` restamps
        // the core properties on every write) and a reopen.
        s.stamp_save();
        let bytes = save_docx(&s.doc).expect("save stamped acte");
        let doc = crate::io::open_bytes("acte.docx", &bytes).expect("reopen stamped acte");
        let mut s = Session::new(doc);
        assert_eq!(run(&mut s, "matn.verify", json!({}))["valid"], true);
    }

    /// `file.save` stamps core properties/zoom on every write (like Word); the
    /// approval digest normalizes those stamps away, so verification agrees
    /// after a stamped save and a reopen — and tampering is still caught there.
    #[test]
    fn matn_verify_survives_save_stamps() {
        let mut s = filled_form();
        run(&mut s, "matn.approve", json!({"signer": TEST_SIGNER}));
        s.stamp_save();
        let bytes = save_docx(&s.doc).expect("save stamped form");
        let doc = crate::io::open_bytes("contract.docx", &bytes).expect("reopen stamped form");
        let mut s = Session::new(doc);
        assert_eq!(run(&mut s, "matn.verify", json!({}))["valid"], true);
        s.doc.set_custom_prop(VARS_PROP, "{}");
        assert_eq!(run(&mut s, "matn.verify", json!({}))["valid"], false);
    }
}

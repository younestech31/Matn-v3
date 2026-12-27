//! The Matn office layer: one local SQLite sidecar beside the session (ADR-0002 §5).
//!
//! It holds **office data only** — contracts, their parties, the approval records
//! (attestation number, signer, the SHA-256 of the final approved `.docx` bytes and
//! the file path), and an audit log of lifecycle events. No contract text is copied
//! here: the document in the `Session` stays the editorial truth, and SQLite is
//! never read back into it (only the fingerprint of its final bytes is recorded).
//!
//! Lifecycle (reference `ce/lifecycle.py`): the nine states in linear order
//! `DEPOSIT → DRAFTED → APPROVED → INDEXED → EXPORTED → REGISTERED → PUBLISHED →
//! DELIVERED → ARCHIVED`, with the reference gates — indexing needs an approved
//! contract with a type, a declared (authorized) value and at least one party;
//! official export needs the indexed approval whose file hash still verifies;
//! the later hops need their reference (registration, publication, delivery,
//! archive bundle). Schema migrations run through `PRAGMA user_version`.
//!
//! Single user, single office, local file (the Windows desktop target); no sync.

use std::path::Path;

#[cfg(not(target_arch = "wasm32"))]
use rusqlite::{Connection, OpenFlags, params};

/// The schema version this build writes; bumped when tables change.
const SCHEMA_VERSION: i64 = 1;

const UNAVAILABLE: &str = "the Matn office database is unavailable on this platform (Windows desktop only)";

/// The nine lifecycle states, in order (reference `ce/lifecycle.py` `ORDER`).
pub const ORDER: [&str; 9] = ["DEPOSIT", "DRAFTED", "APPROVED", "INDEXED", "EXPORTED", "REGISTERED", "PUBLISHED", "DELIVERED", "ARCHIVED"];

/// The Arabic label of a lifecycle state (reference `LABELS_AR`, shortened).
pub fn state_label_ar(state: &str) -> &'static str {
    match state {
        "DEPOSIT" => "إيداع / استقبال",
        "DRAFTED" => "مسوّدة قيد التحرير",
        "APPROVED" => "معتمد (مقفل)",
        "INDEXED" => "مفهرس في السجل",
        "EXPORTED" => "مُصدَّر",
        "REGISTERED" => "مسجَّل",
        "PUBLISHED" => "مشهَر",
        "DELIVERED" => "مُسلَّم",
        "ARCHIVED" => "مؤرشف",
        _ => "",
    }
}

/// Whether `from → to` is a legal lifecycle move: the next state in `ORDER`, or
/// the reference side transition back to `DRAFTED` when a new revision is opened
/// from an approved/indexed contract.
fn transition_allowed(from: &str, to: &str) -> bool {
    if matches!(to, "DRAFTED") && matches!(from, "APPROVED" | "INDEXED") {
        return true; // open_new_revision
    }
    ORDER.windows(2).any(|w| w[0] == from && w[1] == to)
}

/// A contract row in the office database.
#[derive(Clone, Debug)]
pub struct Contract {
    pub id: i64,
    pub reference: String,
    pub ctype: String,
    pub state: String,
    pub value_cents: Option<i64>,
    pub registration_ref: String,
    pub publication_ref: String,
    pub delivery_ref: String,
    pub archive_ref: String,
    pub created_at: String,
    pub updated_at: String,
}

/// One party (طرف) of a contract: office data recorded for indexing, never
/// contract text.
#[derive(Clone, Debug)]
pub struct Party {
    pub name: String,
    pub role: String,
}

/// An approval (attestation) record: the external fingerprint of one approved
/// revision — the SHA-256 of the final `.docx` file bytes.
#[derive(Clone, Debug)]
pub struct Approval {
    pub id: i64,
    pub contract_id: i64,
    pub revision: i64,
    pub number: String,
    pub sha256: String,
    pub file_path: String,
    pub signer: String,
    pub approved_at: String,
}

/// One audit-log row.
#[derive(Clone, Debug)]
pub struct AuditRow {
    pub event: String,
    pub detail: String,
    pub at: String,
}

/// The office database handle. On the Windows desktop this wraps one SQLite
/// connection; the web build has no local file database and every operation
/// refuses (the product target is the Windows desktop application).
pub struct Office {
    #[cfg(not(target_arch = "wasm32"))]
    conn: Connection,
}

#[cfg(not(target_arch = "wasm32"))]
fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

#[cfg(not(target_arch = "wasm32"))]
fn row_contract(row: &rusqlite::Row<'_>) -> Result<Contract, rusqlite::Error> {
    Ok(Contract {
        id: row.get("id")?,
        reference: row.get("ref")?,
        ctype: row.get("type")?,
        state: row.get("state")?,
        value_cents: row.get("value_cents")?,
        registration_ref: row.get("registration_ref")?,
        publication_ref: row.get("publication_ref")?,
        delivery_ref: row.get("delivery_ref")?,
        archive_ref: row.get("archive_ref")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

const CONTRACT_COLS: &str = "id, ref, type, state, value_cents, registration_ref, publication_ref, delivery_ref, archive_ref, created_at, updated_at";

impl Office {
    /// Open (creating if needed) the office database at `path` and migrate it to
    /// the current schema version.
    pub fn open(path: &Path) -> Result<Office, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // The parent directory must exist (the file-access gateway owns directory
            // creation); rusqlite's error names the path when it does not.
            let conn = Connection::open(path).map_err(err)?;
            // Durable, contention-tolerant sidecar: WAL with full sync, a busy
            // timeout for the desktop+CLI overlap, and foreign keys on.
            conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA busy_timeout=5000; PRAGMA foreign_keys=ON;")
                .map_err(err)?;
            let office = Office { conn };
            office.migrate()?;
            Ok(office)
        }
    }

    /// Open an existing office database read-only (verification and status lookups
    /// never create one).
    pub fn open_existing(path: &Path) -> Result<Office, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !path.is_file() {
                return Err(format!("no office database at {}", path.display()));
            }
            let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
            Ok(Office { conn })
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn migrate(&self) -> Result<(), String> {
        let version: i64 = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(err)?;
        if version > SCHEMA_VERSION {
            return Err(format!("office database schema v{version} is newer than this build (v{SCHEMA_VERSION})"));
        }
        if version < SCHEMA_VERSION {
            self.conn
                .execute_batch(
                    "CREATE TABLE IF NOT EXISTS contracts (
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
                     CREATE TABLE IF NOT EXISTS parties (
                         id INTEGER PRIMARY KEY AUTOINCREMENT,
                         contract_id INTEGER NOT NULL REFERENCES contracts(id),
                         name TEXT NOT NULL,
                         role TEXT NOT NULL DEFAULT ''
                     );
                     CREATE TABLE IF NOT EXISTS approvals (
                         id INTEGER PRIMARY KEY AUTOINCREMENT,
                         contract_id INTEGER NOT NULL REFERENCES contracts(id),
                         revision INTEGER NOT NULL,
                         number TEXT NOT NULL,
                         sha256 TEXT NOT NULL,
                         file_path TEXT NOT NULL DEFAULT '',
                         signer TEXT NOT NULL DEFAULT '',
                         approved_at TEXT NOT NULL,
                         UNIQUE(contract_id, revision)
                     );
                     CREATE TABLE IF NOT EXISTS audit (
                         id INTEGER PRIMARY KEY AUTOINCREMENT,
                         contract_id INTEGER,
                         event TEXT NOT NULL,
                         detail TEXT NOT NULL DEFAULT '',
                         at TEXT NOT NULL
                     );",
                )
                .map_err(err)?;
            self.conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}")).map_err(err)?;
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn audit(&self, contract_id: i64, event: &str, detail: &str, now: &str) -> Result<(), String> {
        self.conn
            .execute("INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, ?2, ?3, ?4)", params![contract_id, event, detail, now])
            .map_err(err)?;
        Ok(())
    }

    /// Insert a new contract in `DEPOSIT` (إيداع) and return its row. `reference`
    /// is generated (`C-000001`…) when not given.
    pub fn create_contract(
        &mut self,
        reference: Option<&str>,
        ctype: &str,
        value_cents: Option<i64>,
        parties: &[(String, String)],
        now: &str,
    ) -> Result<Contract, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (reference, ctype, value_cents, parties, now);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.conn.transaction().map_err(err)?;
            let reference = match reference.map(str::trim).filter(|r| !r.is_empty()) {
                Some(r) => r.to_string(),
                None => {
                    let next: i64 = tx.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM contracts", [], |r| r.get(0)).map_err(err)?;
                    format!("C-{next:06}")
                }
            };
            tx.execute(
                "INSERT INTO contracts(ref, type, state, value_cents, created_at, updated_at) VALUES (?1, ?2, 'DEPOSIT', ?3, ?4, ?4)",
                params![reference, ctype, value_cents, now],
            )
            .map_err(err)?;
            let id = tx.last_insert_rowid();
            for (name, role) in parties {
                tx.execute("INSERT INTO parties(contract_id, name, role) VALUES (?1, ?2, ?3)", params![id, name, role]).map_err(err)?;
            }
            tx.execute(
                "INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, 'created', ?2, ?3)",
                params![id, format!("contract {reference} deposited"), now],
            )
            .map_err(err)?;
            tx.commit().map_err(err)?;
            self.contract_by_id(id)
        }
    }

    /// The contract with this internal id or reference, if it exists.
    pub fn find_contract(&self, key: &str) -> Result<Option<Contract>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = key;
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let found = if let Ok(id) = key.trim().parse::<i64>() { self.contract_by_id(id).ok() } else { None };
            match found {
                Some(c) => Ok(Some(c)),
                None => self
                    .conn
                    .query_row(&format!("SELECT {CONTRACT_COLS} FROM contracts WHERE ref = ?1"), params![key], row_contract)
                    .optional()
                    .map_err(err),
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn contract_by_id(&self, id: i64) -> Result<Contract, String> {
        self.conn.query_row(&format!("SELECT {CONTRACT_COLS} FROM contracts WHERE id = ?1"), params![id], row_contract).map_err(err)
    }

    /// Every contract, oldest first.
    pub fn contracts(&self) -> Result<Vec<Contract>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut stmt = self.conn.prepare(&format!("SELECT {CONTRACT_COLS} FROM contracts ORDER BY id")).map_err(err)?;
            let rows = stmt.query_map([], row_contract).map_err(err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(err)?);
            }
            Ok(out)
        }
    }

    /// The parties recorded for a contract.
    pub fn parties(&self, contract_id: i64) -> Result<Vec<Party>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = contract_id;
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut stmt = self.conn.prepare("SELECT name, role FROM parties WHERE contract_id = ?1 ORDER BY id").map_err(err)?;
            let rows = stmt.query_map(params![contract_id], |row| Ok(Party { name: row.get(0)?, role: row.get(1)? })).map_err(err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(err)?);
            }
            Ok(out)
        }
    }

    /// Record the parties of a contract that has none yet (approval supplies them
    /// once; re-approval of a later revision does not duplicate them).
    pub fn ensure_parties(&mut self, contract_id: i64, parties: &[(String, String)], now: &str) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, parties, now);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if parties.is_empty() || !self.parties(contract_id)?.is_empty() {
                return Ok(());
            }
            for (name, role) in parties {
                self.conn
                    .execute("INSERT INTO parties(contract_id, name, role) VALUES (?1, ?2, ?3)", params![contract_id, name, role])
                    .map_err(err)?;
            }
            self.audit(contract_id, "parties", &format!("{} party record(s)", parties.len()), now)
        }
    }

    /// Fill in the contract's type and authorized (declared) value when given;
    /// empty/none means "leave as is".
    pub fn update_terms(&mut self, contract_id: i64, ctype: &str, value_cents: Option<i64>, now: &str) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, ctype, value_cents, now);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !ctype.trim().is_empty() {
                self.conn.execute("UPDATE contracts SET type = ?2, updated_at = ?3 WHERE id = ?1", params![contract_id, ctype, now]).map_err(err)?;
            }
            if let Some(v) = value_cents {
                self.conn
                    .execute("UPDATE contracts SET value_cents = ?2, updated_at = ?3 WHERE id = ?1", params![contract_id, v, now])
                    .map_err(err)?;
            }
            Ok(())
        }
    }

    /// Store the registration/publication/delivery/archive references a later
    /// lifecycle hop gates on (the reference's integration refs).
    pub fn update_refs(
        &mut self,
        contract_id: i64,
        registration_ref: &str,
        publication_ref: &str,
        delivery_ref: &str,
        archive_ref: &str,
        now: &str,
    ) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, registration_ref, publication_ref, delivery_ref, archive_ref, now);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let set = |column: &str, value: &str| -> Result<(), String> {
                if value.trim().is_empty() {
                    return Ok(());
                }
                self.conn
                    .execute(&format!("UPDATE contracts SET {column} = ?2, updated_at = ?3 WHERE id = ?1"), params![contract_id, value, now])
                    .map_err(err)?;
                Ok(())
            };
            set("registration_ref", registration_ref)?;
            set("publication_ref", publication_ref)?;
            set("delivery_ref", delivery_ref)?;
            set("archive_ref", archive_ref)
        }
    }

    /// The next attestation number for `year` (`ATT-2026-0001`, with `-R2`… for a
    /// later revision — the reference `attestation_number`), counting the
    /// approvals already recorded that year.
    pub fn next_attestation_number(&self, year: &str, revision: i64) -> Result<String, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (year, revision);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let count: i64 = self
                .conn
                .query_row("SELECT COUNT(*) FROM approvals WHERE substr(approved_at, 1, 4) = ?1", params![year], |r| r.get(0))
                .map_err(err)?;
            let rev = if revision > 1 { format!("-R{revision}") } else { String::new() };
            Ok(format!("ATT-{year}-{:04}{rev}", count + 1))
        }
    }

    /// Record the approval of one revision: the attestation row with the final
    /// file's SHA-256, the contract moving to `APPROVED`, and an audit entry —
    /// atomically. The approved file's own record is never touched afterwards:
    /// a new revision inserts a new row.
    #[allow(clippy::too_many_arguments)]
    pub fn record_approval(
        &mut self,
        contract_id: i64,
        revision: i64,
        number: &str,
        sha256: &str,
        file_path: &str,
        signer: &str,
        approved_at: &str,
    ) -> Result<Approval, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, revision, number, sha256, file_path, signer, approved_at);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.conn.transaction().map_err(err)?;
            tx.execute(
                "INSERT INTO approvals(contract_id, revision, number, sha256, file_path, signer, approved_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![contract_id, revision, number, sha256, file_path, signer, approved_at],
            )
            .map_err(err)?;
            let id = tx.last_insert_rowid();
            tx.execute("UPDATE contracts SET state = 'APPROVED', updated_at = ?2 WHERE id = ?1", params![contract_id, approved_at]).map_err(err)?;
            tx.execute(
                "INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, 'approved', ?2, ?3)",
                params![contract_id, format!("{number} revision {revision} approved by {signer}"), approved_at],
            )
            .map_err(err)?;
            tx.commit().map_err(err)?;
            Ok(Approval {
                id,
                contract_id,
                revision,
                number: number.to_string(),
                sha256: sha256.to_string(),
                file_path: file_path.to_string(),
                signer: signer.to_string(),
                approved_at: approved_at.to_string(),
            })
        }
    }

    /// Compensate a recorded approval whose final file could not be written
    /// (the `matn.approve` promotion step): delete the approval row and move
    /// the contract back to `DRAFTED`, atomically, with an audit entry. The
    /// pending file holding the approved bytes is the caller's concern.
    pub fn delete_approval(&mut self, contract_id: i64, revision: i64, now: &str) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, revision, now);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.conn.transaction().map_err(err)?;
            let removed = tx
                .execute("DELETE FROM approvals WHERE contract_id = ?1 AND revision = ?2", params![contract_id, revision])
                .map_err(err)?;
            if removed == 0 {
                return Err(format!("no approval record for contract {contract_id} revision {revision}"));
            }
            tx.execute("UPDATE contracts SET state = 'DRAFTED', updated_at = ?2 WHERE id = ?1", params![contract_id, now])
                .map_err(err)?;
            tx.execute(
                "INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, 'approval_compensated', ?2, ?3)",
                params![contract_id, format!("approval record for revision {revision} removed: final file could not be written"), now],
            )
            .map_err(err)?;
            tx.commit().map_err(err)?;
            Ok(())
        }
    }

    /// The approval record of one contract revision, if it was approved.
    pub fn approval_for(&self, contract_id: i64, revision: i64) -> Result<Option<Approval>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, revision);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.conn
                .query_row(
                    "SELECT id, contract_id, revision, number, sha256, file_path, signer, approved_at
                     FROM approvals WHERE contract_id = ?1 AND revision = ?2",
                    params![contract_id, revision],
                    row_approval,
                )
                .optional()
                .map_err(err)
        }
    }

    /// The newest approval record of a contract.
    pub fn latest_approval(&self, contract_id: i64) -> Result<Option<Approval>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = contract_id;
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.conn
                .query_row(
                    "SELECT id, contract_id, revision, number, sha256, file_path, signer, approved_at
                     FROM approvals WHERE contract_id = ?1 ORDER BY revision DESC LIMIT 1",
                    params![contract_id],
                    row_approval,
                )
                .optional()
                .map_err(err)
        }
    }

    /// Every approval of a contract, oldest revision first.
    pub fn approvals(&self, contract_id: i64) -> Result<Vec<Approval>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = contract_id;
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, contract_id, revision, number, sha256, file_path, signer, approved_at
                     FROM approvals WHERE contract_id = ?1 ORDER BY revision",
                )
                .map_err(err)?;
            let rows = stmt.query_map(params![contract_id], row_approval).map_err(err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(err)?);
            }
            Ok(out)
        }
    }

    /// A lifecycle transition with the reference gate for the target state.
    /// `draft_exists` says the session holds a draft document; `hash_valid` is
    /// the caller's check that the approved file's bytes still match the stored
    /// fingerprint (`Some(true)` only when a file was hashed and matched).
    pub fn transition(&mut self, contract_id: i64, to: &str, draft_exists: bool, hash_valid: Option<bool>, now: &str) -> Result<Contract, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, to, draft_exists, hash_valid, now);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let to = to.trim().to_ascii_uppercase();
            if !ORDER.contains(&to.as_str()) {
                return Err(format!("unknown lifecycle state {to:?}: {}", ORDER.join(", ")));
            }
            let contract = self.contract_by_id(contract_id)?;
            if !transition_allowed(&contract.state, &to) {
                return Err(format!("invalid transition {} → {to}", contract.state));
            }
            let latest = self.latest_approval(contract_id)?;
            let refuse = |reason: String| -> Result<Contract, String> { Err(format!("transition {} → {to} refused: {reason}", contract.state)) };
            match to.as_str() {
                "DRAFTED" => {
                    // DEPOSIT → DRAFTED needs a draft; APPROVED/INDEXED → DRAFTED is
                    // the new-revision side hop and needs none.
                    if contract.state == "DEPOSIT" && !draft_exists {
                        return refuse("لا توجد مسوّدة محفوظة".into());
                    }
                }
                "APPROVED" => {
                    // Only matn.approve (the document gate + freeze) may approve:
                    // the office row follows an existing approval record.
                    if latest.is_none() {
                        return refuse("العقد غير معتمد بعد — اعتمد الوثيقة أولًا (matn.approve)".into());
                    }
                }
                "INDEXED" => {
                    let mut reasons: Vec<String> = Vec::new();
                    if latest.is_none() {
                        reasons.push("يجب اعتماد المسوّدة وتوقيعها قبل الفهرسة".into());
                    }
                    if contract.ctype.trim().is_empty() {
                        reasons.push("نوع العقد غير محدد".into());
                    }
                    if contract.value_cents.is_none() {
                        reasons.push("القيمة المصرحة غير محددة".into());
                    }
                    if self.parties(contract_id)?.is_empty() {
                        reasons.push("الطرف الأول مطلوب للفهرسة".into());
                    }
                    if !reasons.is_empty() {
                        return refuse(reasons.join("؛ "));
                    }
                }
                "EXPORTED" => {
                    if latest.is_none() {
                        return refuse("الإصدار غير معتمد — لا يمكن التصدير الرسمي قبل اعتماد الإصدار الحالي".into());
                    }
                    if hash_valid != Some(true) {
                        return refuse("بصمة الملف المعتمد غير مطابقة أو لم تُتحقق منها".into());
                    }
                }
                "REGISTERED" if contract.registration_ref.trim().is_empty() => {
                    return refuse("مرجع التسجيل غير مُدخل".into());
                }
                "PUBLISHED" if contract.publication_ref.trim().is_empty() => {
                    return refuse("مرجع الشهر العقاري غير مُدخل".into());
                }
                "DELIVERED" if contract.delivery_ref.trim().is_empty() => {
                    return refuse("لا يوجد سجل تسليم".into());
                }
                "ARCHIVED" if contract.archive_ref.trim().is_empty() => {
                    return refuse("لم تُنشأ حزمة أرشيف".into());
                }
                _ => {}
            }
            let from = contract.state.clone();
            let tx = self.conn.transaction().map_err(err)?;
            tx.execute("UPDATE contracts SET state = ?2, updated_at = ?3 WHERE id = ?1", params![contract_id, to, now])
                .map_err(err)?;
            tx.execute(
                "INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, 'transition', ?2, ?3)",
                params![contract_id, format!("{from} → {to}"), now],
            )
            .map_err(err)?;
            tx.commit().map_err(err)?;
            self.contract_by_id(contract_id)
        }
    }

    /// Write an audit entry for an office event on a contract (best-effort
    /// callers ignore the result).
    pub fn record_event(&self, contract_id: i64, event: &str, detail: &str, now: &str) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, event, detail, now);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.audit(contract_id, event, detail, now)
        }
    }

    /// The newest audit rows of a contract, oldest first.
    pub fn audit_trail(&self, contract_id: i64, limit: i64) -> Result<Vec<AuditRow>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, limit);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut stmt = self.conn.prepare("SELECT event, detail, at FROM audit WHERE contract_id = ?1 ORDER BY id DESC LIMIT ?2").map_err(err)?;
            let rows = stmt
                .query_map(params![contract_id, limit], |row| Ok(AuditRow { event: row.get(0)?, detail: row.get(1)?, at: row.get(2)? }))
                .map_err(err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(err)?);
            }
            out.reverse();
            Ok(out)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn row_approval(row: &rusqlite::Row<'_>) -> Result<Approval, rusqlite::Error> {
    Ok(Approval {
        id: row.get("id")?,
        contract_id: row.get("contract_id")?,
        revision: row.get("revision")?,
        number: row.get("number")?,
        sha256: row.get("sha256")?,
        file_path: row.get("file_path")?,
        signer: row.get("signer")?,
        approved_at: row.get("approved_at")?,
    })
}

/// rusqlite's `OptionalExtension` (`query_row` → `Option`), redeclared so the
/// wasm-gated build needs no second rusqlite import path.
#[cfg(not(target_arch = "wasm32"))]
trait OptionalExt<T> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error>;
}

#[cfg(not(target_arch = "wasm32"))]
impl<T> OptionalExt<T> for Result<T, rusqlite::Error> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error> {
        match self {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

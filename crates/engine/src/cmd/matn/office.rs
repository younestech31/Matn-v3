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
//!
//! Schema v2 hardens the attestation ledger: approval `number` is UNIQUE, and
//! attestation numbers per (year, revision) come from the `attestation_counters`
//! table allocated **inside** the approval transaction — never a COUNT(*) read in
//! a separate call, which let a desktop session and a CLI/agent session mint the
//! same number. `matn.approve` allocates the contract identity in one
//! `IMMEDIATE` transaction ([`Office::prepare_approval`]) because the reference
//! and number are stamped into the document before it is hashed, then records
//! the approval in a second one; a lifecycle
//! transition applies its params and its gate in one transaction too
//! ([`Office::transition_tx`]): a failure rolls everything back instead of
//! leaving an orphan contract or pre-applied terms behind.

use std::path::Path;

#[cfg(not(target_arch = "wasm32"))]
use rusqlite::{Connection, OpenFlags, params};

/// The schema version this build writes; bumped when tables change.
const SCHEMA_VERSION: i64 = 3;

#[cfg(target_arch = "wasm32")]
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
/// revision — the SHA-256 of the final `.docx` file bytes — plus the fingerprint
/// of the manifest the gate applied, so the record names its own gate.
#[derive(Clone, Debug)]
pub struct Approval {
    pub id: i64,
    pub contract_id: i64,
    pub revision: i64,
    pub number: String,
    pub sha256: String,
    /// SHA-256 of the manifest the approval gate applied (empty when the
    /// revision was approved without one, or before schema v3).
    pub manifest_sha256: String,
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
            conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA busy_timeout=5000; PRAGMA foreign_keys=ON;").map_err(err)?;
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
        if version == SCHEMA_VERSION {
            return Ok(());
        }
        if version == 0 {
            // Fresh database: create the current (v3) schema directly.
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
                         number TEXT NOT NULL UNIQUE,
                         sha256 TEXT NOT NULL,
                         manifest_sha256 TEXT NOT NULL DEFAULT '',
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
                     );
                     CREATE TABLE IF NOT EXISTS attestation_counters (
                         year TEXT NOT NULL,
                         revision INTEGER NOT NULL,
                         next INTEGER NOT NULL,
                         PRIMARY KEY(year, revision)
                     );",
                )
                .map_err(err)?;
        } else if version == 2 {
            // v2 → v3: an approval records the fingerprint of the manifest the
            // gate applied, so the record names its own gate instead of relying
            // on the caller's word afterwards. Rows approved before v3 keep an
            // empty fingerprint, which `matn.verify` reports as unrecorded
            // rather than as a match.
            self.conn
                .execute_batch("ALTER TABLE approvals ADD COLUMN manifest_sha256 TEXT NOT NULL DEFAULT '';")
                .map_err(|e| format!("office database schema v2→v3 migration failed ({e}); the approvals table could not gain manifest_sha256"))?;
        } else {
            // v1 → v2 → v3 in one rebuild: approvals gains UNIQUE(number) and
            // manifest_sha256, and the attestation counters are backfilled from
            // the rows already there. A v1 database whose duplicate numbers
            // cannot satisfy the new constraint fails loudly here instead of
            // being silently rewritten.
            self.conn
                .execute_batch(
                    "CREATE TABLE approvals_v2 (
                         id INTEGER PRIMARY KEY AUTOINCREMENT,
                         contract_id INTEGER NOT NULL REFERENCES contracts(id),
                         revision INTEGER NOT NULL,
                         number TEXT NOT NULL UNIQUE,
                         sha256 TEXT NOT NULL,
                         manifest_sha256 TEXT NOT NULL DEFAULT '',
                         file_path TEXT NOT NULL DEFAULT '',
                         signer TEXT NOT NULL DEFAULT '',
                         approved_at TEXT NOT NULL,
                         UNIQUE(contract_id, revision)
                     );
                     INSERT INTO approvals_v2(id, contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at)
                         SELECT id, contract_id, revision, number, sha256, '', file_path, signer, approved_at FROM approvals;
                     DROP TABLE approvals;
                     ALTER TABLE approvals_v2 RENAME TO approvals;
                     CREATE TABLE attestation_counters (
                         year TEXT NOT NULL,
                         revision INTEGER NOT NULL,
                         next INTEGER NOT NULL,
                         PRIMARY KEY(year, revision)
                     );
                     INSERT INTO attestation_counters(year, revision, next)
                         SELECT substr(approved_at, 1, 4), revision, COUNT(*) + 1 FROM approvals GROUP BY 1, 2;",
                )
                .map_err(|e| {
                    format!(
                        "office database schema v1→v2 migration failed ({e}); a v1 database with duplicate attestation numbers needs manual repair before upgrade"
                    )
                })?;
        }
        self.conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}")).map_err(err)?;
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
    /// is generated (`C-000001`…) when not given. The generated reference derives
    /// from the AUTOINCREMENT high-water mark inside an IMMEDIATE transaction, so
    /// a desktop session and a CLI/agent session cannot mint the same reference.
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
            let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
            let id = create_contract_tx(&tx, reference, ctype, value_cents, parties, now)?;
            tx.commit().map_err(err)?;
            self.contract_by_id(id)
        }
    }

    /// The contract with this reference or internal id, if it exists. The
    /// reference wins: a contract whose reference is numeric (`"42"`) is found by
    /// that reference, never shadowed by the unrelated contract with id 42.
    pub fn find_contract(&self, key: &str) -> Result<Option<Contract>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = key;
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            find_contract_conn(&self.conn, key)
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

    /// The detail of the `approved` audit entry: the attestation number, the
    /// revision and the signer, plus the manifest fingerprint when the gate
    /// applied one (so the trail names the gate too).
    #[cfg(not(target_arch = "wasm32"))]
    fn approval_detail(number: &str, revision: i64, signer: &str, manifest_sha256: &str) -> String {
        if manifest_sha256.is_empty() {
            format!("{number} revision {revision} approved by {signer}")
        } else {
            format!("{number} revision {revision} approved by {signer}, manifest {manifest_sha256}")
        }
    }

    /// Approve one revision atomically: find-or-create the contract by
    /// `reference` (created in `DEPOSIT` when absent), apply type/value and
    /// parties, allocate the attestation number, insert the approval row with
    /// the final file's SHA-256, move the contract to `APPROVED` and write the
    /// audit entry — all in ONE immediate transaction. Any failure (a duplicate
    /// revision, a duplicate attestation number, a database error) rolls the
    /// whole thing back: no orphan contract, no half-applied terms, no approval
    /// without its contract update. (`matn.approve` uses the two-step
    /// `prepare_approval` + `record_approval` instead: the attestation number
    /// must be stamped into the document before its bytes are hashed.)
    #[allow(clippy::too_many_arguments)]
    pub fn approve_tx(
        &mut self,
        reference: Option<&str>,
        ctype: &str,
        value_cents: Option<i64>,
        parties: &[(String, String)],
        revision: i64,
        sha256: &str,
        manifest_sha256: &str,
        file_path: &str,
        signer: &str,
        now: &str,
    ) -> Result<(Contract, Approval), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (reference, ctype, value_cents, parties, revision, sha256, manifest_sha256, file_path, signer, now);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
            let (contract_id, number) = prepare_in_tx(&tx, reference, ctype, value_cents, parties, revision, now)?;
            tx.execute(
                "INSERT INTO approvals(contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![contract_id, revision, number, sha256, manifest_sha256, file_path, signer, now],
            )
            .map_err(|e| unique_aware(e, &format!("an approval for contract {contract_id} revision {revision} (or attestation number {number})")))?;
            let id = tx.last_insert_rowid();
            tx.execute("UPDATE contracts SET state = 'APPROVED', updated_at = ?2 WHERE id = ?1", params![contract_id, now]).map_err(err)?;
            tx.execute(
                "INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, 'approved', ?2, ?3)",
                params![contract_id, Office::approval_detail(&number, revision, signer, manifest_sha256), now],
            )
            .map_err(err)?;
            let contract = contract_by_id_conn(&tx, contract_id)?;
            tx.commit().map_err(err)?;
            Ok((
                contract,
                Approval {
                    id,
                    contract_id,
                    revision,
                    number,
                    sha256: sha256.to_string(),
                    manifest_sha256: manifest_sha256.to_string(),
                    file_path: file_path.to_string(),
                    signer: signer.to_string(),
                    approved_at: now.to_string(),
                },
            ))
        }
    }

    /// The identity half of an approval, committed on its own: find-or-create
    /// the contract by `reference`, apply type/value and parties, and allocate
    /// the attestation number — one IMMEDIATE transaction, so the number can
    /// never be minted twice. `matn.approve` needs the contract reference and
    /// the number **before** it stamps and hashes the document (the fingerprint
    /// covers the bytes that carry them), then records the approval itself with
    /// [`Office::record_approval`] once the final bytes exist; a failure there
    /// is compensated with [`Office::delete_approval`]. A crash between the two
    /// steps leaves a deposited contract and a gap in the attestation sequence
    /// — never a duplicate number and never an approval without its file.
    pub fn prepare_approval(
        &mut self,
        reference: Option<&str>,
        ctype: &str,
        value_cents: Option<i64>,
        parties: &[(String, String)],
        revision: i64,
        now: &str,
    ) -> Result<(Contract, String), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (reference, ctype, value_cents, parties, revision, now);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
            let (contract_id, number) = prepare_in_tx(&tx, reference, ctype, value_cents, parties, revision, now)?;
            let contract = contract_by_id_conn(&tx, contract_id)?;
            tx.commit().map_err(err)?;
            Ok((contract, number))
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
        manifest_sha256: &str,
        file_path: &str,
        signer: &str,
        approved_at: &str,
    ) -> Result<Approval, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at);
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
            tx.execute(
                "INSERT INTO approvals(contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at],
            )
            .map_err(|e| unique_aware(e, &format!("an approval for contract {contract_id} revision {revision} (or attestation number {number})")))?;
            let id = tx.last_insert_rowid();
            tx.execute("UPDATE contracts SET state = 'APPROVED', updated_at = ?2 WHERE id = ?1", params![contract_id, approved_at]).map_err(err)?;
            tx.execute(
                "INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, 'approved', ?2, ?3)",
                params![contract_id, Office::approval_detail(number, revision, signer, manifest_sha256), approved_at],
            )
            .map_err(err)?;
            tx.commit().map_err(err)?;
            Ok(Approval {
                id,
                contract_id,
                revision,
                number: number.to_string(),
                sha256: sha256.to_string(),
                manifest_sha256: manifest_sha256.to_string(),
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
            let removed =
                tx.execute("DELETE FROM approvals WHERE contract_id = ?1 AND revision = ?2", params![contract_id, revision]).map_err(err)?;
            if removed == 0 {
                return Err(format!("no approval record for contract {contract_id} revision {revision}"));
            }
            tx.execute("UPDATE contracts SET state = 'DRAFTED', updated_at = ?2 WHERE id = ?1", params![contract_id, now]).map_err(err)?;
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
                    "SELECT id, contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at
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
                    "SELECT id, contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at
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
                    "SELECT id, contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at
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

    /// A lifecycle transition that also applies the command's params (type,
    /// authorized value, parties, integration refs) — atomically: the params,
    /// the gate check and the state move commit together, so a refused
    /// transition leaves the contract row exactly as it was (previously the
    /// terms were written first and a refusal still mutated the record).
    /// `current_revision` is the revision of the document the caller holds,
    /// when it names *this* contract: `APPROVED` then has to be backed by the
    /// record for that revision, not by an older one. `extra_audit` optionally
    /// writes one more audit row in the same transaction (the new-revision event
    /// of `matn.newVersion`).
    #[allow(clippy::too_many_arguments)]
    pub fn transition_tx(
        &mut self,
        contract_id: i64,
        ctype: &str,
        value_cents: Option<i64>,
        parties: &[(String, String)],
        registration_ref: &str,
        publication_ref: &str,
        delivery_ref: &str,
        archive_ref: &str,
        to: &str,
        draft_exists: bool,
        hash_valid: Option<bool>,
        new_revision: bool,
        current_revision: Option<i64>,
        extra_audit: Option<(&str, &str)>,
        now: &str,
    ) -> Result<Contract, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (
                contract_id,
                ctype,
                value_cents,
                parties,
                registration_ref,
                publication_ref,
                delivery_ref,
                archive_ref,
                to,
                draft_exists,
                hash_valid,
                new_revision,
                current_revision,
                extra_audit,
                now,
            );
            Err(UNAVAILABLE.into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let to = to.trim().to_ascii_uppercase();
            if !ORDER.contains(&to.as_str()) {
                return Err(format!("unknown lifecycle state {to:?}: {}", ORDER.join(", ")));
            }
            let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
            update_terms_tx(&tx, contract_id, ctype, value_cents, now)?;
            ensure_parties_tx(&tx, contract_id, parties, now)?;
            update_refs_tx(&tx, contract_id, registration_ref, publication_ref, delivery_ref, archive_ref, now)?;
            let contract = contract_by_id_conn(&tx, contract_id)?;
            check_transition_gate(&tx, &contract, &to, draft_exists, hash_valid, new_revision, current_revision)?;
            let from = contract.state.clone();
            tx.execute("UPDATE contracts SET state = ?2, updated_at = ?3 WHERE id = ?1", params![contract_id, to, now]).map_err(err)?;
            tx.execute(
                "INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, 'transition', ?2, ?3)",
                params![contract_id, format!("{from} → {to}"), now],
            )
            .map_err(err)?;
            if let Some((event, detail)) = extra_audit {
                tx.execute("INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, ?2, ?3, ?4)", params![contract_id, event, detail, now])
                    .map_err(err)?;
            }
            let updated = contract_by_id_conn(&tx, contract_id)?;
            tx.commit().map_err(err)?;
            Ok(updated)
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

/// An SQLite error with the office meaning spelled out when it is a uniqueness
/// conflict (the caller says which key it was).
///
/// The conflict is read from the error **code**, not from the message text: SQLite's
/// message is not an API, and after a rusqlite or SQLite upgrade a text match could
/// stop firing and turn "an approval for contract 3 revision 1 already exists" into a
/// raw `UNIQUE constraint failed: approvals.contract_id, approvals.revision` for the
/// operator (ADR-0004 §5).
#[cfg(not(target_arch = "wasm32"))]
fn unique_aware(e: rusqlite::Error, context: &str) -> String {
    let duplicate = match &e {
        rusqlite::Error::SqliteFailure(failure, _) => failure.code == rusqlite::ErrorCode::ConstraintViolation,
        _ => false,
    };
    if duplicate { format!("{context} already exists") } else { err(e) }
}

#[cfg(not(target_arch = "wasm32"))]
fn contract_by_id_conn(conn: &Connection, id: i64) -> Result<Contract, String> {
    conn.query_row(&format!("SELECT {CONTRACT_COLS} FROM contracts WHERE id = ?1"), params![id], row_contract).map_err(err)
}

/// Reference first, then internal id (see [`Office::find_contract`]).
#[cfg(not(target_arch = "wasm32"))]
fn find_contract_conn(conn: &Connection, key: &str) -> Result<Option<Contract>, String> {
    let by_ref =
        conn.query_row(&format!("SELECT {CONTRACT_COLS} FROM contracts WHERE ref = ?1"), params![key], row_contract).optional().map_err(err)?;
    if by_ref.is_some() {
        return Ok(by_ref);
    }
    match key.trim().parse::<i64>() {
        Ok(id) => conn.query_row(&format!("SELECT {CONTRACT_COLS} FROM contracts WHERE id = ?1"), params![id], row_contract).optional().map_err(err),
        Err(_) => Ok(None),
    }
}

/// Insert one contract (and its parties and audit row) inside `tx`; returns the
/// new contract id. The caller owns the surrounding (IMMEDIATE) transaction.
#[cfg(not(target_arch = "wasm32"))]
fn create_contract_tx(
    tx: &rusqlite::Transaction<'_>,
    reference: Option<&str>,
    ctype: &str,
    value_cents: Option<i64>,
    parties: &[(String, String)],
    now: &str,
) -> Result<i64, String> {
    let reference = match reference.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => r.to_string(),
        None => {
            // AUTOINCREMENT's high-water mark (sqlite_sequence) is the next id;
            // MAX(id) covers a database whose sequence row is somehow behind.
            let seq: Option<i64> =
                tx.query_row("SELECT seq FROM sqlite_sequence WHERE name = 'contracts'", [], |r| r.get(0)).optional().map_err(err)?;
            let max_id: i64 = tx.query_row("SELECT COALESCE(MAX(id), 0) FROM contracts", [], |r| r.get(0)).map_err(err)?;
            format!("C-{:06}", seq.unwrap_or(0).max(max_id) + 1)
        }
    };
    tx.execute(
        "INSERT INTO contracts(ref, type, state, value_cents, created_at, updated_at) VALUES (?1, ?2, 'DEPOSIT', ?3, ?4, ?4)",
        params![reference, ctype, value_cents, now],
    )
    .map_err(|e| unique_aware(e, &format!("a contract with reference {reference:?}")))?;
    let id = tx.last_insert_rowid();
    for (name, role) in parties {
        tx.execute("INSERT INTO parties(contract_id, name, role) VALUES (?1, ?2, ?3)", params![id, name, role]).map_err(err)?;
    }
    tx.execute(
        "INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, 'created', ?2, ?3)",
        params![id, format!("contract {reference} deposited"), now],
    )
    .map_err(err)?;
    Ok(id)
}

/// Record the parties of a contract that has none yet, inside `tx`.
#[cfg(not(target_arch = "wasm32"))]
fn ensure_parties_tx(tx: &rusqlite::Transaction<'_>, contract_id: i64, parties: &[(String, String)], now: &str) -> Result<(), String> {
    if parties.is_empty() {
        return Ok(());
    }
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM parties WHERE contract_id = ?1", params![contract_id], |r| r.get(0)).map_err(err)?;
    if count > 0 {
        return Ok(());
    }
    for (name, role) in parties {
        tx.execute("INSERT INTO parties(contract_id, name, role) VALUES (?1, ?2, ?3)", params![contract_id, name, role]).map_err(err)?;
    }
    tx.execute(
        "INSERT INTO audit(contract_id, event, detail, at) VALUES (?1, 'parties', ?2, ?3)",
        params![contract_id, format!("{} party record(s)", parties.len()), now],
    )
    .map_err(err)?;
    Ok(())
}

/// Fill in type / authorized value when given, inside `tx`.
#[cfg(not(target_arch = "wasm32"))]
fn update_terms_tx(tx: &rusqlite::Transaction<'_>, contract_id: i64, ctype: &str, value_cents: Option<i64>, now: &str) -> Result<(), String> {
    if !ctype.trim().is_empty() {
        tx.execute("UPDATE contracts SET type = ?2, updated_at = ?3 WHERE id = ?1", params![contract_id, ctype, now]).map_err(err)?;
    }
    if let Some(v) = value_cents {
        tx.execute("UPDATE contracts SET value_cents = ?2, updated_at = ?3 WHERE id = ?1", params![contract_id, v, now]).map_err(err)?;
    }
    Ok(())
}

/// Store the integration refs a later hop gates on, inside `tx`.
#[cfg(not(target_arch = "wasm32"))]
fn update_refs_tx(
    tx: &rusqlite::Transaction<'_>,
    contract_id: i64,
    registration_ref: &str,
    publication_ref: &str,
    delivery_ref: &str,
    archive_ref: &str,
    now: &str,
) -> Result<(), String> {
    let set = |column: &str, value: &str| -> Result<(), String> {
        if value.trim().is_empty() {
            return Ok(());
        }
        tx.execute(&format!("UPDATE contracts SET {column} = ?2, updated_at = ?3 WHERE id = ?1"), params![contract_id, value, now]).map_err(err)?;
        Ok(())
    };
    set("registration_ref", registration_ref)?;
    set("publication_ref", publication_ref)?;
    set("delivery_ref", delivery_ref)?;
    set("archive_ref", archive_ref)
}

/// The shared identity step of [`Office::approve_tx`] and
/// [`Office::prepare_approval`], inside the caller's transaction: find-or-create
/// the contract, apply terms and parties, allocate the attestation number.
/// Returns the contract id and the allocated number.
#[cfg(not(target_arch = "wasm32"))]
fn prepare_in_tx(
    tx: &rusqlite::Transaction<'_>,
    reference: Option<&str>,
    ctype: &str,
    value_cents: Option<i64>,
    parties: &[(String, String)],
    revision: i64,
    now: &str,
) -> Result<(i64, String), String> {
    let contract_id = match reference.map(str::trim).filter(|r| !r.is_empty()) {
        Some(key) => match find_contract_conn(tx, key)? {
            Some(c) => c.id,
            None => create_contract_tx(tx, Some(key), ctype, value_cents, parties, now)?,
        },
        None => create_contract_tx(tx, None, ctype, value_cents, parties, now)?,
    };
    update_terms_tx(tx, contract_id, ctype, value_cents, now)?;
    ensure_parties_tx(tx, contract_id, parties, now)?;
    let year = now.get(..4).unwrap_or("0000");
    let number = attestation_number_tx(tx, year, revision)?;
    Ok((contract_id, number))
}

/// Allocate the next attestation number for `(year, revision)` inside `tx`
/// (`ATT-2026-0001`, with `-R2`… for a later revision). The counter row is
/// created and advanced under the caller's IMMEDIATE transaction, so two
/// sessions can never be handed the same number; the `UNIQUE(number)` column is
/// the backstop. A rolled-back approval leaves a gap in the sequence — a gap is
/// harmless, a reused number is not.
#[cfg(not(target_arch = "wasm32"))]
fn attestation_number_tx(tx: &rusqlite::Transaction<'_>, year: &str, revision: i64) -> Result<String, String> {
    tx.execute(
        "INSERT INTO attestation_counters(year, revision, next) VALUES (?1, ?2, 1) ON CONFLICT(year, revision) DO NOTHING",
        params![year, revision],
    )
    .map_err(err)?;
    let n: i64 = tx
        .query_row("SELECT next FROM attestation_counters WHERE year = ?1 AND revision = ?2", params![year, revision], |r| r.get(0))
        .map_err(err)?;
    tx.execute("UPDATE attestation_counters SET next = next + 1 WHERE year = ?1 AND revision = ?2", params![year, revision]).map_err(err)?;
    let rev = if revision > 1 { format!("-R{revision}") } else { String::new() };
    Ok(format!("ATT-{year}-{n:04}{rev}"))
}

/// The approval row for one `(contract, revision)`, read through `conn` (the
/// connection or the caller's transaction). Unlike [`latest_approval_conn`] it
/// answers for the revision asked about, which is what a caller holding the
/// document needs: a later revision's record must not stand in for an older
/// one's.
#[cfg(not(target_arch = "wasm32"))]
fn approval_for_conn(conn: &Connection, contract_id: i64, revision: i64) -> Result<Option<Approval>, String> {
    conn.query_row(
        "SELECT id, contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at
         FROM approvals WHERE contract_id = ?1 AND revision = ?2",
        params![contract_id, revision],
        row_approval,
    )
    .optional()
    .map_err(err)
}

#[cfg(not(target_arch = "wasm32"))]
fn latest_approval_conn(conn: &Connection, contract_id: i64) -> Result<Option<Approval>, String> {
    conn.query_row(
        "SELECT id, contract_id, revision, number, sha256, manifest_sha256, file_path, signer, approved_at
         FROM approvals WHERE contract_id = ?1 ORDER BY revision DESC LIMIT 1",
        params![contract_id],
        row_approval,
    )
    .optional()
    .map_err(err)
}

/// The reference gate for a lifecycle target state, read through `conn` (the
/// connection or the caller's transaction, so uncommitted params are visible).
/// `draft_exists` says the session holds a draft document; `hash_valid` is the
/// caller's check that the approved file's bytes still match the stored
/// fingerprint (`Some(true)` only when a file was hashed and matched);
/// `new_revision` says the caller is `matn.newVersion`, the one command allowed
/// to take the `APPROVED`/`INDEXED → DRAFTED` hop; `current_revision` is the
/// revision of the caller's document when it names this contract (see the
/// `APPROVED` arm — an older revision's record must not approve a newer one).
#[cfg(not(target_arch = "wasm32"))]
fn check_transition_gate(
    conn: &Connection,
    contract: &Contract,
    to: &str,
    draft_exists: bool,
    hash_valid: Option<bool>,
    new_revision: bool,
    current_revision: Option<i64>,
) -> Result<(), String> {
    if !transition_allowed(&contract.state, to) {
        return Err(format!("invalid transition {} → {to}", contract.state));
    }
    let latest = latest_approval_conn(conn, contract.id)?;
    // The record the approval-dependent targets may lean on. A caller that holds
    // the document names one revision, and only that revision's record counts:
    // `matn.newVersion` hops the row back to DRAFTED while revision N's record
    // stays frozen and valid, so leaning on "some record exists" would let
    // revision N+1 be approved, indexed or exported by N's approval. A caller
    // with no document (the office as a register) can only be held to the record
    // the office has.
    let approved_for_caller = match current_revision {
        Some(revision) => approval_for_conn(conn, contract.id, revision)?.is_some(),
        None => latest.is_some(),
    };
    let refuse = |reason: String| -> Result<(), String> { Err(format!("transition {} → {to} refused: {reason}", contract.state)) };
    match to {
        // DEPOSIT → DRAFTED needs a draft. Every other → DRAFTED is the
        // new-revision hop, and only `matn.newVersion` may take it: that command
        // also clones the document, bumps the revision and records the event, so
        // a bare office command cannot rewind a register entry whose approved
        // bytes and record stay frozen and valid.
        "DRAFTED" if contract.state == "DEPOSIT" && !draft_exists => {
            return refuse("لا توجد مسوّدة محفوظة".into());
        }
        "DRAFTED" if !new_revision => {
            return refuse(
                "العودة إلى مسوّدة إصدار جديد لا تعديل مكتبي: الوثيقة المعتمدة تبقى مجمّدة وسجل الاعتماد لا يُلغى — استعمل matn.newVersion".into(),
            );
        }
        // Only matn.approve (the document gate + freeze) may approve:
        // the office row follows an existing approval record.
        "APPROVED" if !approved_for_caller => {
            let revision = match current_revision {
                Some(revision) => format!("المراجعة {revision} غير معتمدة — اعتمد هذه المراجعة أولًا (matn.approve)"),
                None => "العقد غير معتمد بعد — اعتمد الوثيقة أولًا (matn.approve)".to_string(),
            };
            let last = match (&latest, current_revision) {
                (Some(a), Some(revision)) if a.revision != revision => format!("؛ آخر اعتماد مسجّل للمراجعة {}", a.revision),
                _ => String::new(),
            };
            return refuse(format!("{revision}{last}"));
        }
        "INDEXED" => {
            let mut reasons: Vec<String> = Vec::new();
            if !approved_for_caller {
                reasons.push("يجب اعتماد المسوّدة وتوقيعها قبل الفهرسة".into());
            }
            if contract.ctype.trim().is_empty() {
                reasons.push("نوع العقد غير محدد".into());
            }
            if contract.value_cents.is_none() {
                reasons.push("القيمة المصرحة غير محددة".into());
            }
            let party_count: i64 =
                conn.query_row("SELECT COUNT(*) FROM parties WHERE contract_id = ?1", params![contract.id], |r| r.get(0)).map_err(err)?;
            if party_count == 0 {
                reasons.push("الطرف الأول مطلوب للفهرسة".into());
            }
            if !reasons.is_empty() {
                return refuse(reasons.join("؛ "));
            }
        }
        "EXPORTED" => {
            if !approved_for_caller {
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
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn row_approval(row: &rusqlite::Row<'_>) -> Result<Approval, rusqlite::Error> {
    Ok(Approval {
        id: row.get("id")?,
        contract_id: row.get("contract_id")?,
        revision: row.get("revision")?,
        number: row.get("number")?,
        sha256: row.get("sha256")?,
        manifest_sha256: row.get("manifest_sha256")?,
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    fn tmp_db(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("matn-office-test-{}-{tag}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join("office.sqlite3")
    }

    const NOW: &str = "2026-12-27T10:00:00Z";

    #[test]
    fn attestation_numbers_are_unique_across_contracts_and_revisions() {
        let path = tmp_db("numbers");
        let mut db = Office::open(&path).unwrap();
        let parties = vec![("أحمد".to_string(), "طرف أول".to_string())];
        let (_, a1) = db.approve_tx(Some("C-A"), "acte", Some(100), &parties, 1, "aa", "", "a.docx", "المكتب", NOW).unwrap();
        let (_, a2) = db.approve_tx(Some("C-B"), "acte", Some(200), &parties, 1, "bb", "", "b.docx", "المكتب", NOW).unwrap();
        let (_, a1r2) = db.approve_tx(Some("C-A"), "acte", Some(100), &parties, 2, "cc", "", "a2.docx", "المكتب", NOW).unwrap();
        assert_eq!(a1.number, "ATT-2026-0001");
        assert_eq!(a2.number, "ATT-2026-0002");
        assert_eq!(a1r2.number, "ATT-2026-0001-R2");
        // A hand-made duplicate number is refused by the UNIQUE column, loudly.
        let dup = db.record_approval(a1.contract_id, 9, "ATT-2026-0001", "dd", "", "d.docx", "المكتب", NOW);
        assert!(dup.unwrap_err().contains("already exists"), "duplicate attestation number must be refused");
    }

    #[test]
    fn approve_tx_rolls_back_on_duplicate_revision() {
        let path = tmp_db("atomic");
        let mut db = Office::open(&path).unwrap();
        let parties = vec![("أحمد".to_string(), String::new())];
        let (contract, _) = db.approve_tx(Some("C-A"), "acte", Some(100), &parties, 1, "aa", "", "a.docx", "المكتب", NOW).unwrap();
        let again = db.approve_tx(Some("C-A"), "acte", Some(999), &parties, 1, "zz", "", "z.docx", "المكتب", NOW);
        assert!(again.unwrap_err().contains("already exists"));
        assert_eq!(db.approvals(contract.id).unwrap().len(), 1, "the failed approval must not be recorded");
        assert_eq!(db.parties(contract.id).unwrap().len(), 1, "parties must not be duplicated by the failed attempt");
        let after = db.find_contract("C-A").unwrap().unwrap();
        assert_eq!(after.value_cents, Some(100), "terms from the refused attempt must roll back");
        assert_eq!(after.state, "APPROVED");
    }

    #[test]
    fn find_contract_prefers_reference_over_numeric_id() {
        let path = tmp_db("find");
        let mut db = Office::open(&path).unwrap();
        let first = db.create_contract(None, "", None, &[], NOW).unwrap();
        let second = db.create_contract(Some("1"), "", None, &[], NOW).unwrap();
        assert_eq!(second.reference, "1");
        let by_key = db.find_contract("1").unwrap().unwrap();
        assert_eq!(by_key.id, second.id, "reference \"1\" must not be shadowed by contract id 1");
        assert_eq!(db.find_contract(&first.reference.to_string()).unwrap().unwrap().id, first.id);
        assert_eq!(db.find_contract(&second.id.to_string()).unwrap().unwrap().id, second.id, "id lookup still works");
    }

    #[test]
    fn transition_tx_refused_leaves_row_unchanged() {
        let path = tmp_db("transition");
        let mut db = Office::open(&path).unwrap();
        let contract = db.create_contract(Some("C-T"), "", None, &[], NOW).unwrap();
        let parties = vec![("أحمد".to_string(), String::new())];
        // DEPOSIT → DRAFTED without a saved draft is refused at the gate, after
        // the params were applied inside the transaction — so this asserts the
        // rollback below actually has something to roll back.
        let refused = db.transition_tx(contract.id, "acte", Some(500), &parties, "", "", "", "", "DRAFTED", false, None, false, None, None, NOW);
        assert!(refused.unwrap_err().contains("refused"), "DRAFTED without a draft must be refused");
        let after = db.find_contract("C-T").unwrap().unwrap();
        assert_eq!(after.state, "DEPOSIT");
        assert_eq!(after.ctype, "");
        assert_eq!(after.value_cents, None);
        assert!(db.parties(contract.id).unwrap().is_empty(), "parties from a refused transition must roll back");
    }

    #[test]
    fn migration_v1_to_v2_preserves_approvals_and_backfills_counter() {
        let path = tmp_db("migrate");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE contracts (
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
                     number TEXT NOT NULL,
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
                 PRAGMA user_version = 1;
                 INSERT INTO contracts(ref, state, created_at, updated_at) VALUES ('C-OLD', 'APPROVED', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO approvals(contract_id, revision, number, sha256, approved_at)
                     VALUES (1, 1, 'ATT-2026-0001', 'aa', '2026-01-05T00:00:00Z');",
            )
            .unwrap();
        }
        let mut db = Office::open(&path).unwrap();
        let version: i64 = db.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, 3);
        let old = db.find_contract("C-OLD").unwrap().unwrap();
        assert_eq!(db.approvals(old.id).unwrap().len(), 1, "the v1 approval survives migration");
        let (_, next) = db.approve_tx(Some("C-NEW"), "acte", Some(1), &[], 1, "bb", "", "b.docx", "المكتب", NOW).unwrap();
        assert_eq!(next.number, "ATT-2026-0002", "the counter is backfilled past the migrated approval");
    }

    #[test]
    fn migration_v2_to_v3_adds_the_manifest_fingerprint() {
        let path = tmp_db("migrate3");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE contracts (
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
                 PRAGMA user_version = 2;
                 INSERT INTO contracts(ref, state, created_at, updated_at) VALUES ('C-V2', 'APPROVED', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO approvals(contract_id, revision, number, sha256, approved_at)
                     VALUES (1, 1, 'ATT-2026-0001', 'aa', '2026-01-05T00:00:00Z');",
            )
            .unwrap();
        }
        let mut db = Office::open(&path).unwrap();
        let version: i64 = db.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, 3);
        let old = db.find_contract("C-V2").unwrap().unwrap();
        let rows = db.approvals(old.id).unwrap();
        assert_eq!(rows.len(), 1, "the v2 approval survives migration");
        assert_eq!(rows[0].sha256, "aa");
        assert_eq!(rows[0].manifest_sha256, "", "a pre-v3 approval keeps an empty fingerprint");
        let fresh = db.record_approval(old.id, 2, "ATT-2026-0002", "bb", "gate", "b.docx", "المكتب", NOW).unwrap();
        assert_eq!(fresh.manifest_sha256, "gate", "the migrated table stores the new fingerprint");
        assert_eq!(db.approval_for(old.id, 2).unwrap().unwrap().manifest_sha256, "gate");
    }

    #[test]
    fn an_approval_records_the_manifest_fingerprint_in_row_and_audit() {
        let path = tmp_db("fingerprint");
        let mut db = Office::open(&path).unwrap();
        let (contract, stored) = db.approve_tx(Some("C-G"), "acte", None, &[], 1, "aa", "gate", "a.docx", "المكتب", NOW).unwrap();
        assert_eq!(stored.manifest_sha256, "gate");
        assert_eq!(db.approval_for(contract.id, 1).unwrap().unwrap().manifest_sha256, "gate");
        let trail = db.audit_trail(contract.id, 10).unwrap();
        assert!(trail.iter().any(|r| r.detail.contains("manifest gate")), "the audit entry names the gate: {trail:?}");
        // Without a manifest the fingerprint is empty and the audit entry keeps
        // its old shape (older readers and exports still match).
        let (_, plain) = db.approve_tx(Some("C-H"), "acte", None, &[], 1, "bb", "", "b.docx", "المكتب", NOW).unwrap();
        assert_eq!(plain.manifest_sha256, "");
        let trail = db.audit_trail(plain.contract_id, 10).unwrap();
        assert!(trail.iter().all(|r| !r.detail.contains("manifest")), "no gate, no gate note: {trail:?}");
    }
}

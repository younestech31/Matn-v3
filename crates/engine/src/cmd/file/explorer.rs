//! Read-only directory listing for the File (Backstage) explorer.
//!
//! The UI asks the live WordCraft Session for entries; it never walks the filesystem
//! itself. Listing goes through the same engine I/O and file-access gateway as other
//! file commands, and is bounded so a large folder cannot monopolize a UI frame.

#[cfg(not(target_arch = "wasm32"))]
use std::path::{Component, Path};

use serde_json::{Value, json};

use crate::{CmdError, CmdResult, Session, p};

/// Largest directory listing a single command may return.
const MAX_DIRECTORY_ENTRIES: usize = 500;
/// The ordinary page size for File › Open.
const DEFAULT_DIRECTORY_ENTRIES: usize = 200;

#[cfg(not(target_arch = "wasm32"))]
fn is_network_location(path: &str) -> bool {
    if path.starts_with(r"\\?\") { path.to_ascii_uppercase().starts_with(r"\\?\UNC\") } else { path.starts_with(r"\\") || path.starts_with("//") }
}

#[cfg(not(target_arch = "wasm32"))]
fn display_path(path: &Path) -> String {
    let value = path.to_string_lossy();
    if let Some(local) = value.strip_prefix(r"\\?\")
        && local.as_bytes().get(1) == Some(&b':')
    {
        return local.to_string();
    }
    value.into_owned()
}

/// List one folder through WordCraft's existing file-access gateway.
pub(super) fn list_directory(_session: &mut Session, params: &Value) -> CmdResult {
    let root = p::req_str(params, "root")?;
    let path = p::req_str(params, "path")?;
    let limit = p::u64(params, "limit").unwrap_or(DEFAULT_DIRECTORY_ENTRIES as u64);
    if !(1..=MAX_DIRECTORY_ENTRIES as u64).contains(&limit) {
        return Err(CmdError::Params(format!("limit must be between 1 and {MAX_DIRECTORY_ENTRIES}")));
    }

    #[cfg(target_arch = "wasm32")]
    {
        let _ = (root, path, limit);
        return Err(CmdError::Failed("local directory listing is available on the Windows desktop only".into()));
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        // Reject obvious network paths and lexical escapes before touching the filesystem.
        let root_path = Path::new(root);
        let directory_path = Path::new(path);
        if is_network_location(root) || is_network_location(path) {
            return Err(CmdError::Params("workspace root and directory must be local paths".into()));
        }
        if !directory_path.starts_with(root_path) {
            return Err(CmdError::Params("directory is outside the configured workspace root".into()));
        }
        if directory_path.strip_prefix(root_path).is_ok_and(|relative| relative.components().any(|part| part == Component::ParentDir)) {
            return Err(CmdError::Params("directory path cannot contain parent-directory segments".into()));
        }
        // Resolve both paths before listing: lexical `..` segments and links must not let the
        // File explorer leave its configured workspace, and the gateway is asked about the
        // resolved location — that is what gets listed.
        let root = crate::io::resolve_readable(root).map_err(CmdError::Failed)?;
        if !root.is_dir() {
            return Err(CmdError::Params("workspace root must be a directory".into()));
        }
        let root_text = root.to_string_lossy();
        if is_network_location(&root_text) {
            return Err(CmdError::Params("workspace root cannot be a network location".into()));
        }
        let directory = crate::io::resolve_readable(path).map_err(CmdError::Failed)?;
        if !directory.starts_with(&root) {
            return Err(CmdError::Params("directory is outside the configured workspace root".into()));
        }

        let (mut entries, truncated) = crate::io::list_dir(&directory, limit as usize).map_err(CmdError::Failed)?;
        // A link inside the workspace can lead elsewhere: keep only entries that still resolve
        // inside the root *and* somewhere the gateway allows reading.
        entries.retain(|entry| crate::io::entry_resolves_inside(&entry.path, &root));
        // Keep the familiar Explorer grouping: folders first, then files; within each
        // group sort case-insensitively with the original name as a stable tie-break.
        entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.name.cmp(&b.name)));
        let items: Vec<Value> = entries
            .into_iter()
            .map(|entry| {
                json!({
                    "name": entry.name,
                    "path": display_path(&entry.path),
                    "kind": if entry.dir { "directory" } else { "file" },
                    "size": entry.len,
                    "modified": entry.modified,
                })
            })
            .collect();
        Ok(json!({
            "root": display_path(&root),
            "path": display_path(&directory),
            "entries": items,
            "limit": limit,
            "truncated": truncated,
        }))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    use wordcraft_doc::Document;

    fn fixture(name: &str) -> std::path::PathBuf {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock after epoch").as_nanos();
        let root = std::env::temp_dir().join(format!("matn-directory-list-{name}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&root).expect("fixture directory");
        root
    }

    #[test]
    fn session_directory_listing_is_read_only_and_groups_folders_first() {
        let root = fixture("sorted");
        std::fs::create_dir(root.join("z-folder")).expect("folder");
        std::fs::create_dir(root.join("A-folder")).expect("folder");
        std::fs::write(root.join("zeta.docx"), b"synthetic").expect("file");
        std::fs::write(root.join("Alpha.docx"), b"synthetic").expect("file");
        let before = std::fs::read_dir(&root).expect("read dir").count();

        let mut session = Session::new(Document::new());
        let result =
            session.run("file.listDirectory", &json!({ "root": root, "path": root, "limit": MAX_DIRECTORY_ENTRIES })).expect("directory listing");
        let entries = result["entries"].as_array().expect("entries array");
        assert_eq!(entries.len(), 4);
        assert_eq!(result["truncated"], json!(false));
        assert_eq!(entries[0]["kind"], json!("directory"));
        assert_eq!(entries[1]["kind"], json!("directory"));
        assert_eq!(entries[2]["kind"], json!("file"));
        assert_eq!(entries[3]["kind"], json!("file"));
        assert_eq!(entries[0]["name"], json!("A-folder"));
        assert_eq!(entries[1]["name"], json!("z-folder"));
        assert_eq!(entries[2]["name"], json!("Alpha.docx"));
        assert_eq!(entries[3]["name"], json!("zeta.docx"));
        assert!(entries.iter().all(|entry| entry["path"].is_string()));
        let canonical_root = result["root"].as_str().expect("canonical workspace root");
        let child_path = entries[0]["path"].as_str().expect("folder path");
        let nested = session.run("file.listDirectory", &json!({ "root": canonical_root, "path": child_path })).expect("browse into a listed folder");
        assert_eq!(nested["entries"].as_array().map(Vec::len), Some(0));
        assert_eq!(std::fs::read_dir(&root).expect("still readable").count(), before, "listing does not mutate the folder");
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn session_directory_listing_is_bounded_and_reports_truncation() {
        let root = fixture("bounded");
        for name in ["one.docx", "two.docx", "three.docx", "four.docx"] {
            std::fs::write(root.join(name), b"synthetic").expect("file");
        }
        let before = std::fs::read_dir(&root).expect("read dir").count();

        let mut session = Session::new(Document::new());
        let result = session.run("file.listDirectory", &json!({ "root": root, "path": root, "limit": 3 })).expect("directory listing");
        let entries = result["entries"].as_array().expect("entries array");
        assert_eq!(entries.len(), 3);
        assert_eq!(result["limit"], json!(3));
        assert_eq!(result["truncated"], json!(true));
        assert_eq!(std::fs::read_dir(&root).expect("still readable").count(), before, "listing does not mutate the folder");
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn session_directory_listing_obeys_automation_read_root() {
        let root = fixture("access");
        let allowed = root.join("allowed");
        let denied = root.join("denied");
        std::fs::create_dir(&allowed).expect("allowed folder");
        std::fs::create_dir(&denied).expect("denied folder");
        let roots = crate::file_access::AutomationRoots::new(Some(&allowed), None).expect("roots configured").expect("read root");
        let mut session = Session::new(Document::new());
        let result = crate::file_access::confine(Some(&roots), || session.run("file.listDirectory", &json!({ "root": root, "path": denied })));
        assert!(result.is_err(), "listing outside the automation root must be refused");
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn session_directory_listing_rejects_paths_outside_workspace_root() {
        let root = fixture("workspace-boundary");
        let workspace = root.join("workspace");
        let sibling = root.join("sibling");
        std::fs::create_dir(&workspace).expect("workspace");
        std::fs::create_dir(&sibling).expect("sibling");
        let mut session = Session::new(Document::new());
        let result = session.run("file.listDirectory", &json!({ "root": workspace, "path": sibling }));
        assert!(result.is_err(), "a sibling directory is outside the workspace");
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn session_directory_listing_rejects_invalid_limits() {
        let root = fixture("limit");
        let mut session = Session::new(Document::new());
        for limit in [0, (MAX_DIRECTORY_ENTRIES as u64) + 1] {
            let result = session.run("file.listDirectory", &json!({ "root": root, "path": root, "limit": limit }));
            assert!(result.is_err(), "limit {limit} must be refused");
        }
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    /// A folder link at `link` that leads to `target`. Windows makes directory symlinks only for an
    /// elevated process (or with Developer Mode on); a junction needs no privilege and resolves the
    /// same way for this test's purpose. `false` when the filesystem offers neither.
    #[cfg(windows)]
    fn link_directory(link: &std::path::Path, target: &std::path::Path) -> bool {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().is_ok_and(|out| out.status.success())
    }

    #[test]
    #[cfg(windows)]
    fn session_directory_listing_does_not_offer_a_link_that_leaves_the_workspace() {
        let base = fixture("resolved-entry");
        let workspace = base.join("workspace");
        let outside = base.join("outside");
        std::fs::create_dir_all(&workspace).expect("workspace folder");
        std::fs::create_dir_all(&outside).expect("outside folder");
        std::fs::write(workspace.join("visible.docx"), b"synthetic").expect("visible file");
        std::fs::write(outside.join("secret.docx"), b"synthetic").expect("secret file");
        let link = workspace.join("exit");
        if !link_directory(&link, &outside) {
            eprintln!("skipped: this filesystem makes neither a symlink nor a junction");
            std::fs::remove_dir_all(&base).expect("cleanup");
            return;
        }

        let mut session = Session::new(Document::new());
        let result = session.run("file.listDirectory", &json!({ "root": workspace, "path": workspace })).expect("directory listing");
        let names: Vec<&str> = result["entries"].as_array().expect("entries array").iter().filter_map(|entry| entry["name"].as_str()).collect();
        assert_eq!(names, vec!["visible.docx"], "a link that leads out of the workspace is not offered: {names:?}");
        std::fs::remove_dir(&link).expect("remove the link itself, not its target");
        assert!(outside.join("secret.docx").exists(), "removing the link leaves its target alone");
        std::fs::remove_dir_all(&base).expect("cleanup");
    }
}

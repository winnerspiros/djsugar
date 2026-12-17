//! What the apps keeping their library in SQLite share: opening it, keeping a copy before a change, and making
//! the change in one transaction so a failure leaves the library as it was.

use std::path::Path;

use rusqlite::{Connection, OpenFlags, Transaction};

pub fn open(path: &Path) -> Result<Connection, String> {
    if !path.is_file() {
        return Err("not found".into());
    }
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())
}

/// Opens `path` to change, keeps a copy of it beside it, and runs `change` in one transaction.
pub fn change<T>(path: &Path, change: impl FnOnce(&Transaction) -> rusqlite::Result<T>) -> Result<T, String> {
    if !path.is_file() {
        return Err("not found: the app makes its library when it first runs".into());
    }
    let mut db = Connection::open(path).map_err(|e| e.to_string())?;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".djsugar-backup");
    let backup = path.with_file_name(name);
    let _ = std::fs::remove_file(&backup);
    db.execute("VACUUM INTO ?1", [backup.to_string_lossy()]).map_err(|e| format!("could not keep a copy: {e}"))?;
    let tx = db.transaction().map_err(|e| e.to_string())?;
    let out = change(&tx).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(out)
}

/// Items linked each to the next by id (`next` 0 at the end), in that order; any left unlinked go last.
pub fn chain(items: &[(i64, i64)]) -> Vec<i64> {
    let pointed: std::collections::HashSet<i64> = items.iter().map(|i| i.1).collect();
    let next: std::collections::HashMap<i64, i64> = items.iter().copied().collect();
    let mut out = Vec::with_capacity(items.len());
    let mut seen = std::collections::HashSet::new();
    for &(start, _) in items.iter().filter(|i| !pointed.contains(&i.0)) {
        let mut at = start;
        while next.contains_key(&at) && seen.insert(at) {
            out.push(at);
            at = next[&at];
        }
    }
    out.extend(items.iter().map(|i| i.0).filter(|id| seen.insert(*id)));
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn chains_follow_their_links() {
        assert_eq!(super::chain(&[(5, 0), (3, 9), (9, 5), (7, 7)]), vec![3, 9, 5, 7]);
    }
}

//! Copies the selected strips into a folder (the operator's "export selection").

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub dir: String,
    pub copied: usize,
    /// Ids whose file is missing on disk or unknown.
    pub skipped: Vec<i64>,
}

/// File name that keeps ids and versions apart, so exporting v1 and v2 of one strip never overwrites.
pub fn file_name(id: i64, version: i64, source_path: &str) -> String {
    let ext = Path::new(source_path).extension().and_then(|e| e.to_str()).unwrap_or("jpg");
    format!("strip-{id}-v{version}.{ext}")
}

pub fn export_selection(conn: &Connection, ids: &[i64], dir: &Path) -> std::io::Result<ExportReport> {
    std::fs::create_dir_all(dir)?;
    let mut report = ExportReport { dir: dir.to_string_lossy().into_owned(), ..Default::default() };
    let mut stmt = conn.prepare("SELECT path, version FROM compositions WHERE id = ?1").map_err(std::io::Error::other)?;
    for id in ids {
        let row: Option<(String, i64)> = stmt.query_row([id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        match row {
            Some((path, version)) if Path::new(&path).is_file() => {
                let target: PathBuf = dir.join(file_name(*id, version, &path));
                std::fs::copy(&path, target)?;
                report.copied += 1;
            }
            _ => report.skipped.push(*id),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn copies_existing_files_with_version_in_the_name_and_reports_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let src = dir.path().join("a.jpg");
        std::fs::write(&src, b"jpegbytes").unwrap();
        conn.execute(
            "INSERT INTO compositions (layout_id, capture_ids, options, path, preview_path, width, height, version)
             VALUES ('L', '[]', '{}', ?1, 'pp', 1, 1, 3)",
            [src.to_string_lossy()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO compositions (layout_id, capture_ids, options, path, preview_path, width, height) VALUES ('L', '[]', '{}', 'gone.jpg', 'pp', 1, 1)",
            [],
        )
        .unwrap();
        let out = dir.path().join("export");
        let r = export_selection(&conn, &[1, 2, 99], &out).unwrap();
        assert_eq!((r.copied, r.skipped), (1, vec![2, 99]));
        assert_eq!(std::fs::read(out.join("strip-1-v3.jpg")).unwrap(), b"jpegbytes");
    }
}

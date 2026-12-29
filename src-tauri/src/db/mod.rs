use crate::error::{NovaError, NovaResult};
use crate::models::{
    AppSettings, ArchiveRecord, AuditLogEntry, CategoryStat, FileRecord, JobRecord,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    db_path: PathBuf,
}

impl Database {
    pub fn open(db_path: &Path) -> NovaResult<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path: db_path.to_path_buf(),
        };
        db.run_migrations()?;
        db.recover_interrupted_jobs()?;
        Ok(db)
    }

    pub fn open_in_memory() -> NovaResult<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path: PathBuf::from(":memory:"),
        };
        db.run_migrations()?;
        Ok(db)
    }

    fn lock_conn(&self) -> NovaResult<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| NovaError::InvalidInput("Database mutex poisoned".to_string()))
    }

    fn run_migrations(&self) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS database_migrations (
                version INTEGER PRIMARY KEY,
                applied_at INTEGER NOT NULL
            );",
        )?;

        let current_version: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM database_migrations",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        if current_version < 1 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;

                -- 1. Users (local profile identity)
                CREATE TABLE IF NOT EXISTS users (
                    id TEXT PRIMARY KEY,
                    display_name TEXT NOT NULL,
                    created_at INTEGER NOT NULL
                );

                -- 2. Devices
                CREATE TABLE IF NOT EXISTS devices (
                    id TEXT PRIMARY KEY,
                    user_id TEXT REFERENCES users(id) ON DELETE CASCADE,
                    hostname TEXT NOT NULL,
                    os_version TEXT NOT NULL,
                    registered_at INTEGER NOT NULL
                );

                -- 3. Files
                CREATE TABLE IF NOT EXISTS files (
                    id TEXT PRIMARY KEY,
                    path TEXT NOT NULL UNIQUE,
                    filename TEXT NOT NULL,
                    extension TEXT NOT NULL,
                    detected_mime TEXT NOT NULL,
                    size_bytes INTEGER NOT NULL,
                    sha256 TEXT,
                    created_at INTEGER NOT NULL,
                    modified_at INTEGER NOT NULL,
                    accessed_at INTEGER NOT NULL,
                    category TEXT NOT NULL,
                    labels_json TEXT NOT NULL DEFAULT '[]',
                    importance_score REAL NOT NULL DEFAULT 50.0,
                    is_duplicate INTEGER NOT NULL DEFAULT 0,
                    is_pinned INTEGER NOT NULL DEFAULT 0,
                    is_archived INTEGER NOT NULL DEFAULT 0,
                    last_scanned_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_files_path ON files(path);
                CREATE INDEX IF NOT EXISTS idx_files_sha256 ON files(sha256);
                CREATE INDEX IF NOT EXISTS idx_files_category ON files(category);

                -- 4. File Metadata
                CREATE TABLE IF NOT EXISTS file_metadata (
                    file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
                    doc_title TEXT,
                    doc_author TEXT,
                    width INTEGER,
                    height INTEGER,
                    duration_secs REAL,
                    extracted_at INTEGER NOT NULL
                );

                -- 5. File Checksums
                CREATE TABLE IF NOT EXISTS file_checksums (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                    sha256 TEXT NOT NULL,
                    md5 TEXT,
                    computed_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_checksums_file_id ON file_checksums(file_id);

                -- 6. File Classifications (multi-label)
                CREATE TABLE IF NOT EXISTS file_classifications (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                    label TEXT NOT NULL,
                    confidence REAL NOT NULL DEFAULT 1.0,
                    classified_at INTEGER NOT NULL
                );

                -- 7. Recommendations
                CREATE TABLE IF NOT EXISTS recommendations (
                    id TEXT PRIMARY KEY,
                    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                    level TEXT NOT NULL,
                    candidate_score REAL NOT NULL,
                    reason TEXT NOT NULL,
                    created_at INTEGER NOT NULL
                );

                -- 8. Cloud References
                CREATE TABLE IF NOT EXISTS cloud_references (
                    id TEXT PRIMARY KEY,
                    drive_file_id TEXT NOT NULL UNIQUE,
                    drive_folder_id TEXT NOT NULL,
                    drive_folder_name TEXT NOT NULL,
                    md5_checksum TEXT,
                    size_bytes INTEGER NOT NULL,
                    created_at INTEGER NOT NULL,
                    verified_at INTEGER
                );

                -- 9. Archive Records
                CREATE TABLE IF NOT EXISTS archive_records (
                    id TEXT PRIMARY KEY,
                    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                    cloud_ref_id TEXT NOT NULL REFERENCES cloud_references(id) ON DELETE RESTRICT,
                    original_path TEXT NOT NULL,
                    original_filename TEXT NOT NULL,
                    placeholder_path TEXT NOT NULL,
                    mime_type TEXT NOT NULL,
                    sha256 TEXT NOT NULL,
                    original_modified_at INTEGER NOT NULL,
                    archived_at INTEGER NOT NULL,
                    archive_status TEXT NOT NULL,
                    restoration_status TEXT NOT NULL,
                    dry_run INTEGER NOT NULL DEFAULT 1
                );
                CREATE INDEX IF NOT EXISTS idx_archive_original_path ON archive_records(original_path);
                CREATE INDEX IF NOT EXISTS idx_archive_status ON archive_records(archive_status);

                -- 10. Upload Jobs
                CREATE TABLE IF NOT EXISTS upload_jobs (
                    id TEXT PRIMARY KEY,
                    file_id TEXT NOT NULL,
                    file_path TEXT NOT NULL,
                    status TEXT NOT NULL,
                    priority INTEGER NOT NULL DEFAULT 5,
                    progress_pct REAL NOT NULL DEFAULT 0.0,
                    bytes_transferred INTEGER NOT NULL DEFAULT 0,
                    total_bytes INTEGER NOT NULL DEFAULT 0,
                    retry_count INTEGER NOT NULL DEFAULT 0,
                    idempotency_key TEXT NOT NULL UNIQUE,
                    error_message TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_upload_jobs_status ON upload_jobs(status);

                -- 11. Download Jobs
                CREATE TABLE IF NOT EXISTS download_jobs (
                    id TEXT PRIMARY KEY,
                    archive_id TEXT NOT NULL,
                    target_path TEXT NOT NULL,
                    status TEXT NOT NULL,
                    priority INTEGER NOT NULL DEFAULT 5,
                    progress_pct REAL NOT NULL DEFAULT 0.0,
                    bytes_transferred INTEGER NOT NULL DEFAULT 0,
                    total_bytes INTEGER NOT NULL DEFAULT 0,
                    retry_count INTEGER NOT NULL DEFAULT 0,
                    error_message TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_download_jobs_status ON download_jobs(status);

                -- 12. Restoration History
                CREATE TABLE IF NOT EXISTS restoration_history (
                    id TEXT PRIMARY KEY,
                    archive_id TEXT NOT NULL REFERENCES archive_records(id) ON DELETE CASCADE,
                    restored_to_path TEXT NOT NULL,
                    restored_at INTEGER NOT NULL,
                    checksum_verified INTEGER NOT NULL,
                    file_mtime_at_restore INTEGER NOT NULL
                );

                -- 13. Scan Sessions
                CREATE TABLE IF NOT EXISTS scan_sessions (
                    id TEXT PRIMARY KEY,
                    started_at INTEGER NOT NULL,
                    completed_at INTEGER,
                    status TEXT NOT NULL,
                    files_scanned INTEGER NOT NULL DEFAULT 0,
                    bytes_scanned INTEGER NOT NULL DEFAULT 0,
                    skipped_protected INTEGER NOT NULL DEFAULT 0,
                    skipped_symlinks INTEGER NOT NULL DEFAULT 0
                );

                -- 14. Storage Snapshots
                CREATE TABLE IF NOT EXISTS storage_snapshots (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    captured_at INTEGER NOT NULL,
                    total_bytes INTEGER NOT NULL,
                    used_bytes INTEGER NOT NULL,
                    available_bytes INTEGER NOT NULL,
                    archived_bytes INTEGER NOT NULL,
                    recoverable_bytes INTEGER NOT NULL
                );

                -- 15. User Preferences
                CREATE TABLE IF NOT EXISTS user_preferences (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                -- 16. Excluded Paths
                CREATE TABLE IF NOT EXISTS excluded_paths (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT NOT NULL UNIQUE,
                    reason TEXT,
                    created_at INTEGER NOT NULL
                );

                -- 17. Pinned Files
                CREATE TABLE IF NOT EXISTS pinned_files (
                    file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
                    pinned_at INTEGER NOT NULL,
                    reason TEXT
                );

                -- 18. Automation Policies
                CREATE TABLE IF NOT EXISTS automation_policies (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    json_payload TEXT NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                -- 19. Audit Events
                CREATE TABLE IF NOT EXISTS audit_events (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    timestamp INTEGER NOT NULL,
                    actor TEXT NOT NULL,
                    action TEXT NOT NULL,
                    target_path TEXT,
                    outcome TEXT NOT NULL,
                    details TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_audit_timestamp ON audit_events(timestamp DESC);

                INSERT INTO database_migrations (version, applied_at) VALUES (1, strftime('%s', 'now'));
                COMMIT;",
            )?;
        }
        if current_version < 2 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE upload_jobs ADD COLUMN drive_file_id TEXT;
                 CREATE INDEX IF NOT EXISTS idx_files_size ON files(size_bytes DESC, id);
                 INSERT INTO database_migrations VALUES (2, strftime('%s', 'now'));
                 COMMIT;",
            )?;
        }
        if current_version < 3 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE files ADD COLUMN scan_fingerprint TEXT;
                 ALTER TABLE files ADD COLUMN is_available INTEGER NOT NULL DEFAULT 1;
                 CREATE INDEX IF NOT EXISTS idx_archive_file_hash ON archive_records(file_id, sha256);
                 CREATE INDEX IF NOT EXISTS idx_available_category_size
                 ON files(category, size_bytes DESC, id) WHERE is_available = 1;
                 INSERT INTO database_migrations VALUES (3, strftime('%s', 'now'));
                 COMMIT;",
            )?;
        }
        if current_version < 4 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 UPDATE automation_policies
                 SET json_payload = json_set(json_payload, '$.automation.auto_scan', json('false'))
                 WHERE json_valid(json_payload);
                 INSERT INTO database_migrations VALUES (4, strftime('%s', 'now'));
                 COMMIT;",
            )?;
        }
        if current_version < 5 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE upload_jobs ADD COLUMN resumable_session BLOB;
                 INSERT INTO database_migrations VALUES (5, strftime('%s', 'now'));
                 COMMIT;",
            )?;
        }
        if current_version < 6 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE upload_jobs ADD COLUMN drive_account_id TEXT;
                 INSERT INTO database_migrations VALUES (6, strftime('%s', 'now'));
                 COMMIT;",
            )?;
        }
        Ok(())
    }

    pub fn recover_interrupted_jobs(&self) -> NovaResult<usize> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();
        let u = conn.execute(
            "UPDATE upload_jobs SET status = 'pending', updated_at = ?1 WHERE status IN ('in_progress', 'paused')",
            params![now],
        )?;
        let d = conn.execute(
            "UPDATE download_jobs SET status = 'pending', updated_at = ?1 WHERE status IN ('in_progress', 'paused')",
            params![now],
        )?;
        Ok(u + d)
    }

    pub fn backup_to(&self, dest: &Path) -> NovaResult<()> {
        if self.db_path == Path::new(":memory:") {
            return Err(NovaError::InvalidInput(
                "Cannot backup in-memory database".to_string(),
            ));
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if dest.exists() {
            return Err(NovaError::Conflict(
                "A backup already exists at this destination".into(),
            ));
        }
        let conn = self.lock_conn()?;
        let dest_str = dest.to_string_lossy().replace('\'', "''");
        conn.execute_batch(&format!("VACUUM INTO '{}';", dest_str))?;
        Ok(())
    }

    pub fn integrity_check(&self) -> NovaResult<bool> {
        let conn = self.lock_conn()?;
        let res: String = conn.query_row("PRAGMA integrity_check;", [], |row| row.get(0))?;
        Ok(res.eq_ignore_ascii_case("ok"))
    }

    pub fn last_scan_timestamp(&self) -> NovaResult<i64> {
        let conn = self.lock_conn()?;
        Ok(conn.query_row(
            "SELECT COALESCE(MAX(timestamp), 0) FROM audit_events
             WHERE action IN ('AUTO_SCAN_STARTED', 'AUTO_SCAN_FAILED', 'STORAGE_SCAN')",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn get_settings(&self) -> NovaResult<AppSettings> {
        let conn = self.lock_conn()?;
        let row: Option<String> = conn
            .query_row(
                "SELECT json_payload FROM automation_policies WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match row {
            Some(json) => {
                let mut settings: AppSettings = serde_json::from_str(&json).map_err(|_| {
                    NovaError::InvalidInput("Stored settings are unreadable".into())
                })?;
                if let Some(encoded) = settings.google_client_secret.strip_prefix("dpapi:") {
                    let encrypted = STANDARD.decode(encoded).map_err(|_| {
                        NovaError::SecurityViolation("OAuth configuration is unreadable".into())
                    })?;
                    let decoded = crate::security::dpapi::unprotect_bytes(&encrypted)?;
                    settings.google_client_secret = String::from_utf8(decoded).map_err(|_| {
                        NovaError::SecurityViolation("OAuth configuration is unreadable".into())
                    })?;
                }
                Ok(settings)
            }
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        let mut stored = settings.clone();
        if !stored.google_client_secret.is_empty() {
            let encrypted =
                crate::security::dpapi::protect_bytes(stored.google_client_secret.as_bytes())?;
            stored.google_client_secret = format!("dpapi:{}", STANDARD.encode(encrypted));
        }
        let json =
            serde_json::to_string(&stored).map_err(|e| NovaError::InvalidInput(e.to_string()))?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT INTO automation_policies (id, json_payload, updated_at)
             VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET json_payload = excluded.json_payload, updated_at = excluded.updated_at",
            params![json, now],
        )?;
        Ok(())
    }

    pub fn upsert_file(&self, f: &FileRecord) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        Self::write_file(&conn, f, None, true)
    }

    pub fn write_scan_batch(&self, files: &[(FileRecord, Option<String>, bool)]) -> NovaResult<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        for (file, fingerprint, hashed) in files {
            Self::write_file(&tx, file, fingerprint.as_deref(), *hashed)?;
        }
        tx.commit()?;
        Ok(())
    }

    fn write_file(
        conn: &Connection,
        f: &FileRecord,
        fingerprint: Option<&str>,
        hash_computed: bool,
    ) -> NovaResult<()> {
        let labels_json = serde_json::to_string(&f.labels).unwrap_or_else(|_| "[]".to_string());
        conn.prepare_cached(
            "INSERT INTO files (
                id, path, filename, extension, detected_mime, size_bytes, sha256,
                created_at, modified_at, accessed_at, category, labels_json, importance_score,
                is_duplicate, is_pinned, is_archived, last_scanned_at, scan_fingerprint
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
            ON CONFLICT(path) DO UPDATE SET
                filename = excluded.filename,
                extension = excluded.extension,
                detected_mime = excluded.detected_mime,
                size_bytes = excluded.size_bytes,
                sha256 = excluded.sha256,
                created_at = excluded.created_at,
                modified_at = excluded.modified_at,
                accessed_at = excluded.accessed_at,
                category = excluded.category,
                labels_json = excluded.labels_json,
                importance_score = excluded.importance_score,
                is_duplicate = excluded.is_duplicate,
                is_available = 1,
                scan_fingerprint = excluded.scan_fingerprint,
                last_scanned_at = excluded.last_scanned_at",
        )?.execute(params![
                f.id,
                f.path,
                f.filename,
                f.extension,
                f.detected_mime,
                f.size_bytes as i64,
                f.sha256,
                f.created_at,
                f.modified_at,
                f.accessed_at,
                f.category,
                labels_json,
                f.importance_score,
                f.is_duplicate as i32,
                f.is_pinned as i32,
                f.is_archived as i32,
                f.last_scanned_at,
                fingerprint,
            ])?;
        if let Some(hash) = f.sha256.as_ref().filter(|_| hash_computed) {
            conn.prepare_cached(
                "INSERT INTO file_checksums (file_id, sha256, computed_at)
                 SELECT id, ?2, ?3 FROM files WHERE path = ?1",
            )?
            .execute(params![f.path, hash, f.last_scanned_at])?;
        }
        Ok(())
    }

    pub fn scan_file_by_path(
        &self,
        path: &str,
    ) -> NovaResult<Option<(FileRecord, Option<String>)>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, path, filename, extension, detected_mime, size_bytes, sha256,
                    created_at, modified_at, accessed_at, category, labels_json, importance_score,
                    is_duplicate, is_pinned, is_archived, last_scanned_at, scan_fingerprint
             FROM files WHERE path = ?1",
        )?;
        Ok(stmt
            .query_row([path], |row| Ok((Self::map_file_row(row)?, row.get(17)?)))
            .optional()?)
    }

    pub fn invalidate_scan_path(&self, path: &str) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE files SET is_available = 0, is_duplicate = 0, scan_fingerprint = NULL WHERE path = ?1",
            [path],
        )?;
        Ok(())
    }

    pub fn reconcile_scan(
        &self,
        completed_roots: &[std::path::PathBuf],
        seen: &std::collections::HashSet<String>,
    ) -> NovaResult<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let mut unavailable = Vec::new();
        {
            let mut query = tx.prepare("SELECT path FROM files WHERE is_available = 1")?;
            let rows = query.query_map([], |row| row.get::<_, String>(0))?;
            for row in rows {
                let path = row?;
                if !seen.contains(&path)
                    && completed_roots
                        .iter()
                        .any(|root| Path::new(&path).starts_with(root))
                {
                    unavailable.push(path);
                }
            }
        }
        {
            let mut update =
                tx.prepare("UPDATE files SET is_available = 0, is_duplicate = 0 WHERE path = ?1")?;
            for path in unavailable {
                update.execute([path])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_file_by_path(&self, path: &str) -> NovaResult<Option<FileRecord>> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, path, filename, extension, detected_mime, size_bytes, sha256,
                    created_at, modified_at, accessed_at, category, labels_json, importance_score,
                    is_duplicate, is_pinned, is_archived, last_scanned_at
             FROM files WHERE path = ?1",
            params![path],
            Self::map_file_row,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn get_file_by_id(&self, id: &str) -> NovaResult<Option<FileRecord>> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, path, filename, extension, detected_mime, size_bytes, sha256,
                    created_at, modified_at, accessed_at, category, labels_json, importance_score,
                    is_duplicate, is_pinned, is_archived, last_scanned_at
             FROM files WHERE id = ?1",
            params![id],
            Self::map_file_row,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn list_files(&self, limit: usize, category: Option<&str>) -> NovaResult<Vec<FileRecord>> {
        self.list_file_page(limit, 0, category, None)
    }

    pub fn list_file_page(
        &self,
        limit: usize,
        offset: usize,
        category: Option<&str>,
        search: Option<&str>,
    ) -> NovaResult<Vec<FileRecord>> {
        let conn = self.lock_conn()?;
        let search = search.filter(|text| !text.is_empty());
        let mut statement = conn.prepare_cached(
            "SELECT id, path, filename, extension, detected_mime, size_bytes, sha256,
                    created_at, modified_at, accessed_at, category, labels_json, importance_score,
                    is_duplicate, is_pinned, is_archived, last_scanned_at
             FROM files WHERE is_available = 1
                 AND (?1 IS NULL OR category = ?1)
                 AND (?2 IS NULL OR instr(lower(filename), lower(?2)) > 0 OR instr(lower(path), lower(?2)) > 0)
             ORDER BY size_bytes DESC, id LIMIT ?3 OFFSET ?4",
        )?;
        let rows = statement.query_map(
            params![category, search, limit as i64, offset as i64],
            Self::map_file_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn recommendation_files(
        &self,
        cutoff: i64,
        large_file_bytes: u64,
    ) -> NovaResult<Vec<FileRecord>> {
        let conn = self.lock_conn()?;
        let mut statement = conn.prepare_cached(
            "SELECT id, path, filename, extension, detected_mime, size_bytes, sha256,
                    created_at, modified_at, accessed_at, category, labels_json, importance_score,
                    is_duplicate, is_pinned, is_archived, last_scanned_at
             FROM files AS f WHERE is_available = 1 AND is_pinned = 0 AND is_archived = 0
             AND (is_duplicate = 1 OR size_bytes >= ?1 OR modified_at <= ?2
                 OR lower(path) LIKE '%downloads%')
             AND NOT EXISTS (
                 SELECT 1 FROM archive_records a
                 WHERE a.file_id = f.id AND a.sha256 = f.sha256
                   AND a.dry_run = 0 AND a.restoration_status = 'local_retained'
             )",
        )?;
        let rows = statement.query_map(
            params![large_file_bytes.min(i64::MAX as u64), cutoff],
            Self::map_file_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_file_pinned(&self, file_id: &str, pinned: bool) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();
        conn.execute(
            "UPDATE files SET is_pinned = ?1 WHERE id = ?2",
            params![pinned as i32, file_id],
        )?;
        if pinned {
            conn.execute(
                "INSERT INTO pinned_files (file_id, pinned_at, reason)
                 VALUES (?1, ?2, 'User pinned')
                 ON CONFLICT(file_id) DO NOTHING",
                params![file_id, now],
            )?;
        } else {
            conn.execute(
                "DELETE FROM pinned_files WHERE file_id = ?1",
                params![file_id],
            )?;
        }
        Ok(())
    }

    pub fn mark_duplicates(&self) -> NovaResult<(u64, u64)> {
        let conn = self.lock_conn()?;
        conn.execute(
            "WITH duplicates AS MATERIALIZED (
                 SELECT sha256 FROM files
                 WHERE sha256 IS NOT NULL AND is_archived = 0 AND is_available = 1
                 GROUP BY sha256 HAVING COUNT(*) > 1
             )
             UPDATE files SET is_duplicate =
                 (is_archived = 0 AND is_available = 1 AND sha256 IS NOT NULL AND sha256 IN duplicates)
             WHERE is_duplicate = 1 OR
                 (is_archived = 0 AND is_available = 1 AND sha256 IS NOT NULL AND sha256 IN duplicates)", [],
        )?;
        Self::query_duplicate_totals(&conn)
    }

    pub fn duplicate_totals(&self) -> NovaResult<(u64, u64)> {
        Self::query_duplicate_totals(&*self.lock_conn()?)
    }

    fn query_duplicate_totals(conn: &Connection) -> NovaResult<(u64, u64)> {
        let (count, wasted): (u64, u64) = conn.query_row(
            "SELECT COALESCE(SUM(cnt - 1), 0), COALESCE(SUM((cnt - 1) * sz), 0)
             FROM (
                 SELECT COUNT(*) AS cnt, MAX(size_bytes) AS sz
                 FROM files WHERE is_duplicate = 1 AND is_available = 1 AND is_archived = 0
                 GROUP BY sha256 HAVING COUNT(*) > 1
             )",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((count, wasted))
    }

    pub fn get_category_stats(&self) -> NovaResult<Vec<CategoryStat>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT category, COUNT(*), COALESCE(SUM(size_bytes), 0)
             FROM files WHERE is_available = 1 GROUP BY category ORDER BY SUM(size_bytes) DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CategoryStat {
                category: r.get(0)?,
                file_count: r.get::<_, i64>(1)? as u64,
                total_bytes: r.get::<_, i64>(2)? as u64,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_scan_aggregates(&self) -> NovaResult<(u64, u64, u64, u64, u64, u64)> {
        let conn = self.lock_conn()?;
        let (scanned_cnt, scanned_bytes): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM files WHERE is_available = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (arch_cnt, arch_bytes): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(c.size_bytes), 0)
             FROM archive_records a
             JOIN cloud_references c ON a.cloud_ref_id = c.id
             WHERE a.dry_run = 0 AND a.archive_status IN ('ARCHIVED', 'archived')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let pending_uploads: i64 = conn.query_row(
            "SELECT COUNT(*) FROM upload_jobs WHERE status IN ('pending', 'in_progress', 'paused')",
            [],
            |r| r.get(0),
        )?;
        let failed_uploads: i64 = conn.query_row(
            "SELECT COUNT(*) FROM upload_jobs WHERE status = 'failed'",
            [],
            |r| r.get(0),
        )?;
        Ok((
            scanned_cnt as u64,
            scanned_bytes as u64,
            arch_cnt as u64,
            arch_bytes as u64,
            pending_uploads as u64,
            failed_uploads as u64,
        ))
    }

    pub fn insert_archive_record(&self, rec: &ArchiveRecord) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        let cloud_ref_id = uuid::Uuid::new_v4().to_string();
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = (|| -> NovaResult<()> {
            conn.execute(
                "INSERT INTO cloud_references (
                    id, drive_file_id, drive_folder_id, drive_folder_name,
                    md5_checksum, size_bytes, created_at, verified_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(drive_file_id) DO UPDATE SET
                    md5_checksum = excluded.md5_checksum,
                    verified_at = excluded.verified_at",
                params![
                    cloud_ref_id,
                    rec.drive_file_id,
                    rec.drive_folder_id,
                    rec.drive_folder_name,
                    rec.md5_checksum,
                    rec.size_bytes as i64,
                    rec.archived_at,
                    rec.archived_at,
                ],
            )?;
            let actual_cloud_ref_id: String = conn.query_row(
                "SELECT id FROM cloud_references WHERE drive_file_id = ?1",
                params![rec.drive_file_id],
                |r| r.get(0),
            )?;
            conn.execute(
                "INSERT INTO archive_records (
                    id, file_id, cloud_ref_id, original_path, original_filename,
                    placeholder_path, mime_type, sha256, original_modified_at,
                    archived_at, archive_status, restoration_status, dry_run
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    rec.id,
                    rec.file_id,
                    actual_cloud_ref_id,
                    rec.original_path,
                    rec.original_filename,
                    rec.placeholder_path,
                    rec.mime_type,
                    rec.sha256,
                    rec.original_modified_at,
                    rec.archived_at,
                    rec.archive_status,
                    rec.restoration_status,
                    rec.dry_run as i32,
                ],
            )?;
            if !rec.dry_run && rec.restoration_status != "local_retained" {
                conn.execute(
                    "UPDATE files SET is_archived = 1 WHERE id = ?1",
                    params![rec.file_id],
                )?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                conn.execute_batch("COMMIT;")?;
                Ok(())
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    pub fn get_archive_record(&self, archive_id: &str) -> NovaResult<Option<ArchiveRecord>> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT a.id, a.file_id, a.original_path, a.original_filename, a.placeholder_path,
                    c.drive_file_id, c.drive_folder_id, c.drive_folder_name, c.size_bytes,
                    a.mime_type, a.sha256, c.md5_checksum, a.original_modified_at,
                    a.archived_at, a.archive_status, a.restoration_status, a.dry_run
             FROM archive_records a
             JOIN cloud_references c ON a.cloud_ref_id = c.id
             WHERE a.id = ?1",
            params![archive_id],
            Self::map_archive_row,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn list_archive_records(&self) -> NovaResult<Vec<ArchiveRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT a.id, a.file_id, a.original_path, a.original_filename, a.placeholder_path,
                    c.drive_file_id, c.drive_folder_id, c.drive_folder_name, c.size_bytes,
                    a.mime_type, a.sha256, c.md5_checksum, a.original_modified_at,
                    a.archived_at, a.archive_status, a.restoration_status, a.dry_run
             FROM archive_records a
             JOIN cloud_references c ON a.cloud_ref_id = c.id
             ORDER BY a.archived_at DESC",
        )?;
        let rows = stmt.query_map([], Self::map_archive_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn mark_restored(&self, archive_id: &str, restored_to: &str, mtime: i64) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();
        let rest_id = uuid::Uuid::new_v4().to_string();
        conn.execute(
            "UPDATE archive_records
             SET restoration_status = 'restored', archive_status = 'restored'
             WHERE id = ?1",
            params![archive_id],
        )?;
        conn.execute(
            "UPDATE files SET is_archived = 0
             WHERE id = (SELECT file_id FROM archive_records WHERE id = ?1)",
            params![archive_id],
        )?;
        conn.execute(
            "INSERT INTO restoration_history (id, archive_id, restored_to_path, restored_at, checksum_verified, file_mtime_at_restore)
             VALUES (?1, ?2, ?3, ?4, 1, ?5)",
            params![rest_id, archive_id, restored_to, now, mtime],
        )?;
        Ok(())
    }

    pub fn list_restored_history(&self) -> NovaResult<Vec<(ArchiveRecord, i64, String, i64)>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT a.id, a.file_id, a.original_path, a.original_filename, a.placeholder_path,
                    c.drive_file_id, c.drive_folder_id, c.drive_folder_name, c.size_bytes,
                    a.mime_type, a.sha256, c.md5_checksum, a.original_modified_at,
                    a.archived_at, a.archive_status, a.restoration_status, a.dry_run,
                    r.restored_at, r.restored_to_path, r.file_mtime_at_restore
             FROM restoration_history r
             JOIN archive_records a ON r.archive_id = a.id
             JOIN cloud_references c ON a.cloud_ref_id = c.id
             WHERE a.restoration_status = 'restored'
             ORDER BY r.restored_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let rec = Self::map_archive_row(row)?;
            let restored_at: i64 = row.get(17)?;
            let restored_to: String = row.get(18)?;
            let mtime: i64 = row.get(19)?;
            Ok((rec, restored_at, restored_to, mtime))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn insert_upload_job(&self, job: &JobRecord, idempotency_key: &str) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO upload_jobs (
                id, file_id, file_path, status, priority, progress_pct,
                bytes_transferred, total_bytes, retry_count, idempotency_key,
                error_message, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(idempotency_key) DO NOTHING",
            params![
                job.id,
                job.target_id,
                job.file_path,
                job.status,
                job.priority,
                job.progress_pct,
                job.bytes_transferred as i64,
                job.total_bytes as i64,
                job.retry_count,
                idempotency_key,
                job.error_message,
                job.created_at,
                job.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn claim_upload_job(
        &self,
        job: &JobRecord,
        key: &str,
    ) -> NovaResult<(String, Option<String>)> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "INSERT INTO upload_jobs (
                 id, file_id, file_path, status, priority, total_bytes,
                 idempotency_key, created_at, updated_at
             ) VALUES (?1, ?2, ?3, 'in_progress', ?4, ?5, ?6, ?7, ?7)
             ON CONFLICT(idempotency_key) DO UPDATE SET
                 status = 'in_progress', progress_pct = 0, bytes_transferred = 0,
                 retry_count = retry_count + 1, error_message = NULL, updated_at = excluded.updated_at
             WHERE upload_jobs.status IN ('failed', 'pending', 'cancelled')
             RETURNING id, drive_file_id",
            params![job.id, job.target_id, job.file_path, job.priority, job.total_bytes, key, job.created_at],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| NovaError::Conflict("A matching archive job already exists".into()))
    }

    pub fn retry_upload_checksum(&self, job_id: &str, file_id: &str) -> NovaResult<String> {
        let key: String = self
            .lock_conn()?
            .query_row(
                "SELECT idempotency_key FROM upload_jobs
             WHERE id = ?1 AND file_id = ?2 AND status IN ('pending', 'failed', 'cancelled')",
                params![job_id, file_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| NovaError::InvalidInput("Select a retryable upload job".into()))?;
        let (_, checksum) = key
            .rsplit_once(':')
            .filter(|(_, suffix)| suffix.len() == 64)
            .ok_or_else(|| {
                NovaError::InvalidInput("Select the file again to start a new archive".into())
            })?;
        Ok(checksum.to_owned())
    }

    pub fn bind_upload_account(&self, job_id: &str, account_id: &str) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        let updated = conn.execute(
            "UPDATE upload_jobs SET drive_account_id = ?1
             WHERE id = ?2 AND status = 'in_progress' AND
             (drive_account_id = ?1 OR (drive_account_id IS NULL AND drive_file_id IS NULL))",
            params![account_id, job_id],
        )?;
        if updated == 0 {
            return Err(NovaError::AuthRequired(
                "Reconnect the original Google account to resume this archive".into(),
            ));
        }
        Ok(())
    }

    pub fn reserve_upload_file(&self, job_id: &str, drive_id: &str) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE upload_jobs SET drive_file_id = ?1 WHERE id = ?2 AND status = 'in_progress'",
            params![drive_id, job_id],
        )?;
        Ok(())
    }

    pub fn save_upload_session(&self, job_id: &str, session: Option<&str>) -> NovaResult<()> {
        let secret = session
            .map(|url| crate::security::dpapi::protect_bytes(url.as_bytes()))
            .transpose()?;
        self.lock_conn()?.execute(
            "UPDATE upload_jobs SET resumable_session = ?1 WHERE id = ?2",
            params![secret, job_id],
        )?;
        Ok(())
    }

    pub fn load_upload_session(&self, job_id: &str) -> NovaResult<Option<String>> {
        let encrypted: Option<Vec<u8>> = self.lock_conn()?.query_row(
            "SELECT resumable_session FROM upload_jobs WHERE id = ?1",
            [job_id],
            |row| row.get(0),
        )?;
        encrypted
            .map(|bytes| {
                let plaintext = crate::security::dpapi::unprotect_bytes(&bytes)?;
                String::from_utf8(plaintext).map_err(|_| {
                    NovaError::SecurityViolation("Upload session data is unreadable".into())
                })
            })
            .transpose()
    }

    pub fn claim_download_job(
        &self,
        id: &str,
        archive_id: &str,
        path: &str,
        bytes: u64,
    ) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT INTO download_jobs (id, archive_id, target_path, status, total_bytes, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'in_progress', ?4, ?5, ?5)
             ON CONFLICT(id) DO UPDATE SET target_path = excluded.target_path,
                 status = 'in_progress', progress_pct = 0, bytes_transferred = 0,
                 retry_count = retry_count + 1, error_message = NULL, updated_at = excluded.updated_at",
            params![id, archive_id, path, bytes, now],
        )?;
        Ok(())
    }

    pub fn update_download_job(
        &self,
        id: &str,
        status: &str,
        bytes: u64,
        error: Option<&str>,
    ) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE download_jobs
             SET status = ?1, bytes_transferred = ?2, error_message = ?3, updated_at = ?4,
                 progress_pct = CASE WHEN ?1 = 'completed' THEN 100
                                     WHEN total_bytes > 0 THEN MIN(99, ?2 * 100.0 / total_bytes)
                                     ELSE 0 END
             WHERE id = ?5",
            params![status, bytes, error, Utc::now().timestamp(), id],
        )?;
        Ok(())
    }

    pub fn update_upload_job_status(
        &self,
        job_id: &str,
        status: &str,
        progress_pct: f64,
        bytes_transferred: u64,
        error_message: Option<&str>,
    ) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();
        conn.execute(
            "UPDATE upload_jobs
             SET status = ?1, progress_pct = ?2, bytes_transferred = ?3, error_message = ?4, updated_at = ?5
             WHERE id = ?6",
            params![
                status,
                progress_pct,
                bytes_transferred as i64,
                error_message,
                now,
                job_id
            ],
        )?;
        Ok(())
    }

    pub fn list_jobs(&self) -> NovaResult<Vec<JobRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, 'upload' AS job_type, file_id, file_path, status, priority, progress_pct,
                    bytes_transferred, total_bytes, retry_count, error_message, created_at, updated_at
             FROM upload_jobs
             UNION ALL
             SELECT id, 'download' AS job_type, archive_id, target_path, status, priority, progress_pct,
                    bytes_transferred, total_bytes, retry_count, error_message, created_at, updated_at
             FROM download_jobs
             ORDER BY created_at DESC LIMIT 200",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(JobRecord {
                id: r.get(0)?,
                job_type: r.get(1)?,
                target_id: r.get(2)?,
                file_path: r.get(3)?,
                status: r.get(4)?,
                priority: r.get(5)?,
                progress_pct: r.get(6)?,
                bytes_transferred: r.get::<_, i64>(7)? as u64,
                total_bytes: r.get::<_, i64>(8)? as u64,
                retry_count: r.get(9)?,
                error_message: r.get(10)?,
                created_at: r.get(11)?,
                updated_at: r.get(12)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn append_audit_log(
        &self,
        actor: &str,
        action: &str,
        target_path: Option<&str>,
        outcome: &str,
        details: &str,
    ) -> NovaResult<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT INTO audit_events (timestamp, actor, action, target_path, outcome, details)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![now, actor, action, target_path, outcome, details],
        )?;
        Ok(())
    }

    pub fn list_audit_logs(&self, limit: usize) -> NovaResult<Vec<AuditLogEntry>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, timestamp, actor, action, target_path, outcome, details
             FROM audit_events ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(AuditLogEntry {
                id: r.get(0)?,
                timestamp: r.get(1)?,
                actor: r.get(2)?,
                action: r.get(3)?,
                target_path: r.get(4)?,
                outcome: r.get(5)?,
                details: r.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    fn map_file_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<FileRecord> {
        let labels_str: String = r.get(11)?;
        let labels: Vec<String> = serde_json::from_str(&labels_str).unwrap_or_default();
        Ok(FileRecord {
            id: r.get(0)?,
            path: r.get(1)?,
            filename: r.get(2)?,
            extension: r.get(3)?,
            detected_mime: r.get(4)?,
            size_bytes: r.get::<_, i64>(5)? as u64,
            sha256: r.get(6)?,
            created_at: r.get(7)?,
            modified_at: r.get(8)?,
            accessed_at: r.get(9)?,
            category: r.get(10)?,
            labels,
            importance_score: r.get(12)?,
            is_duplicate: r.get::<_, i32>(13)? != 0,
            is_pinned: r.get::<_, i32>(14)? != 0,
            is_archived: r.get::<_, i32>(15)? != 0,
            last_scanned_at: r.get(16)?,
        })
    }

    fn map_archive_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ArchiveRecord> {
        Ok(ArchiveRecord {
            id: r.get(0)?,
            file_id: r.get(1)?,
            original_path: r.get(2)?,
            original_filename: r.get(3)?,
            placeholder_path: r.get(4)?,
            drive_file_id: r.get(5)?,
            drive_folder_id: r.get(6)?,
            drive_folder_name: r.get(7)?,
            size_bytes: r.get::<_, i64>(8)? as u64,
            mime_type: r.get(9)?,
            sha256: r.get(10)?,
            md5_checksum: r.get(11)?,
            original_modified_at: r.get(12)?,
            archived_at: r.get(13)?,
            archive_status: r.get(14)?,
            restoration_status: r.get(15)?,
            dry_run: r.get::<_, i32>(16)? != 0,
        })
    }
}

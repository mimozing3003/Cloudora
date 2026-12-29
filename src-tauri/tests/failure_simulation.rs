use cloudora_lib::commands::open_profile_context;
use cloudora_lib::db::Database;
use cloudora_lib::drive::DriveClient;
use cloudora_lib::error::NovaError;
use cloudora_lib::intelligence::{
    classify_and_score, detect_mime_from_header, generate_recommendations,
};
use cloudora_lib::models::{AppSettings, ArchiveRecord, FileRecord, JobRecord, ScoringWeights};
use cloudora_lib::pipeline::{archive_file_transactional, evaluate_rearchive_candidates};
use cloudora_lib::placeholder::{create_placeholder, write_recovery_manifest};
use cloudora_lib::scanner::scan_folders;
use cloudora_lib::security::{dpapi, is_protected_path, sanitize_filename, validate_safe_path};
use std::fs::{self, OpenOptions};
use std::path::Path;
use tempfile::TempDir;

#[test]
fn test_protected_paths_blocked() {
    assert!(is_protected_path(Path::new(r"C:\Windows\System32\cmd.exe")));
    assert!(is_protected_path(Path::new(
        r"C:\Program Files\App\app.exe"
    )));
    assert!(is_protected_path(Path::new(
        r"C:\Program Files (x86)\Old\a.dll"
    )));
    assert!(is_protected_path(Path::new(
        r"C:\ProgramData\Microsoft\x.dat"
    )));
    assert!(is_protected_path(Path::new(
        r"C:\Users\Test\AppData\Local\Google\Chrome\User Data\Default\Cookies"
    )));
    assert!(is_protected_path(Path::new(r"C:\pagefile.sys")));
    assert!(!is_protected_path(Path::new(
        r"C:\Users\Test\Documents\thesis.pdf"
    )));
}

#[test]
fn test_path_traversal_and_reserved_names_rejected() {
    assert!(validate_safe_path(Path::new(r"C:\Users\Test\..\..\Windows\win.ini")).is_err());
    assert!(validate_safe_path(Path::new(r"C:\Users\Test\Documents\CON.txt")).is_err());
    assert!(validate_safe_path(Path::new(r"C:\Users\Test\Documents\NUL")).is_err());
    assert!(sanitize_filename("../evil.txt").is_err());
    assert!(sanitize_filename("report_2026.pdf").is_ok());
}

#[test]
fn test_magic_byte_prevents_extension_spoofing() {
    let dir = TempDir::new().unwrap();
    let spoofed_pdf = dir.path().join("invoice.pdf");
    fs::write(&spoofed_pdf, b"MZ\x90\x00\x03\x00\x00\x00").unwrap();
    assert_eq!(
        detect_mime_from_header(&spoofed_pdf, "pdf"),
        "application/x-msdownload"
    );

    let real_pdf = dir.path().join("real.pdf");
    fs::write(&real_pdf, b"%PDF-1.7\n1 0 obj").unwrap();
    assert_eq!(detect_mime_from_header(&real_pdf, "pdf"), "application/pdf");
}

#[test]
fn test_multilabel_classification_and_explainable_recommendations() {
    let dir = TempDir::new().unwrap();
    let notes = dir.path().join("DSA_Notes_Semester_3.pdf");
    fs::write(&notes, b"%PDF-1.7 study notes").unwrap();

    let (cat, labels, score) = classify_and_score(
        &notes,
        "pdf",
        "application/pdf",
        1024,
        1000,
        1000,
        false,
        false,
        100 * 1024 * 1024,
        60,
    );
    assert_eq!(cat.as_str(), "Academic");
    assert!(labels.contains(&"Academic".to_string()));
    assert!(score >= 60.0);

    let rec_input = vec![FileRecord {
        id: "f-rec".into(),
        path: notes.to_string_lossy().to_string(),
        filename: "DSA_Notes_Semester_3.pdf".into(),
        extension: "pdf".into(),
        detected_mime: "application/pdf".into(),
        size_bytes: 1024,
        sha256: Some("abc".into()),
        created_at: 1000,
        modified_at: 1000,
        accessed_at: 1000,
        category: "Academic".into(),
        labels,
        importance_score: score,
        is_duplicate: true,
        is_pinned: false,
        is_archived: false,
        last_scanned_at: 1000,
    }];
    let recs = generate_recommendations(
        &rec_input,
        100 * 1024 * 1024,
        60,
        &ScoringWeights::default(),
        false,
    );
    assert_eq!(recs.len(), 1);
    assert!(!recs[0].considered_factors.is_empty());
    assert!(!recs[0].risk_note.is_empty());
}

#[test]
fn test_multi_user_profile_isolation() {
    let root = TempDir::new().unwrap();
    let mut contexts = Vec::new();
    for i in 1..=5 {
        let pid = format!("user_{}", i);
        let ctx = open_profile_context(root.path(), &pid).unwrap();
        ctx.db
            .upsert_file(&FileRecord {
                id: format!("file-{}", i),
                path: format!("C:\\Users\\User{}\\Documents\\secret.pdf", i),
                filename: "secret.pdf".into(),
                extension: "pdf".into(),
                detected_mime: "application/pdf".into(),
                size_bytes: 100 * i as u64,
                sha256: Some(format!("hash-{}", i)),
                created_at: 1000,
                modified_at: 1000,
                accessed_at: 1000,
                category: "Personal".into(),
                labels: vec!["Personal".into()],
                importance_score: 80.0,
                is_duplicate: false,
                is_pinned: false,
                is_archived: false,
                last_scanned_at: 1000,
            })
            .unwrap();
        contexts.push(ctx);
    }

    for (idx, ctx) in contexts.iter().enumerate() {
        let files = ctx.db.list_files(100, None).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].id, format!("file-{}", idx + 1));
    }
}

#[test]
fn test_sandbox_incremental_scan_and_duplicate_detection() {
    let sandbox = TempDir::new().unwrap();
    let f1 = sandbox.path().join("notes_a.txt");
    let f2 = sandbox.path().join("notes_b.txt");
    let f3 = sandbox.path().join("lecture_slides.pdf");
    fs::write(&f1, b"hello cloudora duplicate content").unwrap();
    fs::write(&f2, b"hello cloudora duplicate content").unwrap();
    fs::write(&f3, b"%PDF-1.7 lecture content").unwrap();

    let db = Database::open_in_memory().unwrap();
    let settings = AppSettings::default();
    let folders = vec![sandbox.path().to_string_lossy().to_string()];

    let prog = scan_folders(&db, &folders, &settings, |_| {}).unwrap();
    assert_eq!(prog.files_scanned, 3);

    let files = db.list_files(100, None).unwrap();
    assert_eq!(files.len(), 3);
    let dup_count = files.iter().filter(|f| f.is_duplicate).count();
    assert_eq!(dup_count, 2);
}

#[test]
fn test_database_crash_recovery_backup_and_integrity() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("cloudora.db");
    {
        let db = Database::open(&db_path).unwrap();
        db.insert_upload_job(
            &JobRecord {
                id: "job-1".into(),
                job_type: "upload".into(),
                target_id: "file-1".into(),
                file_path: "C:\\temp\\a.pdf".into(),
                status: "in_progress".into(),
                priority: 5,
                progress_pct: 42.0,
                bytes_transferred: 100,
                total_bytes: 240,
                retry_count: 0,
                error_message: None,
                created_at: 1000,
                updated_at: 1000,
            },
            "idem-1",
        )
        .unwrap();
        assert!(db.integrity_check().unwrap());
        db.backup_to(&dir.path().join("backup.db")).unwrap();
    }

    let db2 = Database::open(&db_path).unwrap();
    let jobs = db2.list_jobs().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].status, "pending");
}

#[test]
fn test_dpapi_roundtrip_and_placeholder_manifest() {
    let secret = b"oauth-refresh-token-12345";
    let enc = dpapi::protect_bytes(secret).unwrap();
    let dec = dpapi::unprotect_bytes(&enc).unwrap();
    assert_eq!(dec, secret);

    let dir = TempDir::new().unwrap();
    let orig = dir.path().join("video.mp4");
    fs::write(&orig, b"dummy").unwrap();
    let rec = ArchiveRecord {
        id: "arch-1".into(),
        file_id: "file-1".into(),
        original_path: orig.to_string_lossy().to_string(),
        original_filename: "video.mp4".into(),
        placeholder_path: String::new(),
        drive_file_id: "drive-123".into(),
        drive_folder_id: "folder-1".into(),
        drive_folder_name: "Videos".into(),
        size_bytes: 5,
        mime_type: "video/mp4".into(),
        sha256: "abc".into(),
        md5_checksum: None,
        original_modified_at: 1000,
        archived_at: 2000,
        archive_status: "ARCHIVED".into(),
        restoration_status: "cloud_only".into(),
        dry_run: false,
    };

    let manifest = write_recovery_manifest(dir.path(), &rec).unwrap();
    assert!(manifest.exists());

    let stub = create_placeholder(&orig, &rec, "nova", None).unwrap();
    assert!(stub.exists());
}

#[tokio::test]
async fn test_emergency_stop_dry_run_and_locked_file() {
    let dir = TempDir::new().unwrap();
    let sample = dir.path().join("important.txt");
    fs::write(&sample, b"irreplaceable data").unwrap();

    let db = Database::open_in_memory().unwrap();
    let drive = DriveClient::new(dir.path());
    let mut settings = AppSettings::default();

    db.upsert_file(&FileRecord {
        id: "f-dry".into(),
        path: sample.to_string_lossy().to_string(),
        filename: "important.txt".into(),
        extension: "txt".into(),
        detected_mime: "text/plain".into(),
        size_bytes: 18,
        sha256: None,
        created_at: 1000,
        modified_at: 1000,
        accessed_at: 1000,
        category: "Personal".into(),
        labels: vec!["Personal".into()],
        importance_score: 80.0,
        is_duplicate: false,
        is_pinned: false,
        is_archived: false,
        last_scanned_at: 1000,
    })
    .unwrap();

    // Emergency Stop must block archiving
    settings.automation.emergency_stop = true;
    let estop_err = archive_file_transactional(&db, &drive, dir.path(), &settings, "f-dry")
        .await
        .unwrap_err();
    assert!(matches!(estop_err, NovaError::SecurityViolation(_)));

    settings.automation.emergency_stop = false;
    let res = archive_file_transactional(&db, &drive, dir.path(), &settings, "f-dry")
        .await
        .unwrap();
    assert!(res.dry_run);
    assert!(sample.exists(), "Dry-run must NEVER delete local file");

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _lock = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&sample)
            .unwrap();
        let err = archive_file_transactional(&db, &drive, dir.path(), &settings, "f-dry")
            .await
            .unwrap_err();
        assert!(matches!(err, NovaError::FileLocked(_)));
    }
}

#[test]
fn test_rearchive_respects_grace_period() {
    let dir = TempDir::new().unwrap();
    let restored_file = dir.path().join("movie.mp4");
    fs::write(&restored_file, b"video bytes").unwrap();

    let db = Database::open_in_memory().unwrap();
    db.upsert_file(&FileRecord {
        id: "f-1".into(),
        path: restored_file.to_string_lossy().to_string(),
        filename: "movie.mp4".into(),
        extension: "mp4".into(),
        detected_mime: "video/mp4".into(),
        size_bytes: 11,
        sha256: Some("abc".into()),
        created_at: 1000,
        modified_at: 1000,
        accessed_at: 1000,
        category: "Media".into(),
        labels: vec!["Media".into()],
        importance_score: 48.0,
        is_duplicate: false,
        is_pinned: false,
        is_archived: false,
        last_scanned_at: 1000,
    })
    .unwrap();

    db.insert_archive_record(&ArchiveRecord {
        id: "a-1".into(),
        file_id: "f-1".into(),
        original_path: restored_file.to_string_lossy().to_string(),
        original_filename: "movie.mp4".into(),
        placeholder_path: String::new(),
        drive_file_id: "drv-1".into(),
        drive_folder_id: "fld-1".into(),
        drive_folder_name: "Videos".into(),
        size_bytes: 11,
        mime_type: "video/mp4".into(),
        sha256: "abc".into(),
        md5_checksum: None,
        original_modified_at: 1000,
        archived_at: 1000,
        archive_status: "ARCHIVED".into(),
        restoration_status: "cloud_only".into(),
        dry_run: false,
    })
    .unwrap();

    db.mark_restored("a-1", &restored_file.to_string_lossy(), 1000)
        .unwrap();

    let settings = AppSettings::default();
    let candidates = evaluate_rearchive_candidates(&db, &settings).unwrap();
    assert_eq!(candidates.len(), 1);
    assert!(!candidates[0].eligible);
}

#[cfg(windows)]
#[test]
fn upload_resume_keeps_one_job_and_binds_the_original_account() {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join("cloudora.db");
    let digest = "ab".repeat(32);
    let key = format!("archive-v2:file-1:{digest}");
    let job = JobRecord {
        id: "job-1".into(),
        job_type: "upload".into(),
        target_id: "file-1".into(),
        file_path: "C:\\temp\\a.pdf".into(),
        status: "in_progress".into(),
        priority: 5,
        progress_pct: 0.0,
        bytes_transferred: 0,
        total_bytes: 240,
        retry_count: 0,
        error_message: None,
        created_at: 1000,
        updated_at: 1000,
    };
    {
        let db = Database::open(&path).unwrap();
        assert_eq!(
            db.claim_upload_job(&job, &key).unwrap(),
            ("job-1".into(), None)
        );
        assert!(db.claim_upload_job(&job, &key).is_err());
        db.bind_upload_account("job-1", "first-account").unwrap();
        db.reserve_upload_file("job-1", "drive-object").unwrap();
        db.save_upload_session("job-1", Some("fixture-session"))
            .unwrap();
        db.update_upload_job_status("job-1", "paused", 50.0, 120, None)
            .unwrap();
        let ciphertext: Vec<u8> = rusqlite::Connection::open(&path)
            .unwrap()
            .query_row("SELECT resumable_session FROM upload_jobs", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_ne!(ciphertext, b"fixture-session");
    }
    let db = Database::open(&path).unwrap();
    assert_eq!(db.list_jobs().unwrap()[0].status, "pending");
    assert_eq!(db.retry_upload_checksum("job-1", "file-1").unwrap(), digest);
    let mut retry = job;
    retry.id = "retry-ignored".into();
    assert_eq!(
        db.claim_upload_job(&retry, &key).unwrap(),
        ("job-1".into(), Some("drive-object".into()))
    );
    assert!(db
        .bind_upload_account("job-1", "different-account")
        .is_err());
    db.bind_upload_account("job-1", "first-account").unwrap();
    assert_eq!(
        db.load_upload_session("job-1").unwrap().as_deref(),
        Some("fixture-session")
    );
    assert_eq!(db.list_jobs().unwrap().len(), 1);
}

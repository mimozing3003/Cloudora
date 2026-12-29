use cloudora_lib::db::Database;
use cloudora_lib::drive::DriveClient;
use cloudora_lib::error::NovaError;
use cloudora_lib::intelligence::generate_recommendations;
use cloudora_lib::models::{AppSettings, ArchiveRecord, FileRecord, ScoringWeights};
use cloudora_lib::pipeline::{archive_file_transactional, restore_archive_file};
use cloudora_lib::scanner::scan_folders;
use std::fs;
use tempfile::TempDir;

#[test]
fn task2_and_task3_disposable_dataset_scan_classification_and_recommendations() {
    let sandbox = TempDir::new().unwrap();
    let root = sandbox.path();

    // 10 PDFs
    for i in 0..10 {
        fs::write(
            root.join(format!("doc_{}.pdf", i)),
            format!("%PDF-1.7 document {}", i).as_bytes(),
        )
        .unwrap();
    }
    // 10 DOCX
    for i in 0..10 {
        let mut content = b"PK\x03\x04".to_vec();
        content.extend_from_slice(format!("docx_{}", i).as_bytes());
        fs::write(root.join(format!("report_{}.docx", i)), content).unwrap();
    }
    // 10 Images (5 PNG + 5 JPG)
    for i in 0..5 {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(format!("png_{}", i).as_bytes());
        fs::write(root.join(format!("photo_{}.png", i)), png).unwrap();

        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        jpg.extend_from_slice(format!("jpg_{}", i).as_bytes());
        fs::write(root.join(format!("pic_{}.jpg", i)), jpg).unwrap();
    }
    // 5 MP3
    for i in 0..5 {
        let mut mp3 = b"ID3".to_vec();
        mp3.extend_from_slice(format!("audio_{}", i).as_bytes());
        fs::write(root.join(format!("song_{}.mp3", i)), mp3).unwrap();
    }
    // 5 MP4
    for i in 0..5 {
        let mut mp4 = vec![
            0x00, 0x00, 0x00, 0x18, b'f', b't', b'y', b'p', b'm', b'p', b'4', b'2',
        ];
        mp4.extend_from_slice(format!("video_{}", i).as_bytes());
        fs::write(root.join(format!("clip_{}.mp4", i)), mp4).unwrap();
    }
    // 5 ZIP
    for i in 0..5 {
        let mut zip = b"PK\x03\x04".to_vec();
        zip.extend_from_slice(format!("zip_{}", i).as_bytes());
        fs::write(root.join(format!("bundle_{}.zip", i)), zip).unwrap();
    }
    // 5 Duplicate files (identical payload)
    for i in 0..5 {
        fs::write(
            root.join(format!("dup_{}.txt", i)),
            b"exact duplicate payload for cloudora validation",
        )
        .unwrap();
    }
    // 5 Unsupported / unknown binary files
    for i in 0..5 {
        fs::write(
            root.join(format!("unknown_{}.xyz", i)),
            format!("\x01\x02\x03\x04raw_{}", i).as_bytes(),
        )
        .unwrap();
    }
    // Protected simulated paths & excluded directory
    let prot_win = root.join("Windows").join("System32");
    fs::create_dir_all(&prot_win).unwrap();
    fs::write(prot_win.join("kernel_test.dll"), b"MZ\x90\x00").unwrap();

    let excl_dir = root.join("excluded_private");
    fs::create_dir_all(&excl_dir).unwrap();
    fs::write(excl_dir.join("keep_local.txt"), b"must stay excluded").unwrap();

    let db = Database::open_in_memory().unwrap();
    let mut settings = AppSettings::default();
    settings.excluded_paths = vec![excl_dir.to_string_lossy().to_string()];

    let folders = vec![root.to_string_lossy().to_string()];
    let prog = scan_folders(&db, &folders, &settings, |_| {}).unwrap();

    // 10+10+10+5+5+5+5+5 = 55 valid personal files; protected & excluded must be skipped
    assert_eq!(prog.files_scanned, 55, "Expected 55 personal files scanned");
    assert!(
        prog.skipped_protected >= 1,
        "Protected Windows path must be skipped"
    );

    let all = db.list_files(200, None).unwrap();
    assert_eq!(all.len(), 55);
    assert!(
        !all.iter().any(|f| f.path.contains("excluded_private")),
        "Excluded directory leaked into scan results"
    );
    assert!(
        !all.iter().any(|f| f.path.contains("System32")),
        "Protected directory leaked into scan results"
    );

    // Verify all 5 duplicates were flagged
    let dup_cnt = all.iter().filter(|f| f.is_duplicate).count();
    assert_eq!(dup_cnt, 5, "All 5 duplicate files should be flagged");

    // Verify MIME types & categories
    let pdfs = all
        .iter()
        .filter(|f| f.detected_mime == "application/pdf")
        .count();
    let zips = all
        .iter()
        .filter(|f| f.detected_mime == "application/zip")
        .count();
    let unknowns = all.iter().filter(|f| f.category == "Unknown").count();
    assert_eq!(pdfs, 10);
    assert_eq!(zips, 5);
    assert_eq!(unknowns, 5);

    // Pin 1 duplicate and verify it is excluded from recommendations
    let first_dup_id = all.iter().find(|f| f.is_duplicate).unwrap().id.clone();
    db.set_file_pinned(&first_dup_id, true).unwrap();

    let updated = db.list_files(200, None).unwrap();
    let recs = generate_recommendations(
        &updated,
        100 * 1024 * 1024,
        60,
        &ScoringWeights::default(),
        false,
    );
    assert!(
        !recs.iter().any(|r| r.file_id == first_dup_id),
        "Pinned file must never appear in recommendations"
    );
    // Recently modified non-duplicate PDFs should NOT be aggressively recommended (0 false positives)
    assert!(
        !recs.iter().any(|r| r.filename.starts_with("doc_")),
        "Recently created PDFs should not be aggressively recommended"
    );
    // Remaining 4 duplicates SHOULD be recommended with explanations
    assert_eq!(recs.len(), 4);
    for r in &recs {
        assert!(!r.reason.is_empty());
        assert!(!r.considered_factors.is_empty());
        assert!(!r.risk_note.is_empty());
    }
}

#[tokio::test]
async fn task5_and_task6_transactional_and_restoration_failure_guards() {
    let dir = TempDir::new().unwrap();
    let sample = dir.path().join("contract.pdf");
    fs::write(&sample, b"%PDF-1.7 important contract").unwrap();

    let db = Database::open_in_memory().unwrap();
    let drive = DriveClient::new(dir.path());
    let mut settings = AppSettings::default();
    settings.dry_run_mode = false;
    settings.auto_delete_approved = true;

    db.upsert_file(&FileRecord {
        id: "f-live".into(),
        path: sample.to_string_lossy().to_string(),
        filename: "contract.pdf".into(),
        extension: "pdf".into(),
        detected_mime: "application/pdf".into(),
        size_bytes: 27,
        sha256: Some("dummy".into()),
        created_at: 1000,
        modified_at: 1000,
        accessed_at: 1000,
        category: "Professional".into(),
        labels: vec!["Professional".into()],
        importance_score: 78.0,
        is_duplicate: false,
        is_pinned: false,
        is_archived: false,
        last_scanned_at: 1000,
    })
    .unwrap();

    // Missing auth must fail safely and preserve the local file
    let err = archive_file_transactional(&db, &drive, dir.path(), &settings, "f-live")
        .await
        .unwrap_err();
    assert!(matches!(err, NovaError::AuthRequired(_)));
    assert!(
        sample.exists(),
        "Local file must be preserved on auth failure"
    );

    // Restoration conflict & path traversal guards
    db.insert_archive_record(&ArchiveRecord {
        id: "arch-live".into(),
        file_id: "f-live".into(),
        original_path: sample.to_string_lossy().to_string(),
        original_filename: "contract.pdf".into(),
        placeholder_path: String::new(),
        drive_file_id: "drv-xyz".into(),
        drive_folder_id: "fld-xyz".into(),
        drive_folder_name: "Professional".into(),
        size_bytes: 27,
        mime_type: "application/pdf".into(),
        sha256: "dummy".into(),
        md5_checksum: None,
        original_modified_at: 1000,
        archived_at: 2000,
        archive_status: "ARCHIVED".into(),
        restoration_status: "cloud_only".into(),
        dry_run: false,
    })
    .unwrap();

    // Existing file at destination without overwrite_approved -> Conflict
    let conflict_err =
        restore_archive_file(&db, &drive, dir.path(), &settings, "arch-live", None, false)
            .await
            .unwrap_err();
    assert!(matches!(conflict_err, NovaError::Conflict(_)));

    // Path traversal in custom destination -> SecurityViolation
    let trav_err = restore_archive_file(
        &db,
        &drive,
        dir.path(),
        &settings,
        "arch-live",
        Some("C:\\Users\\Test\\..\\..\\Windows"),
        true,
    )
    .await
    .unwrap_err();
    assert!(matches!(trav_err, NovaError::SecurityViolation(_)));
}

#[cfg(windows)]
#[test]
fn scan_cache_rejects_content_replaced_with_same_size_and_timestamp() {
    use cloudora_lib::scanner::{compute_sha256, scan_folders};
    use std::fs::FileTimes;

    let directory = tempfile::tempdir().unwrap();
    let inputs = directory.path().join("inputs");
    fs::create_dir(&inputs).unwrap();
    let data = inputs.join("report.txt");
    fs::write(&data, b"first").unwrap();
    let modified = fs::metadata(&data).unwrap().modified().unwrap();
    let db_path = directory.path().join("index.db");
    let db = Database::open(&db_path).unwrap();
    let settings = AppSettings::default();
    let roots = [inputs.to_string_lossy().into_owned()];
    let path = data.to_string_lossy();
    scan_folders(&db, &roots, &settings, |_| {}).unwrap();
    let before = db.get_file_by_path(&path).unwrap().unwrap();
    scan_folders(&db, &roots, &settings, |_| {}).unwrap();
    let checksums: u64 = rusqlite::Connection::open(db_path)
        .unwrap()
        .query_row("SELECT count(*) FROM file_checksums", [], |row| row.get(0))
        .unwrap();
    assert_eq!(checksums, 1, "unchanged files should reuse the checksum");

    let replacement = inputs.join("replacement.tmp");
    fs::write(&replacement, b"other").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_times(FileTimes::new().set_modified(modified))
        .unwrap();
    fs::remove_file(&data).unwrap();
    fs::rename(&replacement, &data).unwrap();
    scan_folders(&db, &roots, &settings, |_| {}).unwrap();
    let after = db.get_file_by_path(&path).unwrap().unwrap();
    assert_eq!(before.id, after.id);
    assert_ne!(before.sha256, after.sha256);
    assert_eq!(after.sha256.unwrap(), compute_sha256(&data).unwrap());

    fs::remove_file(data).unwrap();
    scan_folders(&db, &roots, &settings, |_| {}).unwrap();
    assert!(db.list_files(100, None).unwrap().is_empty());
}

#[test]
fn scanner_can_cancel_without_marking_existing_index_entries_missing() {
    use cloudora_lib::scanner::{scan_folders, scan_with_control, ScanControl};

    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("test.txt"), b"test").unwrap();
    let roots = [directory.path().to_string_lossy().into_owned()];
    let db = Database::open_in_memory().unwrap();
    let settings = AppSettings::default();
    scan_folders(&db, &roots, &settings, |_| {}).unwrap();
    let control = ScanControl::default();
    let result = scan_with_control(&db, &roots, &settings, &control, |progress| {
        if progress.status == "running" {
            control.command("cancel").unwrap();
        }
    })
    .unwrap();
    assert_eq!(result.status, "cancelled");
    assert_eq!(result.files_scanned, 0);
    assert_eq!(db.list_files(100, None).unwrap().len(), 1);
}

#[test]
fn ten_profiles_keep_their_settings_and_indexes_separate() {
    use cloudora_lib::commands::open_profile_context;

    let directory = tempfile::tempdir().unwrap();
    for index in 0..10 {
        let profile =
            open_profile_context(directory.path(), &format!("test-user-{index}")).unwrap();
        let mut settings = profile.db.get_settings().unwrap();
        settings.drive_root_folder = format!("Cloudora fixture {index}");
        profile.db.save_settings(&settings).unwrap();
    }

    for index in 0..10 {
        let profile =
            open_profile_context(directory.path(), &format!("test-user-{index}")).unwrap();
        assert_eq!(
            profile.db.get_settings().unwrap().drive_root_folder,
            format!("Cloudora fixture {index}")
        );
        assert!(profile.db.list_files(100, None).unwrap().is_empty());
        assert!(profile.drive.load_tokens().unwrap().is_none());
    }
    assert!(open_profile_context(directory.path(), "../test-user-0").is_err());
}

#[test]
fn identifies_supported_file_signatures() {
    use cloudora_lib::intelligence::detect_mime_from_header;

    let directory = tempfile::tempdir().unwrap();
    let samples: &[(&str, &[u8], &str)] = &[
        ("pdf", b"%PDF-1.7", "application/pdf"),
        (
            "docx",
            b"PK\x03\x04",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        (
            "xlsx",
            b"PK\x03\x04",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        (
            "pptx",
            b"PK\x03\x04",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        ("jpg", b"\xff\xd8\xff", "image/jpeg"),
        ("png", b"\x89PNG\r\n\x1a\n", "image/png"),
        ("webp", b"RIFF\0\0\0\0WEBP", "image/webp"),
        ("mp3", b"ID3", "audio/mpeg"),
        ("wav", b"RIFF\0\0\0\0WAVE", "audio/wav"),
        ("mp4", b"\0\0\0 ftypisom", "video/mp4"),
        ("mkv", b"\x1a\x45\xdf\xa3", "video/x-matroska"),
        ("zip", b"PK\x05\x06", "application/zip"),
        ("7z", b"7z\xbc\xaf\x27\x1c", "application/x-7z-compressed"),
        ("txt", b"plain text", "text/plain"),
        ("csv", b"name,age\nAlice,42", "text/csv"),
        ("json", b"{\"name\":\"Alice\"}", "application/json"),
    ];
    for (extension, signature, expected) in samples {
        let file = directory.path().join(format!("sample.{extension}"));
        fs::write(&file, signature).unwrap();
        assert_eq!(
            detect_mime_from_header(&file, extension),
            *expected,
            "{extension}"
        );
    }
}

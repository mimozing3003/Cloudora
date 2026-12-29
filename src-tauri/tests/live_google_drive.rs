use cloudora_lib::{
    db::Database,
    drive::DriveClient,
    models::AppSettings,
    pipeline::{archive_file_transactional, restore_archive_file},
    scanner::{compute_sha256, scan_folders},
};
use std::{fs, path::PathBuf};

#[tokio::test]
#[ignore = "Requires consent and uploads the disposable Cloudora Drive fixture"]
async fn live_google_drive_upload_and_restore() {
    let fixture =
        PathBuf::from(std::env::var_os("CLOUDORA_LIVE_FIXTURE").expect("fixture directory"));
    let signed_in_profile = PathBuf::from(
        std::env::var_os("CLOUDORA_LIVE_PROFILE").expect("signed-in Cloudora profile"),
    );
    let source_dir = fixture.join("source");
    let source = source_dir.join("cloudora-live-check.txt");
    let destination = fixture.join("restored");
    let restored = destination.join("cloudora-live-check.txt");
    assert!(source.is_file() && destination.is_dir() && !restored.exists());
    assert_eq!(
        fs::read_dir(&source_dir).unwrap().count(),
        1,
        "fixture must contain only the disposable file"
    );
    let expected = compute_sha256(&source).unwrap();

    let sandbox = tempfile::tempdir().unwrap();
    let vault = sandbox.path().join("vault");
    fs::create_dir(&vault).unwrap();
    fs::copy(
        signed_in_profile.join("vault").join("tokens.dpapi"),
        vault.join("tokens.dpapi"),
    )
    .unwrap();
    let drive = DriveClient::new(sandbox.path());
    assert!(drive.get_status("", "").await.unwrap().connected);
    let db = Database::open_in_memory().unwrap();
    let settings = AppSettings {
        dry_run_mode: false,
        ..AppSettings::default()
    };
    db.save_settings(&settings).unwrap();
    let progress = scan_folders(
        &db,
        &[source_dir.to_string_lossy().into_owned()],
        &settings,
        |_| {},
    )
    .unwrap();
    assert_eq!(progress.files_scanned, 1);
    let file = db.list_files(2, None).unwrap().pop().unwrap();
    let record = archive_file_transactional(&db, &drive, sandbox.path(), &settings, &file.id)
        .await
        .expect("upload and independently verify the Drive file");
    assert!(!record.dry_run);
    assert_eq!(record.sha256, expected);
    let recovery = fixture.join("verification-manifest.json");
    fs::write(recovery, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
    println!("Google Drive upload and independent checksum verification passed.");

    restore_archive_file(
        &db,
        &drive,
        sandbox.path(),
        &settings,
        &record.id,
        Some(&destination.to_string_lossy()),
        false,
    )
    .await
    .expect("restore the verified copy");
    assert_eq!(compute_sha256(&source).unwrap(), expected);
    assert_eq!(compute_sha256(&restored).unwrap(), expected);
    println!("Original and restored SHA-256: {expected}");
}

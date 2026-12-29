use cloudora_lib::{
    db::Database,
    models::AppSettings,
    scanner::{compute_sha256, get_storage_overview, scan_folders},
};
use std::{fs, io::Write, time::Instant};

#[test]
#[ignore = "Opt-in Windows scan and SQLite performance measurement"]
fn scanner_performance() {
    let profile = tempfile::tempdir().unwrap();
    let settings = AppSettings::default();
    for count in [100, 1_000, 10_000] {
        let directory = profile.path().join(format!("files-{count}"));
        fs::create_dir(&directory).unwrap();
        for number in 0..count {
            fs::write(
                directory.join(format!("{number}.txt")),
                format!("file {}\n", number / 2),
            )
            .unwrap();
        }
        let db = Database::open(&profile.path().join(format!("{count}.db"))).unwrap();
        let folders = [directory.to_string_lossy().to_string()];
        let started = Instant::now();
        let first = scan_folders(&db, &folders, &settings, |_| {}).unwrap();
        let first_elapsed = started.elapsed();
        let started = Instant::now();
        let second = scan_folders(&db, &folders, &settings, |_| {}).unwrap();
        let second_elapsed = started.elapsed();
        let started = Instant::now();
        let overview = get_storage_overview(&db, &settings).unwrap();
        let overview_elapsed = started.elapsed();

        assert_eq!(first.files_scanned, count);
        assert_eq!(second.files_scanned, count);
        assert_eq!(overview.duplicate_count, count / 2);
        println!(
            "{count} files | initial {:.2} ms | repeat {:.2} ms | overview {:.2} ms",
            first_elapsed.as_secs_f64() * 1000.0,
            second_elapsed.as_secs_f64() * 1000.0,
            overview_elapsed.as_secs_f64() * 1000.0,
        );
    }

    let path = profile.path().join("64MiB.bin");
    let mut file = fs::File::create(&path).unwrap();
    let chunk = vec![0xa5; 1024 * 1024];
    for _ in 0..64 {
        file.write_all(&chunk).unwrap();
    }
    drop(file);
    let started = Instant::now();
    assert_eq!(compute_sha256(&path).unwrap().len(), 64);
    println!(
        "64 MiB SHA-256 | {:.2} MiB/s",
        64.0 / started.elapsed().as_secs_f64()
    );
}

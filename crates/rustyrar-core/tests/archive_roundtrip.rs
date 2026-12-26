use rustyrar_core::{
    ArchiveFormat, CancelToken, CompressionLevel, CreateOptions, ExtractOptions, ExtractTarget,
    PreviewContent, ProgressTracker, RustyRarError, VolumeKind, archive_folder_stem,
    create_archive, extract_archive, list_archive, preview_entry, resolve_volume_set, test_archive,
};
use std::fs;
use std::io::Write;
use tempfile::TempDir;

fn seed_sample_tree(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let sub = root.join("project").join("src");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("main.rs"), "fn main() {\n    println!(\"hello rustyrar\");\n}\n").unwrap();
    fs::write(
        root.join("project").join("config.json"),
        "{\"name\":\"rustyrar\",\"threads\":4}\n",
    )
    .unwrap();
    // Create a compressible ~128 KB payload
    let large = "RustyRAR multi-threaded compression benchmark line.\n".repeat(2500);
    fs::write(root.join("project").join("log.txt"), large).unwrap();
    vec![root.join("project")]
}

#[test]
fn zip_roundtrip_and_preview() {
    let tmp = TempDir::new().unwrap();
    let inputs = seed_sample_tree(tmp.path());
    let archive_path = tmp.path().join("bundle.zip");

    let tracker = ProgressTracker::noop("create");
    let cancel = CancelToken::new();
    let summary = create_archive(
        &CreateOptions {
            inputs,
            output_path: archive_path.clone(),
            format: ArchiveFormat::Zip,
            level: CompressionLevel::Normal,
            password: None,
            threads: 4,
            volume_size: None,
        },
        &tracker,
        &cancel,
    )
    .unwrap();
    assert_eq!(summary.files_processed, 3);

    let listing = list_archive(&archive_path, None).unwrap();
    assert_eq!(listing.format, ArchiveFormat::Zip);
    assert_eq!(listing.entry_count, 3);

    let preview = preview_entry(&archive_path, "project/src/main.rs", None).unwrap();
    match preview {
        PreviewContent::Text { text, language, .. } => {
            assert_eq!(language, "rust");
            assert!(text.contains("hello rustyrar"));
        }
        other => panic!("expected text preview, got {other:?}"),
    }

    let out_dir = tmp.path().join("extracted");
    let ex_summary = extract_archive(
        &ExtractOptions {
            archive_path: archive_path.clone(),
            target: ExtractTarget::Custom(out_dir.clone()),
            password: None,
            selected_entries: vec![],
            overwrite: true,
        },
        4,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert_eq!(ex_summary.files_processed, 3);
    assert!(out_dir.join("project/src/main.rs").exists());

    let test_res = test_archive(&archive_path, None, &ProgressTracker::noop("test"), &cancel).unwrap();
    assert!(test_res.ok);
    assert_eq!(test_res.files_tested, 3);
}

#[test]
fn zip_aes256_password_protection() {
    let tmp = TempDir::new().unwrap();
    let inputs = seed_sample_tree(tmp.path());
    let archive_path = tmp.path().join("secret.zip");
    let cancel = CancelToken::new();

    create_archive(
        &CreateOptions {
            inputs,
            output_path: archive_path.clone(),
            format: ArchiveFormat::Zip,
            level: CompressionLevel::Fast,
            password: Some("hunter2-aes256".to_owned()),
            threads: 2,
            volume_size: None,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();

    let out_bad = tmp.path().join("bad");
    let err = extract_archive(
        &ExtractOptions {
            archive_path: archive_path.clone(),
            target: ExtractTarget::Custom(out_bad),
            password: Some("wrong-pw".to_owned()),
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        RustyRarError::InvalidPassword | RustyRarError::PasswordRequired
    ));

    let out_ok = tmp.path().join("ok");
    let ok = extract_archive(
        &ExtractOptions {
            archive_path,
            target: ExtractTarget::Custom(out_ok.clone()),
            password: Some("hunter2-aes256".to_owned()),
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert_eq!(ok.files_processed, 3);
    assert!(out_ok.join("project/config.json").exists());
}

#[test]
fn sevenz_encrypted_and_targz_and_zst_roundtrips() {
    let tmp = TempDir::new().unwrap();
    let inputs = seed_sample_tree(tmp.path());
    let cancel = CancelToken::new();

    // 7z with AES-256
    let sz_path = tmp.path().join("pack.7z");
    create_archive(
        &CreateOptions {
            inputs: inputs.clone(),
            output_path: sz_path.clone(),
            format: ArchiveFormat::SevenZ,
            level: CompressionLevel::Normal,
            password: Some("7z-secret".to_owned()),
            threads: 0,
            volume_size: None,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();

    let sz_out = tmp.path().join("sz_out");
    extract_archive(
        &ExtractOptions {
            archive_path: sz_path,
            target: ExtractTarget::Custom(sz_out.clone()),
            password: Some("7z-secret".to_owned()),
            selected_entries: vec![],
            overwrite: true,
        },
        0,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert!(sz_out.join("project/src/main.rs").exists());

    // .tar.gz
    let tgz_path = tmp.path().join("pack.tar.gz");
    create_archive(
        &CreateOptions {
            inputs,
            output_path: tgz_path.clone(),
            format: ArchiveFormat::TarGz,
            level: CompressionLevel::Maximum,
            password: None,
            threads: 0,
            volume_size: None,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();
    let tgz_out = tmp.path().join("tgz_out");
    extract_archive(
        &ExtractOptions {
            archive_path: tgz_path,
            target: ExtractTarget::Custom(tgz_out.clone()),
            password: None,
            selected_entries: vec![],
            overwrite: true,
        },
        0,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert!(tgz_out.join("project/log.txt").exists());

    // Single-file .zst
    let single_src = tmp.path().join("single.txt");
    fs::write(&single_src, "zstd frame content".repeat(200)).unwrap();
    let zst_path = tmp.path().join("single.txt.zst");
    create_archive(
        &CreateOptions {
            inputs: vec![single_src],
            output_path: zst_path.clone(),
            format: ArchiveFormat::Zst,
            level: CompressionLevel::Fast,
            password: None,
            threads: 2,
            volume_size: None,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();
    let zst_out = tmp.path().join("zst_out");
    extract_archive(
        &ExtractOptions {
            archive_path: zst_path,
            target: ExtractTarget::Custom(zst_out.clone()),
            password: None,
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert!(zst_out.join("single.txt").exists());
}

#[test]
fn blocks_zip_slip_malicious_archive() {
    let tmp = TempDir::new().unwrap();
    let evil_zip = tmp.path().join("evil.zip");
    {
        let file = fs::File::create(&evil_zip).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        zw.start_file("../escaped.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"pwned").unwrap();
        zw.finish().unwrap();
    }

    let dest = tmp.path().join("sandbox");
    let cancel = CancelToken::new();
    let res = extract_archive(
        &ExtractOptions {
            archive_path: evil_zip,
            target: ExtractTarget::Custom(dest),
            password: None,
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    );

    assert!(matches!(res, Err(RustyRarError::UnsafePath { .. })));
    assert!(!tmp.path().join("escaped.txt").exists());
}

#[test]
fn cooperative_cancel_aborts_cleanly() {
    let tmp = TempDir::new().unwrap();
    let inputs = seed_sample_tree(tmp.path());
    let archive_path = tmp.path().join("cancel.zip");
    let cancel = CancelToken::new();
    cancel.cancel();

    let res = create_archive(
        &CreateOptions {
            inputs,
            output_path: archive_path,
            format: ArchiveFormat::Zip,
            level: CompressionLevel::Normal,
            password: None,
            threads: 2,
            volume_size: None,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    );
    assert!(matches!(res, Err(RustyRarError::Cancelled)));
}

#[test]
fn cancel_while_running_is_reported_as_cancelled() {
    let tmp = TempDir::new().unwrap();
    let input = tmp.path().join("data.bin");
    fs::write(&input, vec![7u8; 256 * 1024]).unwrap();

    for format in [
        ArchiveFormat::Zip,
        ArchiveFormat::SevenZ,
        ArchiveFormat::Tar,
        ArchiveFormat::TarGz,
        ArchiveFormat::TarZst,
        ArchiveFormat::Gz,
        ArchiveFormat::Zst,
    ] {
        let cancel = CancelToken::new();
        let trigger = cancel.clone();
        // Cancels once the only file has been started, so nothing but its reader can notice.
        let tracker = ProgressTracker::new("create", 0, 0, move |ev| {
            if !ev.current_file.is_empty() {
                trigger.cancel();
            }
        });
        // Progress is reported at most every 60 ms, counted from the creation of the tracker.
        std::thread::sleep(std::time::Duration::from_millis(80));
        let res = create_archive(
            &CreateOptions {
                inputs: vec![input.clone()],
                output_path: tmp.path().join(format!("out.{}", format.extension())),
                format,
                level: CompressionLevel::Normal,
                password: None,
                threads: 2,
                volume_size: None,
            },
            &tracker,
            &cancel,
        );
        assert!(matches!(res, Err(RustyRarError::Cancelled)), "{format:?}: {res:?}");
    }
}

#[test]
fn pause_resume_and_eta_snapshot_work() {
    let cancel = CancelToken::new();
    let tracker = ProgressTracker::new("extract", 2, 1024 * 1024 * 10, |_| {});
    tracker.inc_bytes(1024 * 1024 * 2);
    let snap_active = tracker.snapshot();
    assert!(!snap_active.paused);

    cancel.pause();
    tracker.set_paused(true);
    assert!(cancel.is_paused());
    assert!(tracker.snapshot().paused);

    let c2 = cancel.clone();
    let h = std::thread::spawn(move || c2.wait_if_paused());
    std::thread::sleep(std::time::Duration::from_millis(60));
    cancel.resume();
    tracker.set_paused(false);
    assert!(h.join().unwrap().is_ok());
    assert!(!tracker.snapshot().paused);
}

#[test]
fn multivolume_zip_7z_and_tarzst_roundtrips() {
    let tmp = TempDir::new().unwrap();
    // Build a less-compressible payload (~96 KB deterministic pseudo-random bytes) so compressed
    // archives span at least 4 volumes at 16 KB per volume.
    let src_dir = tmp.path().join("dataset");
    fs::create_dir_all(src_dir.join("nested")).unwrap();
    let mut blob = Vec::with_capacity(96 * 1024);
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    for _ in 0..(96 * 1024) {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        blob.push((state >> 33) as u8);
    }
    fs::write(src_dir.join("payload.bin"), &blob).unwrap();
    fs::write(src_dir.join("nested/readme.txt"), "Hello from split archive!\n").unwrap();
    let inputs = vec![src_dir];
    let cancel = CancelToken::new();

    // 1. Encrypted multi-volume .zip (.zip.001, .zip.002, ...)
    let zip_base = tmp.path().join("bundle.zip");
    let zip_sum = create_archive(
        &CreateOptions {
            inputs: inputs.clone(),
            output_path: zip_base,
            format: ArchiveFormat::Zip,
            level: CompressionLevel::Normal,
            password: Some("split-zip-pw".to_owned()),
            threads: 2,
            volume_size: Some(16 * 1024),
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();
    assert!(zip_sum.volume_count >= 4, "expected >=4 volumes, got {}", zip_sum.volume_count);
    assert!(zip_sum.output_path.ends_with("bundle.zip.001"));
    let zip_part2 = tmp.path().join("bundle.zip.002");
    assert!(zip_part2.is_file());

    // Listing, previewing, testing, and ToFolder extraction starting from middle part (.002)!
    let zip_list = list_archive(&zip_part2, Some("split-zip-pw")).unwrap();
    assert_eq!(zip_list.volume_count, zip_sum.volume_count);
    assert_eq!(zip_list.entry_count, 2);

    let prev = preview_entry(&zip_part2, "dataset/nested/readme.txt", Some("split-zip-pw")).unwrap();
    assert!(matches!(prev, PreviewContent::Text { text, .. } if text.contains("split archive")));

    let test_ok = test_archive(
        &zip_part2,
        Some("split-zip-pw"),
        &ProgressTracker::noop("test"),
        &cancel,
    )
    .unwrap();
    assert!(test_ok.ok);
    assert_eq!(test_ok.files_tested, 2);

    extract_archive(
        &ExtractOptions {
            archive_path: zip_part2,
            target: ExtractTarget::ToFolder,
            password: Some("split-zip-pw".to_owned()),
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert_eq!(
        fs::read(tmp.path().join("bundle/dataset/payload.bin")).unwrap(),
        blob
    );

    // 2. Encrypted multi-volume .7z (.7z.001, .7z.002, ...) — verifies backward seek to byte 0!
    let sz_base = tmp.path().join("pack.7z");
    let sz_sum = create_archive(
        &CreateOptions {
            inputs: inputs.clone(),
            output_path: sz_base,
            format: ArchiveFormat::SevenZ,
            level: CompressionLevel::Fast,
            password: Some("split-7z-pw".to_owned()),
            threads: 0,
            volume_size: Some(16 * 1024),
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();
    assert!(sz_sum.volume_count >= 4);
    assert!(sz_sum.output_path.ends_with("pack.7z.001"));
    let sz_part3 = tmp.path().join("pack.7z.003");
    assert!(sz_part3.is_file());

    let sz_list = list_archive(&sz_part3, Some("split-7z-pw")).unwrap();
    assert_eq!(sz_list.volume_count, sz_sum.volume_count);
    let sz_out = tmp.path().join("sz_extracted");
    extract_archive(
        &ExtractOptions {
            archive_path: sz_part3,
            target: ExtractTarget::Custom(sz_out.clone()),
            password: Some("split-7z-pw".to_owned()),
            selected_entries: vec![],
            overwrite: true,
        },
        0,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert_eq!(fs::read(sz_out.join("dataset/payload.bin")).unwrap(), blob);

    // 3. Multi-volume .tar.zst (.tar.zst.001, .tar.zst.002, ...)
    let tzst_base = tmp.path().join("backup.tar.zst");
    let tzst_sum = create_archive(
        &CreateOptions {
            inputs,
            output_path: tzst_base,
            format: ArchiveFormat::TarZst,
            level: CompressionLevel::Fast,
            password: None,
            threads: 2,
            volume_size: Some(16 * 1024),
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();
    assert!(tzst_sum.volume_count >= 4);
    let tzst_out = tmp.path().join("tzst_extracted");
    extract_archive(
        &ExtractOptions {
            archive_path: tmp.path().join("backup.tar.zst.002"),
            target: ExtractTarget::Custom(tzst_out.clone()),
            password: None,
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert_eq!(fs::read(tzst_out.join("dataset/payload.bin")).unwrap(), blob);
}

#[test]
fn multivolume_rar_resolution_missing_parts_and_folder_stems() {
    let tmp = TempDir::new().unwrap();

    assert_eq!(archive_folder_stem(std::path::Path::new("backup.7z.001")), "backup");
    assert_eq!(archive_folder_stem(std::path::Path::new("bundle.zip.003")), "bundle");
    assert_eq!(archive_folder_stem(std::path::Path::new("data.tar.gz.001")), "data");
    assert_eq!(archive_folder_stem(std::path::Path::new("movie.part1.rar")), "movie");
    assert_eq!(archive_folder_stem(std::path::Path::new("movie.part02.rar")), "movie");
    assert_eq!(archive_folder_stem(std::path::Path::new("legacy.r00")), "legacy");

    // Simulate a 3-part `.part1.rar`..`.part3.rar` set on disk and resolve via `.part2.rar`.
    fs::write(tmp.path().join("film.part1.rar"), vec![1u8; 100]).unwrap();
    fs::write(tmp.path().join("film.part2.rar"), vec![2u8; 100]).unwrap();
    fs::write(tmp.path().join("film.part3.rar"), vec![3u8; 50]).unwrap();
    let set = resolve_volume_set(&tmp.path().join("film.part2.rar")).unwrap();
    assert_eq!(set.kind, VolumeKind::RarMultipart);
    assert_eq!(set.volume_count(), 3);
    assert_eq!(set.total_size, 250);
    assert!(set.first_volume.ends_with("film.part1.rar"));

    // Deleting part2 while part3 exists must report the missing intermediate volume.
    fs::remove_file(tmp.path().join("film.part2.rar")).unwrap();
    let err = resolve_volume_set(&tmp.path().join("film.part1.rar")).unwrap_err();
    assert!(err.to_string().contains("film.part2.rar"));
/// Bytes that do not compress on their own, the same on every run.
fn incompressible_bytes(len: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(len);
    out
}

#[test]
fn sevenz_compression_level_is_applied() {
    let tmp = TempDir::new().unwrap();
    let cancel = CancelToken::new();

    // The second half repeats the first one 1.125 MiB later. The 1 MiB dictionary of `Fast` cannot
    // reach that far back, the larger dictionary of `Maximum` can.
    let half = incompressible_bytes(1152 * 1024);
    let data = [half.as_slice(), half.as_slice()].concat();
    let src = tmp.path().join("repeat.bin");
    fs::write(&src, &data).unwrap();

    let pack = |level: CompressionLevel, name: &str| -> u64 {
        let archive_path = tmp.path().join(format!("{name}.7z"));
        create_archive(
            &CreateOptions {
                inputs: vec![src.clone()],
                output_path: archive_path.clone(),
                format: ArchiveFormat::SevenZ,
                level,
                password: None,
                threads: 0,
            },
            &ProgressTracker::noop("create"),
            &cancel,
        )
        .unwrap();

        let out_dir = tmp.path().join(format!("{name}_out"));
        extract_archive(
            &ExtractOptions {
                archive_path: archive_path.clone(),
                target: ExtractTarget::Custom(out_dir.clone()),
                password: None,
                selected_entries: vec![],
                overwrite: true,
            },
            0,
            &ProgressTracker::noop("extract"),
            &cancel,
        )
        .unwrap();
        assert!(
            fs::read(out_dir.join("repeat.bin")).unwrap() == data,
            "{name} archive did not extract to the same bytes"
        );
        fs::metadata(&archive_path).unwrap().len()
    };

    // `Store` has no size to check, it only has to write an archive that extracts again.
    pack(CompressionLevel::Store, "store");
    let fast = pack(CompressionLevel::Fast, "fast");
    let normal = pack(CompressionLevel::Normal, "normal");
    let maximum = pack(CompressionLevel::Maximum, "maximum");

    let len = data.len() as u64;
    assert!(fast > len * 9 / 10, "fast looked back too far: {fast}");
    assert!(normal < len * 6 / 10, "normal missed the repeat: {normal}");
    assert!(
        maximum < len * 6 / 10,
        "maximum missed the repeat: {maximum}"
    );
}

#[test]
fn sevenz_level_maps_to_lzma2_preset() {
    assert_eq!(CompressionLevel::Store.sevenz_level(), 0);
    assert_eq!(CompressionLevel::Fast.sevenz_level(), 1);
    assert_eq!(CompressionLevel::Normal.sevenz_level(), 5);
    assert_eq!(CompressionLevel::Maximum.sevenz_level(), 9);

}

use sevenz_rust::lzma::LZMA2Options;
use sevenz_rust::{
    AesEncoderOptions, Password, SevenZArchiveEntry, SevenZMethodConfiguration, SevenZReader,
    SevenZWriter,
};
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;

use crate::formats::{
    build_listing_from_volumes, collect_input_items, make_entry, matches_selection,
};
use crate::model::{
    ArchiveFormat, ArchiveListing, CompressionLevel, OperationSummary, PreviewContent, TestSummary,
};
use crate::preview::{build_preview, max_preview_bytes_for_entry};
use crate::progress::{CancelToken, ProgressTracker, TrackedReader, TrackedWriter};
use crate::security::{normalize_archive_entry_path, sanitize_extract_path};
use crate::volume::{ArchiveSink, MultiVolumeReader, resolve_volume_set};
use crate::RustyRarError;

pub fn list_7z(path: &Path, password: Option<&str>) -> Result<ArchiveListing, RustyRarError> {
    let vol_set = resolve_volume_set(path)?;
    let pw = password.map(Password::from).unwrap_or_else(Password::empty);
    let mv = MultiVolumeReader::open(&vol_set)?;
    let reader = SevenZReader::new(mv, vol_set.total_size, pw)
        .map_err(|e| map_7z_error(e, password.is_some()))?;
    let archive_encrypted = reader.archive().folders.iter().any(|fold| {
        fold.coders
            .iter()
            .any(|c| c.decompression_method_id() == [0x06, 0xf1, 0x07, 0x01])
    });
    let mut entries = Vec::with_capacity(reader.archive().files.len());

    for f in &reader.archive().files {
        if f.name().is_empty() {
            continue;
        }
        if let Ok(norm) = normalize_archive_entry_path(f.name()) {
            if norm.is_empty() {
                continue;
            }
            let modified = if f.has_last_modified_date {
                Some(format!("{:?}", f.last_modified_date))
            } else {
                None
            };
            entries.push(make_entry(
                &norm,
                f.is_directory(),
                f.size,
                None,
                modified,
                archive_encrypted && !f.is_directory(),
                Some("7z/LZMA2".to_owned()),
                if f.has_crc { Some(f.crc as u32) } else { None },
            )?);
        }
    }

    build_listing_from_volumes(&vol_set, ArchiveFormat::SevenZ, entries)
}

pub fn create_7z(
    inputs: &[std::path::PathBuf],
    output_path: &Path,
    level: CompressionLevel,
    password: Option<&str>,
    volume_size: Option<u64>,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, RustyRarError> {
    cancel.check()?;

    let (items, total_bytes) = collect_input_items(inputs)?;
    let file_count = items.iter().filter(|i| !i.is_dir).count() as u64;
    tracker.set_totals(file_count, total_bytes);

    let sink = ArchiveSink::create(output_path, volume_size)?;
    let mut writer = SevenZWriter::new(sink).map_err(|e| map_7z_error(e, false))?;
    // sevenz-rust can read the COPY method but not write it, so `Store` uses the lowest LZMA2
    // preset instead of failing.
    let base_method: SevenZMethodConfiguration =
        LZMA2Options::with_preset(level.sevenz_level()).into();

    if let Some(pw) = password {
        writer.set_content_methods(vec![
            AesEncoderOptions::new(Password::from(pw)).into(),
            base_method,
        ]);
    } else {
        writer.set_content_methods(vec![base_method]);
    }

    for item in items {
        cancel.check()?;
        tracker.set_current_file(&item.archive_path);
        let entry = SevenZArchiveEntry::from_path(&item.disk_path, item.archive_path.clone());
        if item.is_dir {
            writer
                .push_archive_entry::<File>(entry, None)
                .map_err(|e| map_7z_error(e, false))?;
        } else {
            let f = TrackedReader::new(File::open(&item.disk_path)?, tracker, cancel);
            writer
                .push_archive_entry(entry, Some(f))
                .map_err(|e| map_7z_error(e, false))?;
            tracker.inc_files(1);
        }
    }

    let sink = writer.finish()?;
    let (final_path, volume_count) = sink.commit()?;
    tracker.finish();
    let snap = tracker.snapshot();
    Ok(OperationSummary {
        output_path: final_path,
        format: ArchiveFormat::SevenZ,
        files_processed: snap.files_done,
        bytes_processed: snap.bytes_done,
        elapsed_ms: snap.elapsed_ms,
        average_speed_mb_s: snap.speed_mb_s,
        volume_count,
    })
}

pub fn extract_7z(
    archive_path: &Path,
    dest_dir: &Path,
    password: Option<&str>,
    selected: &[String],
    overwrite: bool,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<OperationSummary, RustyRarError> {
    cancel.check()?;
    let vol_set = resolve_volume_set(archive_path)?;
    fs::create_dir_all(dest_dir)?;

    let pw = password.map(Password::from).unwrap_or_else(Password::empty);
    let mv = MultiVolumeReader::open(&vol_set)?;
    let mut reader = SevenZReader::new(mv, vol_set.total_size, pw)
        .map_err(|e| map_7z_error(e, password.is_some()))?;

    let total_files = reader
        .archive()
        .files
        .iter()
        .filter(|f| !f.is_directory())
        .count() as u64;
    let total_bytes: u64 = reader.archive().files.iter().map(|f| f.size).sum();
    tracker.set_totals(total_files, total_bytes);

    let dest_owned = dest_dir.to_path_buf();
    let selected_owned = selected.to_vec();

    reader
        .for_each_entries(|entry, r| {
            if cancel.is_cancelled() {
                return Err(sevenz_rust::Error::other("operation cancelled"));
            }
            let raw_name = entry.name().to_owned();
            let norm = normalize_archive_entry_path(&raw_name)
                .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
            if norm.is_empty() || !matches_selection(&norm, &selected_owned) {
                if !entry.is_directory() {
                    io::copy(r, &mut io::sink())?;
                }
                return Ok(true);
            }

            let target = sanitize_extract_path(&dest_owned, &raw_name)
                .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
            tracker.set_current_file(&norm);

            if entry.is_directory() {
                fs::create_dir_all(&target)?;
                return Ok(true);
            }

            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            if target.exists() && !overwrite {
                return Err(sevenz_rust::Error::other(format!(
                    "target exists: {}",
                    target.display()
                )));
            }

            let mut writer =
                TrackedWriter::new(BufWriter::new(File::create(&target)?), tracker, cancel);
            io::copy(r, &mut writer)?;
            writer.flush()?;
            tracker.inc_files(1);
            Ok(true)
        })
        .map_err(|e| {
            if cancel.is_cancelled() {
                RustyRarError::Cancelled
            } else {
                map_7z_error(e, password.is_some())
            }
        })?;

    tracker.finish();
    let snap = tracker.snapshot();
    Ok(OperationSummary {
        output_path: dest_dir.to_path_buf(),
        format: ArchiveFormat::SevenZ,
        files_processed: snap.files_done,
        bytes_processed: snap.bytes_done,
        elapsed_ms: snap.elapsed_ms,
        average_speed_mb_s: snap.speed_mb_s,
        volume_count: vol_set.volume_count(),
    })
}

pub fn test_7z(
    archive_path: &Path,
    password: Option<&str>,
    tracker: &ProgressTracker,
    cancel: &CancelToken,
) -> Result<TestSummary, RustyRarError> {
    cancel.check()?;
    let vol_set = resolve_volume_set(archive_path)?;
    let pw = password.map(Password::from).unwrap_or_else(Password::empty);
    let mv = MultiVolumeReader::open(&vol_set)?;
    let mut reader = SevenZReader::new(mv, vol_set.total_size, pw)
        .map_err(|e| map_7z_error(e, password.is_some()))?;
    let mut tested = 0u64;
    let mut bytes = 0u64;

    reader
        .for_each_entries(|entry, r| {
            if cancel.is_cancelled() {
                return Err(sevenz_rust::Error::other("operation cancelled"));
            }
            let _ = normalize_archive_entry_path(entry.name())
                .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
            tracker.set_current_file(entry.name());
            if !entry.is_directory() {
                let mut sink = TrackedWriter::new(io::sink(), tracker, cancel);
                bytes = bytes.saturating_add(io::copy(r, &mut sink)?);
                tested += 1;
                tracker.inc_files(1);
            }
            Ok(true)
        })
        .map_err(|e| {
            if cancel.is_cancelled() {
                RustyRarError::Cancelled
            } else {
                map_7z_error(e, password.is_some())
            }
        })?;

    tracker.finish();
    Ok(TestSummary {
        archive_path: vol_set.first_volume,
        format: ArchiveFormat::SevenZ,
        files_tested: tested,
        bytes_verified: bytes,
        elapsed_ms: tracker.elapsed().as_millis() as u64,
        ok: true,
    })
}

pub fn preview_7z(
    archive_path: &Path,
    entry_path: &str,
    password: Option<&str>,
) -> Result<PreviewContent, RustyRarError> {
    let target_norm = normalize_archive_entry_path(entry_path)?;
    let max_bytes = max_preview_bytes_for_entry(&target_norm);
    let vol_set = resolve_volume_set(archive_path)?;
    let pw = password.map(Password::from).unwrap_or_else(Password::empty);
    let mv = MultiVolumeReader::open(&vol_set)?;
    let mut reader = SevenZReader::new(mv, vol_set.total_size, pw)
        .map_err(|e| map_7z_error(e, password.is_some()))?;
    let mut found: Option<PreviewContent> = None;

    reader
        .for_each_entries(|entry, r| {
            if let Ok(norm) = normalize_archive_entry_path(entry.name()) {
                if norm == target_norm && !entry.is_directory() {
                    let mut buf = Vec::new();
                    r.take((max_bytes + 1) as u64).read_to_end(&mut buf)?;
                    found = Some(build_preview(&norm, &buf, entry.size));
                    return Ok(false);
                }
            }
            if !entry.is_directory() {
                io::copy(r, &mut io::sink())?;
            }
            Ok(true)
        })
        .map_err(|e| map_7z_error(e, password.is_some()))?;

    found.ok_or_else(|| RustyRarError::EntryNotFound(entry_path.to_owned()))
}

fn map_7z_error(err: sevenz_rust::Error, has_password: bool) -> RustyRarError {
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("password") || lower.contains("maybe bad password") {
        if has_password {
            RustyRarError::InvalidPassword
        } else {
            RustyRarError::PasswordRequired
        }
    } else if lower.contains("unsafe") || lower.contains("traversal") {
        RustyRarError::UnsafePath {
            entry: String::new(),
            reason: msg,
        }
    } else {
        RustyRarError::SevenZ(msg)
    }
}

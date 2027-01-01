//! Near-duplicate search: two agreeing signals, sets built around one keeper.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use dataman_analyze::{
    FileKindGuess, HashedFile, KEEP_IN_MEMORY_BYTES, MatchLimits, MemoryBudget, classify_mime,
    find_pairs, hash_typed, pair_matches, preview_pair,
};
use dataman_model::{EntryKind, Sensitivity, TypeHashStatus};
use dataman_platform::FileSystem;
use dataman_store::{
    CatalogFile, CatalogWrite, SimilarityInsert, SimilarityRow, Store, TypeHashUpdate,
};

use crate::catalog::FLAG_ONLINE_ONLY;
use crate::dedupe::{DedupeName, DedupeSet};
use crate::error::EngineError;

/// Fill leftover type hashes, then build keeper-centric near-duplicate sets.
///
/// # Errors
///
/// Returns [`EngineError`] when the catalog cannot be read or written.
pub fn near_sets(
    store: &Store,
    fs: Arc<dyn FileSystem>,
    files: &[CatalogFile],
    roots: &[String],
    types: &[String],
) -> Result<Vec<DedupeSet>, EngineError> {
    fill_pending_hashes(store, fs.as_ref())?;
    let catalog = store.catalog().map_err(|_| EngineError::CatalogDamaged)?;
    let reader = catalog.reader()?;
    let rows = reader.similarity_rows()?;
    catalog.write(CatalogWrite::ClearSimilarPairs)?;

    let mut by_content: HashMap<i64, Vec<&CatalogFile>> = HashMap::new();
    for file in files {
        let Some(content_id) = file.content_id else {
            continue;
        };
        if file.kind != EntryKind::File.code() || file.flags & FLAG_ONLINE_ONLY != 0 {
            continue;
        }
        if !path_in_roots(&file.path.to_display_string(), roots) {
            continue;
        }
        if !type_matches(file.mime.as_deref(), types) {
            continue;
        }
        by_content.entry(content_id).or_default().push(file);
    }

    let hashed: Vec<HashedFile> = rows
        .iter()
        .filter(|row| by_content.contains_key(&row.content_id))
        .map(hashed_from_row)
        .collect();
    let pairs = find_pairs_blocked(&hashed);
    for pair in &pairs {
        catalog.write(CatalogWrite::UpsertSimilarPair(
            dataman_store::SimilarPairInsert {
                content_a: pair.content_a,
                content_b: pair.content_b,
                algorithm: pair.algorithm,
                distance: pair.distance,
            },
        ))?;
    }

    let hashed_map: HashMap<i64, &HashedFile> =
        hashed.iter().map(|file| (file.content_id, file)).collect();
    let mut ranked: Vec<i64> = hashed.iter().map(|file| file.content_id).collect();
    ranked.sort_by(|left, right| {
        keeper_score(*right, &hashed_map, &by_content)
            .cmp(&keeper_score(*left, &hashed_map, &by_content))
            .then(left.cmp(right))
    });

    let mut used = HashSet::new();
    let mut sets = Vec::new();
    for keeper_id in ranked {
        if used.contains(&keeper_id) {
            continue;
        }
        let Some(keeper_hash) = hashed_map.get(&keeper_id) else {
            continue;
        };
        let mut members = vec![keeper_id];
        for other in hashed_map.keys().copied() {
            if other == keeper_id || used.contains(&other) {
                continue;
            }
            let Some(other_hash) = hashed_map.get(&other) else {
                continue;
            };
            if pair_matches(keeper_hash, other_hash, MatchLimits::default()).is_some() {
                members.push(other);
            }
        }
        if members.len() < 2 {
            continue;
        }
        for id in &members {
            used.insert(*id);
        }
        sets.push(build_set(fs.as_ref(), keeper_id, &members, &by_content)?);
    }
    sets.sort_by(|left, right| left.title.cmp(&right.title));
    Ok(sets)
}

fn fill_pending_hashes(store: &Store, fs: &dyn FileSystem) -> Result<(), EngineError> {
    let catalog = store.catalog().map_err(|_| EngineError::CatalogDamaged)?;
    let pending = catalog.reader()?.pending_type_hashes()?;
    let budget = MemoryBudget::default();
    for item in pending {
        if item.status == TypeHashStatus::Pending && item.size as u64 > KEEP_IN_MEMORY_BYTES {
            continue;
        }
        let path = item
            .path
            .to_path_buf()
            .map_err(|_| EngineError::CatalogDamaged)?;
        let Ok(bytes) = fs.read(&path, Some(KEEP_IN_MEMORY_BYTES)) else {
            catalog.write(CatalogWrite::UpdateTypeHash(TypeHashUpdate {
                content_id: item.content_id,
                status: TypeHashStatus::Failed,
                media_json: None,
            }))?;
            continue;
        };
        let kind = classify_mime(item.mime.as_deref());
        if matches!(
            kind,
            FileKindGuess::Video | FileKindGuess::Archive | FileKindGuess::Other
        ) {
            continue;
        }
        let typed = hash_typed(&bytes, item.mime.as_deref(), kind, &budget);
        catalog.write(CatalogWrite::UpdateTypeHash(TypeHashUpdate {
            content_id: item.content_id,
            status: typed.status,
            media_json: typed.media_json.clone(),
        }))?;
        if typed.status == TypeHashStatus::Done && !typed.hash.is_empty() {
            catalog.write(CatalogWrite::UpsertSimilarity(SimilarityInsert {
                content_id: item.content_id,
                algorithm: typed.algorithm,
                algo_version: typed.algo_version,
                quality: typed.quality,
                hash: typed.hash,
            }))?;
        }
    }
    catalog.flush()?;
    Ok(())
}

fn find_pairs_blocked(files: &[HashedFile]) -> Vec<dataman_analyze::ConfirmedPair> {
    let mut buckets: HashMap<(i64, i64), Vec<HashedFile>> = HashMap::new();
    for file in files {
        let size_band = file.size / 65_536;
        buckets
            .entry((file.algorithm.code(), size_band))
            .or_default()
            .push(file.clone());
        if size_band > 0 {
            buckets
                .entry((file.algorithm.code(), size_band - 1))
                .or_default()
                .push(file.clone());
        }
    }
    let mut seen = HashSet::new();
    let mut pairs = Vec::new();
    for group in buckets.into_values() {
        for pair in find_pairs(&group, MatchLimits::default()) {
            let key = (pair.content_a, pair.content_b, pair.algorithm.code());
            if seen.insert(key) {
                pairs.push(pair);
            }
        }
    }
    pairs
}

fn hashed_from_row(row: &SimilarityRow) -> HashedFile {
    HashedFile {
        content_id: row.content_id,
        algorithm: row.algorithm,
        hash: row.hash.clone(),
        quality: row.quality,
        size: row.size,
        mime: row.mime.clone(),
        media_json: row.media_json.clone(),
        raw_hash: row.raw_hash.clone(),
    }
}

fn keeper_score(
    content_id: i64,
    hashed: &HashMap<i64, &HashedFile>,
    files: &HashMap<i64, Vec<&CatalogFile>>,
) -> i32 {
    let mut score = hashed
        .get(&content_id)
        .and_then(|file| file.quality)
        .unwrap_or(0) as i32;
    if let Some(names) = files.get(&content_id) {
        if names
            .iter()
            .any(|file| !copy_like(&file.path.to_display_string()))
        {
            score += 20;
        }
        if names
            .iter()
            .any(|file| !casual(&file.path.to_display_string()))
        {
            score += 10;
        }
    }
    score
}

fn build_set(
    fs: &dyn FileSystem,
    keeper_id: i64,
    members: &[i64],
    files: &HashMap<i64, Vec<&CatalogFile>>,
) -> Result<DedupeSet, EngineError> {
    let keeper_files = files.get(&keeper_id).cloned().unwrap_or_default();
    let title = keeper_files
        .first()
        .map(|file| {
            Path::new(&file.path.to_display_string())
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| file.path.to_display_string())
        })
        .unwrap_or_else(|| "near-duplicates".to_string());
    let size = keeper_files.first().map(|file| file.size).unwrap_or(0);
    let mut names = Vec::new();
    for id in members {
        if let Some(group) = files.get(id) {
            for file in group {
                names.push(DedupeName {
                    path: file.path.to_display_string(),
                    keep: true,
                });
            }
        }
    }
    let keeper_path = keeper_files
        .first()
        .map(|file| file.path.to_display_string())
        .unwrap_or_default();
    names.sort_by(|left, right| {
        let left_keeper = left.path == keeper_path;
        let right_keeper = right.path == keeper_path;
        right_keeper
            .cmp(&left_keeper)
            .then(left.path.cmp(&right.path))
    });
    let preview = preview_members(fs, keeper_id, members, files);
    Ok(DedupeSet {
        title,
        reason: "dedupe-keep-near".to_string(),
        size,
        copies: members.len(),
        names,
        keep_all: true,
        preview,
        keeper: keeper_path,
        patch_saving_bytes: None,
    })
}

fn preview_members(
    fs: &dyn FileSystem,
    keeper_id: i64,
    members: &[i64],
    files: &HashMap<i64, Vec<&CatalogFile>>,
) -> Vec<String> {
    let Some(keeper) = files.get(&keeper_id).and_then(|group| group.first()) else {
        return Vec::new();
    };
    let Some(other_id) = members.iter().copied().find(|id| *id != keeper_id) else {
        return Vec::new();
    };
    let Some(other) = files.get(&other_id).and_then(|group| group.first()) else {
        return Vec::new();
    };
    if keeper.sensitivity != Sensitivity::None.code()
        || other.sensitivity != Sensitivity::None.code()
    {
        return Vec::new();
    }
    let Ok(keeper_path) = keeper.path.to_path_buf() else {
        return Vec::new();
    };
    let Ok(other_path) = other.path.to_path_buf() else {
        return Vec::new();
    };
    let Ok(left) = fs.read(&keeper_path, Some(8 * 1024 * 1024)) else {
        return Vec::new();
    };
    let Ok(right) = fs.read(&other_path, Some(8 * 1024 * 1024)) else {
        return Vec::new();
    };
    let Some(preview) = preview_pair(
        &left,
        &right,
        keeper.mime.as_deref(),
        other.mime.as_deref(),
        false,
        &MemoryBudget::default(),
    ) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    lines.push(format!(
        "{} | {}",
        keeper.path.to_display_string(),
        other.path.to_display_string()
    ));
    for (left_line, right_line) in preview.left.iter().zip(preview.right.iter()) {
        lines.push(format!("{left_line} | {right_line}"));
    }
    lines.extend(preview.diff);
    lines
}

fn copy_like(path: &str) -> bool {
    let name = Path::new(path)
        .file_name()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    name.contains("copy") || name.contains("(1)")
}

fn casual(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("/downloads/")
        || lower.contains("\\downloads\\")
        || lower.contains("/desktop/")
        || lower.contains("\\desktop\\")
        || lower.contains("/tmp/")
        || lower.contains("/temp/")
}

fn type_matches(mime: Option<&str>, types: &[String]) -> bool {
    if types.is_empty() {
        return true;
    }
    let Some(mime) = mime else {
        return types.iter().any(|wanted| wanted == "unknown");
    };
    types.iter().any(|wanted| {
        mime == wanted
            || mime.starts_with(&format!("{wanted}/"))
            || wanted
                .strip_suffix("/*")
                .is_some_and(|prefix| mime.starts_with(&format!("{prefix}/")))
    })
}

fn path_in_roots(path: &str, roots: &[String]) -> bool {
    if roots.is_empty() {
        return true;
    }
    roots.iter().any(|root| {
        let trimmed = root.trim_end_matches(['/', '\\']);
        path == trimmed
            || path.starts_with(&format!("{trimmed}/"))
            || path.starts_with(&format!("{trimmed}\\"))
    })
}

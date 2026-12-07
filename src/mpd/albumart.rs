use super::{MpdClient, types::Mpdris2State};
use crate::types::PlayerStateChange;

use anyhow::{Context, Result, format_err};
use log::{debug, error, trace};
use std::{
    collections::HashSet,
    hash::Hasher,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::{
    fs::{self, File},
    io::{AsyncWriteExt, BufWriter},
    sync::{Mutex, broadcast::Sender},
    time::sleep,
};
use twox_hash::XxHash3_64;

const ALBUM_ART_CACHE_SIZE: usize = 8;

pub async fn update_album_art(
    query_client: Arc<Mutex<MpdClient>>,
    state: Arc<Mpdris2State>,
    force: bool,
) -> Result<Option<u64>> {
    let current_song = state.mpdstate.read().await.current_song.clone();

    let Some(metadata) = current_song else {
        return Ok(None);
    };
    let metadata_hash = metadata.xxhash3_64();
    // First check if the album art is in cache
    if !force {
        let album_art_cache = state.album_art_cache.read().await;
        if let Some(binary_hash) = album_art_cache.get(&metadata_hash) {
            // Sanity check on files
            let path = hash_to_album_art_path(&state.album_art_dir, *binary_hash);
            if !path.is_file() {
                debug!(
                    "Album art in cache but disappeared in tmpdir, probably evicted. Refetching"
                );
            } else {
                debug!("Using cached album art");
                state.mpdstate.write().await.album_art = Some(path);
                return Ok(Some(*binary_hash));
            }
        }
    }

    trace!("Requested album art not in cache, fetching...");
    let mut album_art_cache = state.album_art_cache.write().await;
    let tmp_path = state.album_art_dir.join("tmp");
    let mut new_binary_hash = None;
    for cmd in ["readpicture", "albumart"] {
        let mut c = query_client.lock().await;
        match mpd_binary_to_file(&mut c, cmd, &metadata.uri, &tmp_path).await {
            Ok(Some(binary_hash)) => {
                new_binary_hash = Some(binary_hash);
                break;
            }
            Ok(None) => (),
            Err(e) => debug!("Can't read album art with {cmd}: {e}"),
        };
    }

    if let Some(binary_hash) = new_binary_hash {
        // Check if it's a duplicate
        let real_path = hash_to_album_art_path(&state.album_art_dir, binary_hash);
        let cached_binary_hashes: HashSet<u64> = album_art_cache.values().copied().collect();
        if cached_binary_hashes.contains(&binary_hash) {
            debug!("Duplicate album art entry, discarding");
            fs::remove_file(&tmp_path).await.context("Failed to remove tmp album art")?;
        } else {
            fs::rename(&tmp_path, &real_path).await?;
            // Evict if too much. +1 since we just inserted another one
            if cached_binary_hashes.len() + 1 > ALBUM_ART_CACHE_SIZE {
                let deleted_hash = evict_album_art(&state.album_art_dir).await?;
                if let Some((deleted_hash, deleted_filename)) = deleted_hash {
                    debug!("Evicting old albumart {}", deleted_filename);
                    album_art_cache.retain(|_, datahash| *datahash != deleted_hash);
                }
            }
        }
        album_art_cache.insert(metadata_hash, binary_hash);
        state.mpdstate.write().await.album_art = Some(real_path);
        Ok(Some(binary_hash))
    } else {
        debug!("No album art according to MPD");
        Ok(None)
    }
}

// Update album art multiple times
// This is for Internet radios, which might stream their albums later
pub async fn repeated_update_album_art(
    query_client: Arc<Mutex<MpdClient>>,
    state: Arc<Mpdris2State>,
    retry: u8,
    tx: Sender<Vec<PlayerStateChange>>,
) {
    let retrieve_interval = 1000;
    let mut last_pic_hash = None;
    let mut i = 1;
    loop {
        trace!("Running repeated album art update: {i}/{retry}");
        if i > retry {
            break;
        }
        i += 1;

        sleep(Duration::from_millis(retrieve_interval)).await;

        // Try to update album art
        match update_album_art(query_client.clone(), state.clone(), true).await {
            Ok(Some(pic_hash)) => {
                if last_pic_hash == Some(pic_hash) {
                    trace!("Same picture, doing nothing");
                    continue;
                }
                // Declare we just updated album art
                if let Err(e) = tx.send(vec![PlayerStateChange::AlbumArt]) {
                    error!("Failed to broadcast delayed update album art update: {e}");
                }

                last_pic_hash = Some(pic_hash);
                // Not breaking here since album art in ICY stream might come later,
                // so we just try multiple times
            }
            Ok(None) => {}
            Err(e) => {
                debug!("Failed to retrieve new album art: {e} in attempt {i}.");
            }
        }
    }

    trace!("Repeated album art update done.");
}

fn hash_to_album_art_path(base_dir: &Path, hash: u64) -> PathBuf {
    let s = base32::encode(base32::Alphabet::Z, &hash.to_le_bytes());
    base_dir.join(s)
}

async fn evict_album_art(path: &PathBuf) -> Result<Option<(u64, String)>> {
    let mut oldest_time = SystemTime::now();
    let mut oldest: Option<PathBuf> = None;
    let mut entries = fs::read_dir(path).await?;
    while let Some(entry) = entries.next_entry().await? {
        let mtime = entry.metadata().await?.modified().unwrap_or(SystemTime::now());
        if mtime < oldest_time {
            oldest_time = mtime;
            oldest = Some(entry.path());
        }
    }

    if let Some(oldest_path) = oldest {
        let hash = file_to_hash(&oldest_path);
        fs::remove_file(oldest_path).await?;
        Ok(hash)
    } else {
        Ok(None)
    }
}

fn file_to_hash(path: &Path) -> Option<(u64, String)> {
    if let Some(name) = path.file_name().and_then(|s| s.to_str())
        && let Some(bytes) = base32::decode(base32::Alphabet::Z, name)
        && bytes.len() == 8
    {
        return Some((u64::from_le_bytes(bytes.try_into().ok()?), name.to_owned()));
    }
    None
}

async fn prepare_album_art_file(path: &PathBuf) -> Result<BufWriter<File>> {
    if let Some(pic_dir) = path.parent()
        && !pic_dir.is_dir()
    {
        fs::create_dir_all(&pic_dir).await?;
    }
    if path.is_file() {
        fs::remove_file(&path).await?;
    }
    debug!("Creating new album art file at {}", path.display());
    let file = BufWriter::new(File::create(&path).await?);
    Ok(file)
}

async fn mpd_binary_to_file(
    c: &mut MpdClient,
    cmd: &str,
    uri: &str,
    path: &PathBuf,
) -> Result<Option<u64>> {
    let resp = c.command(&format!("{cmd} \"{uri}\" 0")).await?;
    let fields = resp.field_map();
    let mut offset: u64 = 0;
    if fields.contains_key("binary") {
        let mut hasher = XxHash3_64::with_seed(crate::XXHASH3_64_SEED);
        let size = &fields.get("size").ok_or_else(|| format_err!("bad mpd response: no size"))?[0];
        let binary_size = &fields.get("binary").unwrap()[0];
        let mut pic_file = prepare_album_art_file(path).await?;
        let bytes = resp.binary.unwrap();
        pic_file.write_all(&bytes).await?;
        hasher.write(&bytes);
        if size != binary_size {
            offset += binary_size.parse::<u64>()?;
            loop {
                // Read the remaining parts
                let cmd = format!("{cmd} \"{uri}\" {offset}");
                let resp = c.command(&cmd).await?;
                // size/binary must come from THIS response, not the first one
                let fields = resp.field_map();
                let size: u64 =
                    fields.get("size").ok_or_else(|| format_err!("bad mpd response: no size"))?[0]
                        .parse()?;
                let binary_size: u64 = fields
                    .get("binary")
                    .ok_or_else(|| format_err!("bad mpd response: no binary"))?[0]
                    .parse()?;
                let Some(bytes) = resp.binary else {
                    return Err(format_err!("bad mpd response: binary field without payload"));
                };
                pic_file.write_all(&bytes).await?;
                hasher.write(&bytes);
                if binary_size + offset >= size {
                    // We've read all of them
                    break;
                }
                offset += binary_size;
            }
        }
        pic_file.flush().await?;
        let hash = hasher.finish();
        Ok(Some(hash))
    } else {
        Ok(None)
    }
}

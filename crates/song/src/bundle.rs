//! Focused PKWARE ZIP reader/writer for self-contained `.oxyloops.zip` project bundles and stem archives.
//! Informed by the PKWARE ZIP File Format Specification (APPNOTE.TXT): STORE (0) and DEFLATE (8).
use crate::{AudioAsset, Sample, Song, StemRender};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Cursor, Read, Write},
};

pub const MAX_ENTRIES: usize = 128;
pub const MAX_ENTRY_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
const BUNDLE_FORMAT: &str = "oxyloops-bundle-v1";
const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";
const CD_MAGIC: &[u8; 4] = b"PK\x01\x02";
const EOCD_MAGIC: &[u8; 4] = b"PK\x05\x06";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    pub name: String,
    pub compress: bool,
    pub data: Vec<u8>,
}

fn validate_entry_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 240
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains('\\')
        || name.contains(':')
        || name.contains('\0')
        || name
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!("Unsafe or invalid ZIP entry path: {name}"));
    }
    Ok(())
}

fn le_u16(bytes: &[u8], pos: usize) -> Result<u16, String> {
    let s = bytes
        .get(pos..pos + 2)
        .ok_or_else(|| "Truncated ZIP archive".to_string())?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn le_u32(bytes: &[u8], pos: usize) -> Result<u32, String> {
    let s = bytes
        .get(pos..pos + 4)
        .ok_or_else(|| "Truncated ZIP archive".to_string())?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Write a standard ZIP archive using STORE (`0`) for pre-encoded audio and DEFLATE (`8`) for JSON.
pub fn write_zip(entries: &[ZipEntry]) -> Result<Vec<u8>, String> {
    if entries.len() > MAX_ENTRIES {
        return Err("Too many entries for ZIP archive".into());
    }
    let mut seen = HashSet::with_capacity(entries.len());
    let mut total = 0usize;
    let mut out = Vec::new();
    let mut central: Vec<(String, u16, u32, u32, u32, u32)> = Vec::with_capacity(entries.len());

    for entry in entries {
        validate_entry_name(&entry.name)?;
        if !seen.insert(entry.name.as_str()) {
            return Err(format!("Duplicate ZIP entry: {}", entry.name));
        }
        if entry.data.len() > MAX_ENTRY_BYTES {
            return Err(format!("ZIP entry {} exceeds 64 MiB limit", entry.name));
        }
        total = total
            .checked_add(entry.data.len())
            .filter(|&t| t <= MAX_TOTAL_BYTES)
            .ok_or_else(|| "ZIP archive exceeds 256 MiB limit".to_string())?;

        let crc = crc32fast::hash(&entry.data);
        let uncomp_len = entry.data.len() as u32;
        let (method, payload) = if entry.compress {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(&entry.data).map_err(|e| e.to_string())?;
            let compressed = enc.finish().map_err(|e| e.to_string())?;
            if compressed.len() < entry.data.len() {
                (8u16, compressed)
            } else {
                (0u16, entry.data.clone())
            }
        } else {
            (0u16, entry.data.clone())
        };
        let comp_len = payload.len() as u32;
        let offset = u32::try_from(out.len()).map_err(|_| "ZIP archive exceeds 4 GiB")?;
        let name_bytes = entry.name.as_bytes();
        let name_len = name_bytes.len() as u16;

        // Local file header (30 bytes + filename).
        out.extend_from_slice(ZIP_MAGIC);
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed: 2.0
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&uncomp_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        central.push((
            entry.name.clone(),
            method,
            crc,
            comp_len,
            uncomp_len,
            offset,
        ));
    }

    let cd_offset = u32::try_from(out.len()).map_err(|_| "ZIP archive exceeds 4 GiB")?;
    for (name, method, crc, comp_len, uncomp_len, offset) in &central {
        let name_bytes = name.as_bytes();
        out.extend_from_slice(CD_MAGIC);
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&uncomp_len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(name_bytes);
    }
    let cd_size = u32::try_from(out.len())
        .map_err(|_| "ZIP archive exceeds 4 GiB")?
        .saturating_sub(cd_offset);
    let count = central.len() as u16;

    // End of central directory record (22 bytes).
    out.extend_from_slice(EOCD_MAGIC);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    Ok(out)
}

/// Parse and strictly validate a ZIP archive (path traversal, duplicate, CRC-32, and zip-bomb caps).
pub fn read_zip(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if bytes.len() < 22 || bytes.len() > MAX_TOTAL_BYTES + 1024 * 1024 {
        return Err("Invalid or oversized ZIP archive".into());
    }
    let search_start = bytes.len().saturating_sub(22 + 65_535);
    let eocd_pos = (search_start..=bytes.len() - 22)
        .rev()
        .find(|&p| bytes.get(p..p + 4) == Some(EOCD_MAGIC))
        .ok_or_else(|| "Missing ZIP central directory footer".to_string())?;
    let entry_count = le_u16(bytes, eocd_pos + 10)? as usize;
    if entry_count > MAX_ENTRIES {
        return Err("ZIP archive contains too many entries".into());
    }
    let cd_size = le_u32(bytes, eocd_pos + 12)? as usize;
    let cd_offset = le_u32(bytes, eocd_pos + 16)? as usize;
    let cd_end = cd_offset
        .checked_add(cd_size)
        .filter(|&e| e <= eocd_pos)
        .ok_or_else(|| "Corrupt ZIP central directory bounds".to_string())?;

    let mut out = BTreeMap::new();
    let mut total_uncomp = 0usize;
    let mut pos = cd_offset;
    for _ in 0..entry_count {
        if pos + 46 > cd_end || bytes.get(pos..pos + 4) != Some(CD_MAGIC) {
            return Err("Corrupt ZIP central directory entry".into());
        }
        let method = le_u16(bytes, pos + 10)?;
        let crc = le_u32(bytes, pos + 16)?;
        let comp_len = le_u32(bytes, pos + 20)? as usize;
        let uncomp_len = le_u32(bytes, pos + 24)? as usize;
        let name_len = le_u16(bytes, pos + 28)? as usize;
        let extra_len = le_u16(bytes, pos + 30)? as usize;
        let comment_len = le_u16(bytes, pos + 32)? as usize;
        let local_offset = le_u32(bytes, pos + 42)? as usize;

        let name_end = pos
            .checked_add(46)
            .and_then(|v| v.checked_add(name_len))
            .filter(|&e| e <= cd_end)
            .ok_or_else(|| "Truncated ZIP entry filename".to_string())?;
        let name = std::str::from_utf8(&bytes[pos + 46..name_end])
            .map_err(|_| "ZIP entry filename is not valid UTF-8".to_string())?
            .to_string();
        validate_entry_name(&name)?;
        if out.contains_key(&name) {
            return Err(format!("Duplicate ZIP entry: {name}"));
        }
        if uncomp_len > MAX_ENTRY_BYTES {
            return Err(format!("ZIP entry {name} exceeds 64 MiB limit"));
        }

        pos = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .filter(|&e| e <= cd_end)
            .ok_or_else(|| "Corrupt ZIP central directory lengths".to_string())?;

        // Read local file header and bounded payload.
        if local_offset + 30 > cd_offset
            || bytes.get(local_offset..local_offset + 4) != Some(ZIP_MAGIC)
        {
            return Err(format!("Corrupt local header for ZIP entry {name}"));
        }
        let local_name_len = le_u16(bytes, local_offset + 26)? as usize;
        let local_extra_len = le_u16(bytes, local_offset + 28)? as usize;
        let data_start = local_offset
            .checked_add(30)
            .and_then(|v| v.checked_add(local_name_len))
            .and_then(|v| v.checked_add(local_extra_len))
            .ok_or_else(|| "Corrupt ZIP data offset".to_string())?;
        let data_end = data_start
            .checked_add(comp_len)
            .filter(|&e| e <= cd_offset)
            .ok_or_else(|| format!("Truncated payload for ZIP entry {name}"))?;
        let compressed = &bytes[data_start..data_end];

        let remaining_budget = MAX_TOTAL_BYTES
            .checked_sub(total_uncomp)
            .ok_or_else(|| "ZIP archive exceeds 256 MiB total size limit".to_string())?;
        let entry_cap = MAX_ENTRY_BYTES.min(remaining_budget);

        let data = match method {
            0 => {
                if compressed.len() > entry_cap {
                    return Err(format!("ZIP entry {name} exceeds size limit"));
                }
                compressed.to_vec()
            }
            8 => {
                let mut decoder = DeflateDecoder::new(Cursor::new(compressed));
                let mut buf = Vec::new();
                decoder
                    .by_ref()
                    .take((entry_cap as u64) + 1)
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("Failed to decompress {name}: {e}"))?;
                if buf.len() > entry_cap {
                    return Err(format!("ZIP entry {name} exceeded decompressed size limit"));
                }
                buf
            }
            other => return Err(format!("Unsupported ZIP compression method {other}")),
        };
        if data.len() != uncomp_len {
            return Err(format!("ZIP entry {name} length mismatch"));
        }
        if crc32fast::hash(&data) != crc {
            return Err(format!("ZIP entry {name} failed CRC-32 check"));
        }
        total_uncomp = total_uncomp
            .checked_add(data.len())
            .filter(|&t| t <= MAX_TOTAL_BYTES)
            .ok_or_else(|| "ZIP archive exceeds 256 MiB total size limit".to_string())?;
        out.insert(name, data);
    }

    Ok(out)
}

#[derive(Serialize, Deserialize)]
struct SampleRef {
    channel_id: u32,
    wav_entry: String,
    name: String,
    start: usize,
    end: usize,
    reverse: bool,
    fade_in: u16,
    fade_out: u16,
}

#[derive(Serialize, Deserialize)]
struct AssetRef {
    id: u32,
    wav_entry: String,
    name: String,
}

#[derive(Serialize, Deserialize)]
struct BundleManifest {
    format: String,
    song: Song,
    channel_samples: Vec<SampleRef>,
    audio_assets: Vec<AssetRef>,
}

/// Package a validated `Song` into a self-contained `.oxyloops.zip` bundle with WAV assets and no inline base64.
pub fn save_bundle(song: &Song) -> Result<Vec<u8>, String> {
    song.validate()?;
    let mut stripped = song.clone();
    let mut entries = Vec::new();
    let mut channel_samples = Vec::new();
    let mut audio_assets = Vec::new();

    for ch in &mut stripped.channels {
        if let Some(sample) = ch.sample.take() {
            let wav_entry = format!("audio/ch-{}.wav", ch.id);
            let wav = sample.to_wav()?;
            entries.push(ZipEntry {
                name: wav_entry.clone(),
                compress: false,
                data: wav,
            });
            channel_samples.push(SampleRef {
                channel_id: ch.id,
                wav_entry,
                name: sample.name,
                start: sample.start,
                end: sample.end,
                reverse: sample.reverse,
                fade_in: sample.fade_in,
                fade_out: sample.fade_out,
            });
        }
    }

    for asset in stripped.audio_assets.drain(..) {
        let wav_entry = format!("audio/asset-{}.wav", asset.id);
        let wav = asset.to_wav()?;
        entries.push(ZipEntry {
            name: wav_entry.clone(),
            compress: false,
            data: wav,
        });
        audio_assets.push(AssetRef {
            id: asset.id,
            wav_entry,
            name: asset.name,
        });
    }

    // Remove audio_clips temporarily only? No: Song::validate runs after load_bundle restores assets.
    let manifest = BundleManifest {
        format: BUNDLE_FORMAT.into(),
        song: stripped,
        channel_samples,
        audio_assets,
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    entries.push(ZipEntry {
        name: "project.json".into(),
        compress: true,
        data: json,
    });
    write_zip(&entries)
}

/// Load a self-contained `.oxyloops.zip` bundle without ever reading from host filesystem paths.
pub fn load_bundle(bytes: &[u8]) -> Result<Song, String> {
    let files = read_zip(bytes)?;
    let json = files
        .get("project.json")
        .ok_or_else(|| "Bundle is missing project.json".to_string())?;
    let manifest: BundleManifest = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    if manifest.format != BUNDLE_FORMAT {
        return Err(format!("Unsupported bundle format: {}", manifest.format));
    }
    let mut song = manifest.song;

    for sr in manifest.channel_samples {
        let wav = files
            .get(&sr.wav_entry)
            .ok_or_else(|| format!("Bundle missing audio entry {}", sr.wav_entry))?;
        let mut sample = Sample::from_wav(sr.name, wav)?;
        sample.start = sr.start;
        sample.end = sr.end;
        sample.reverse = sr.reverse;
        sample.fade_in = sr.fade_in;
        sample.fade_out = sr.fade_out;
        sample.validate()?;
        let ch = song
            .channels
            .iter_mut()
            .find(|c| c.id == sr.channel_id)
            .ok_or_else(|| "Bundle sample references unknown channel".to_string())?;
        ch.sample = Some(sample);
    }

    for ar in manifest.audio_assets {
        let wav = files
            .get(&ar.wav_entry)
            .ok_or_else(|| format!("Bundle missing audio asset {}", ar.wav_entry))?;
        let asset = AudioAsset::from_wav(ar.id, ar.name, wav)?;
        song.audio_assets.push(asset);
    }

    song.validate()?;
    Ok(song)
}

/// Return `true` if `bytes` begins with a PKWARE ZIP local header signature.
pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.get(0..4) == Some(ZIP_MAGIC)
}

/// Pack rendered mixer stems into a single ZIP archive of stereo WAV files (STORE mode).
pub fn write_stems_zip(stems: &[StemRender]) -> Result<Vec<u8>, String> {
    let mut entries = Vec::with_capacity(stems.len());
    for stem in stems {
        entries.push(ZipEntry {
            name: stem.filename.clone(),
            compress: false,
            data: oxyloops_engine::stereo_wav(&stem.audio),
        });
    }
    write_zip(&entries)
}

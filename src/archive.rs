//! The game's archives: every `<name>.index` (a "TGP2" table of contents) with its `<name>.grp` or `<name>.pk2`
//! data file. Files are stored whole or in zstd blocks.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use memmap2::Mmap;

use crate::{R, u32_at, u64_at};

pub struct Entry {
    pub path: String,
    pub size: u64,
    offset: u64,
    first_block: u32,
    flags: u32,
}

pub struct Pack {
    pub name: String,
    data: Mmap,
    base: u64,
    block_size: u64,
    blocks: Vec<u32>,
    pub entries: Vec<Entry>,
}

pub struct Archives {
    pub packs: Vec<Pack>,
    by_path: HashMap<String, (usize, usize)>,
}

/// paths are matched without case, with forward slashes
pub fn key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// the game's data folder: the given folder, or its `data` subfolder
pub fn data_dir(game: &Path) -> PathBuf {
    let sub = game.join("data");
    if sub.join("models.index").exists() { sub } else { game.to_path_buf() }
}

impl Archives {
    pub fn open(game: &Path) -> R<Archives> {
        let dir = data_dir(game);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(".index"))
            .collect();
        names.sort();
        let mut packs = Vec::new();
        for name in names {
            let stem = &name[..name.len() - 6];
            let (data_path, grp) = if dir.join(format!("{stem}.grp")).exists() {
                (dir.join(format!("{stem}.grp")), true)
            } else if dir.join(format!("{stem}.pk2")).exists() {
                (dir.join(format!("{stem}.pk2")), false)
            } else {
                continue;
            };
            let pack = read_pack(&dir.join(&name), &data_path, grp).map_err(|e| format!("{name}: {e}"))?;
            packs.push(pack);
        }
        if packs.is_empty() {
            return Err(format!("no game archives in {}", dir.display()).into());
        }
        // shortcut: when two archives hold the same path, the first by name wins; the game's own order is not known
        let mut by_path = HashMap::new();
        for (p, pack) in packs.iter().enumerate() {
            for (e, entry) in pack.entries.iter().enumerate() {
                by_path.entry(key(&entry.path)).or_insert((p, e));
            }
        }
        Ok(Archives { packs, by_path })
    }

    pub fn get(&self, path: &str) -> Option<(&Pack, &Entry)> {
        let &(p, e) = self.by_path.get(&key(path))?;
        Some((&self.packs[p], &self.packs[p].entries[e]))
    }

    /// the file's bytes, or None when no archive has it
    pub fn read(&self, path: &str) -> R<Option<Vec<u8>>> {
        match self.get(path) {
            Some((pack, entry)) => Ok(Some(pack.read(entry).map_err(|e| format!("{path} (archive {}): {e}", pack.name))?)),
            None => Ok(None),
        }
    }
}

impl Pack {
    pub fn read(&self, e: &Entry) -> R<Vec<u8>> {
        let size = e.size as usize;
        let mut pos = (self.base + e.offset) as usize;
        let slice = |from: usize, n: usize| -> R<&[u8]> {
            self.data.get(from..from + n).ok_or_else(|| "data past the end of the archive".into())
        };
        if e.flags & 1 == 0 {
            return Ok(slice(pos, size)?.to_vec());
        }
        let mut out = Vec::with_capacity(size);
        let bs = self.block_size as usize;
        for b in 0..size.div_ceil(bs) {
            let want = bs.min(size - out.len());
            let csz = *self.blocks.get(e.first_block as usize + b).ok_or("block past the end of the table")? as usize;
            if csz == 0 {
                out.extend_from_slice(slice(pos, want)?);
                pos += want;
            } else {
                out.extend(zstd::bulk::decompress(slice(pos, csz)?, want)?);
                pos += csz;
            }
        }
        if out.len() != size {
            return Err("wrong unpacked size".into());
        }
        Ok(out)
    }
}

fn read_pack(index: &Path, data: &Path, grp: bool) -> R<Pack> {
    let d = std::fs::read(index)?;
    if d.get(..4) != Some(b"TGP2") {
        return Err("not a TGP2 index".into());
    }
    let (ver, count, block_size) = (u32_at(&d, 4)?, u32_at(&d, 8)? as usize, u32_at(&d, 12)? as u64);
    let hdr = match ver {
        5 => 0x68,
        4 => 0x38,
        _ => return Err(format!("index version {ver}").into()),
    };
    let zst = |at: usize, len: usize, cap: usize| -> R<Vec<u8>> {
        Ok(zstd::bulk::decompress(d.get(at..at + len).ok_or("index cut short")?, cap)?)
    };
    let (usz, csz) = (u32_at(&d, hdr)? as usize, u32_at(&d, hdr + 4)? as usize);
    let names = zst(hdr + 8, csz, usz)?;
    let mut off = hdr + 8 + csz;
    let ecsz = u32_at(&d, off)? as usize;
    let ents = zst(off + 4, ecsz, count * 64)?;
    off += 4 + ecsz;
    let tbl_len = u32_at(&d, off)? as usize;
    let tbl = d.get(off + 4..off + 4 + tbl_len).ok_or("index cut short")?;
    let blocks = tbl.as_chunks::<3>().0.iter().map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0])).collect();
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let e = i * 64;
        let (size, offset, name_off, name_len, first_block, flags) = if ver == 5 {
            (u64_at(&ents, e)?, u64_at(&ents, e + 8)?, u64_at(&ents, e + 16)?, u32_at(&ents, e + 0x18)?,
             u32_at(&ents, e + 0x1c)?, u32_at(&ents, e + 0x38)?)
        } else {
            (u64_at(&ents, e)?, u64_at(&ents, e + 8)?, u64_at(&ents, e + 0x18)?, u32_at(&ents, e + 0x20)?,
             u32_at(&ents, e + 0x10)?, u32_at(&ents, e + 0x24)?)
        };
        let name = names.get(name_off as usize..name_off as usize + name_len as usize).ok_or("name past the end")?;
        entries.push(Entry { path: String::from_utf8_lossy(name).replace('\\', "/"), size, offset, first_block, flags });
    }
    let file = File::open(data)?;
    // SAFETY: the map is only read; the archives must not change while this runs (the game rewrites them only when
    // it updates)
    let map = unsafe { Mmap::map(&file)? };
    // a .grp starts with a "GRP2" header: its files sit after that header (size at +4) and 16 more bytes
    let base = if grp && map.get(..4) == Some(b"GRP2") { u32_at(&map, 4)? as u64 + 16 } else { 0 };
    let name = index.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    Ok(Pack { name, data: map, base, block_size, blocks, entries })
}

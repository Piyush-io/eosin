//! The pyramid cache on disk: one slide's built levels as JPEG tiles appended to a pack file,
//! with an index written once the build completes.
//!
//! `<cache>/<hash of the slide's path>/pyramid.pack` and `pyramid.idx`. The index starts with
//! the slide file's size and modification time, so a slide replaced on disk is rebuilt, and
//! ends with a BLAKE3 hash of itself, so a torn or damaged index is ignored rather than trusted.
//! A build writes `*.tmp` files and renames both into place at the end: an index on disk always
//! describes a complete pack. (An interrupted build starts again; resuming is in docs/plans.md.)

use crate::image::RgbaImage;
use crate::jpeg;
use crate::pyramid::{Pyramid, TileCoord};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::UNIX_EPOCH;

const MAGIC: &[u8; 8] = b"WSIPACK1";
pub(crate) const PACK: &str = "pyramid.pack";
pub(crate) const INDEX: &str = "pyramid.idx";

/// The cache folder for all slides: `WSI_CACHE_DIR`, else the app's cache folder.
pub fn default_cache_root() -> PathBuf {
    match std::env::var_os("WSI_CACHE_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => wsi_places::cache_root(),
    }
}

/// One slide's folder in the cache: a hash of its canonical path.
pub fn cache_dir_for(root: &Path, slide: &Path) -> PathBuf {
    let canonical = slide.canonicalize().unwrap_or_else(|_| slide.to_path_buf());
    let hash = blake3::hash(canonical.as_os_str().as_encoded_bytes());
    root.join(&hash.to_hex()[..16])
}

/// What the slide file was when its pyramid was built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub size: u64,
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
}

impl Fingerprint {
    pub fn of(path: &Path) -> io::Result<Self> {
        let m = fs::metadata(path)?;
        let t = m.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default();
        Ok(Self { size: m.len(), mtime_secs: t.as_secs(), mtime_nanos: t.subsec_nanos() })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Entry {
    offset: u64,
    /// 0: not written.
    len: u32,
}

/// Levels `first_level..pyramid.levels` of a slide's pyramid, stored as JPEG tiles.
pub struct Pack {
    dir: PathBuf,
    pyramid: Pyramid,
    first_level: u8,
    fingerprint: Fingerprint,
    index: RwLock<Vec<Vec<Entry>>>,
    reader: File,
    /// While building: the append handle and its length.
    writer: Option<Mutex<(File, u64)>>,
}

/// An intact index's body (its checksum holds and it starts with [`MAGIC`]), read past the
/// magic, with the slide file's fingerprint it was built from.
fn index_header(bytes: &[u8]) -> Option<(Fingerprint, Reader<'_>)> {
    let (body, sum) = bytes.split_at_checked(bytes.len().checked_sub(32)?)?;
    if blake3::hash(body).as_bytes() != sum {
        return None;
    }
    let mut r = Reader(body);
    if r.take(8)? != MAGIC {
        return None;
    }
    let fp = Fingerprint { size: r.u64()?, mtime_secs: r.u64()?, mtime_nanos: r.u32()? };
    Some((fp, r))
}

/// What the slide file was when the complete pack in `dir` was built, from its index alone (no
/// slide is opened); none when there is no intact index.
pub fn built_from(dir: &Path) -> Option<Fingerprint> {
    let bytes = fs::read(dir.join(INDEX)).ok()?;
    index_header(&bytes).map(|(fp, _)| fp)
}

impl Pack {
    /// The completed pack in `dir`, if its index is intact and matches `fingerprint` and `pyramid`.
    pub fn open(dir: &Path, fingerprint: Fingerprint, pyramid: Pyramid) -> Option<Pack> {
        let bytes = fs::read(dir.join(INDEX)).ok()?;
        let (fp, mut r) = index_header(&bytes)?;
        let (w, h, first, levels) = (r.u64()?, r.u64()?, r.u8()?, r.u8()?);
        if fp != fingerprint || w != pyramid.width || h != pyramid.height || levels != pyramid.levels || first >= levels {
            return None;
        }
        let mut index = Vec::new();
        for k in first..levels {
            let n = pyramid.tile_count(k) as usize;
            let mut level = Vec::with_capacity(n);
            for _ in 0..n {
                level.push(Entry { offset: r.u64()?, len: r.u32()? });
            }
            index.push(level);
        }
        if !r.0.is_empty() {
            return None;
        }
        let reader = File::open(dir.join(PACK)).ok()?;
        Some(Pack { dir: dir.to_path_buf(), pyramid, first_level: first, fingerprint, index: RwLock::new(index), reader, writer: None })
    }

    /// A new, empty pack in `dir` to build into (`*.tmp` until [`Pack::finish`]).
    pub fn create(dir: &Path, fingerprint: Fingerprint, pyramid: Pyramid, first_level: u8) -> io::Result<Pack> {
        fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{PACK}.{}.tmp", std::process::id()));
        let writer = OpenOptions::new().create(true).truncate(true).write(true).read(true).open(&tmp)?;
        let reader = File::open(&tmp)?;
        let index = (first_level..pyramid.levels).map(|k| vec![Entry::default(); pyramid.tile_count(k) as usize]).collect();
        Ok(Pack { dir: dir.to_path_buf(), pyramid, first_level, fingerprint, index: RwLock::new(index), reader, writer: Some(Mutex::new((writer, 0))) })
    }

    pub fn first_level(&self) -> u8 {
        self.first_level
    }

    fn slot(&self, t: TileCoord) -> Option<(usize, usize)> {
        if t.level < self.first_level || !self.pyramid.contains(t) {
            return None;
        }
        let (cols, _) = self.pyramid.tiles(t.level);
        Some(((t.level - self.first_level) as usize, t.row as usize * cols as usize + t.col as usize))
    }

    fn entry(&self, t: TileCoord) -> Option<Entry> {
        let (l, i) = self.slot(t)?;
        let index = self.index.read().unwrap_or_else(|e| e.into_inner());
        index[l].get(i).copied().filter(|e| e.len > 0)
    }

    pub fn has(&self, t: TileCoord) -> bool {
        self.entry(t).is_some()
    }

    /// Tile `t`'s pixels, or `None` if it isn't in the pack (yet).
    pub fn get(&self, t: TileCoord) -> Option<Result<RgbaImage, String>> {
        let e = self.entry(t)?;
        let mut buf = vec![0u8; e.len as usize];
        Some(read_exact_at(&self.reader, &mut buf, e.offset).map_err(|e| e.to_string()).and_then(|_| jpeg::decode(&buf)))
    }

    /// Adds tile `t` (encoded on the calling thread; only the append is serialised).
    pub fn put(&self, t: TileCoord, img: &RgbaImage) -> io::Result<()> {
        let (l, i) = self.slot(t).ok_or_else(|| io::Error::other(format!("tile {t:?} is outside the pack")))?;
        let bytes = jpeg::encode(img).map_err(io::Error::other)?;
        let w = self.writer.as_ref().ok_or_else(|| io::Error::other("the pack is complete"))?;
        let offset = {
            let mut g = w.lock().unwrap_or_else(|e| e.into_inner());
            let offset = g.1;
            g.0.write_all(&bytes)?;
            g.1 += bytes.len() as u64;
            offset
        };
        let mut index = self.index.write().unwrap_or_else(|e| e.into_inner());
        index[l][i] = Entry { offset, len: bytes.len() as u32 };
        Ok(())
    }

    /// Makes the pack permanent: syncs it, writes the index, and renames both into place.
    pub fn finish(&self) -> io::Result<()> {
        let w = self.writer.as_ref().ok_or_else(|| io::Error::other("the pack is complete"))?;
        {
            let g = w.lock().unwrap_or_else(|e| e.into_inner());
            g.0.sync_all()?;
        }
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.fingerprint.size.to_le_bytes());
        out.extend_from_slice(&self.fingerprint.mtime_secs.to_le_bytes());
        out.extend_from_slice(&self.fingerprint.mtime_nanos.to_le_bytes());
        out.extend_from_slice(&self.pyramid.width.to_le_bytes());
        out.extend_from_slice(&self.pyramid.height.to_le_bytes());
        out.push(self.first_level);
        out.push(self.pyramid.levels);
        for level in self.index.read().unwrap_or_else(|e| e.into_inner()).iter() {
            for e in level {
                out.extend_from_slice(&e.offset.to_le_bytes());
                out.extend_from_slice(&e.len.to_le_bytes());
            }
        }
        let sum = blake3::hash(&out);
        out.extend_from_slice(sum.as_bytes());
        let pid = std::process::id();
        let idx_tmp = self.dir.join(format!("{INDEX}.{pid}.tmp"));
        {
            let mut f = File::create(&idx_tmp)?;
            f.write_all(&out)?;
            f.sync_all()?;
        }
        // The pack first: an index only ever names a complete pack.
        fs::rename(self.dir.join(format!("{PACK}.{pid}.tmp")), self.dir.join(PACK))?;
        fs::rename(idx_tmp, self.dir.join(INDEX))?;
        Ok(())
    }

    /// Removes a build's temporary files (a cancelled or failed build).
    pub fn discard(&self) {
        let pid = std::process::id();
        let _ = fs::remove_file(self.dir.join(format!("{PACK}.{pid}.tmp")));
        let _ = fs::remove_file(self.dir.join(format!("{INDEX}.{pid}.tmp")));
    }

    /// Bytes on disk.
    pub fn disk_bytes(&self) -> u64 {
        self.reader.metadata().map(|m| m.len()).unwrap_or(0)
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}


/// Reads exactly `buf.len()` bytes at `offset` without moving a shared cursor, so tile reads on
/// many threads share one file handle.
#[cfg(unix)]
fn read_exact_at(f: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, offset)
}

#[cfg(windows)]
fn read_exact_at(f: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match f.seek_read(buf, offset) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wsi-pack-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_finished_pack_reopens_and_a_changed_slide_does_not() {
        let dir = temp_dir("reopen");
        let p = Pyramid::new(3000, 2000);
        let fp = Fingerprint { size: 10, mtime_secs: 20, mtime_nanos: 30 };
        let pack = Pack::create(&dir, fp, p, 2).unwrap();
        let t = TileCoord::new(2, 1, 0);
        let (_, _, w, h) = p.tile_rect(t);
        pack.put(t, &RgbaImage::filled(w, h, [10, 200, 30, 255])).unwrap();
        assert!(pack.has(t));
        assert!(!pack.has(TileCoord::new(2, 0, 0)));
        pack.finish().unwrap();
        drop(pack);

        let again = Pack::open(&dir, fp, p).expect("reopens");
        let img = again.get(t).unwrap().unwrap();
        assert_eq!((img.width, img.height), (w, h));
        assert!(again.get(TileCoord::new(2, 0, 0)).is_none());
        assert!(Pack::open(&dir, Fingerprint { size: 11, ..fp }, p).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_index_is_ignored() {
        let dir = temp_dir("damaged");
        let p = Pyramid::new(1000, 1000);
        let fp = Fingerprint { size: 1, mtime_secs: 2, mtime_nanos: 3 };
        let pack = Pack::create(&dir, fp, p, 1).unwrap();
        pack.finish().unwrap();
        let idx = dir.join(INDEX);
        let mut bytes = fs::read(&idx).unwrap();
        bytes[12] ^= 1;
        fs::write(&idx, bytes).unwrap();
        assert!(Pack::open(&dir, fp, p).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}

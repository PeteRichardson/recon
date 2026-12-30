//! The index of a project on disk (#743), so that the scan of a new
//! session reads only the files that changed. Each project root has one
//! file in the cache folder, named by a hash of the root.
//!
//! The format is recon's own, binary and little-endian:
//!
//! - the magic `RCNINDEX`, the format number, the build of recon that
//!   wrote the file, and the root;
//! - the names that the code items use, then their parents, each one time;
//! - the files, each as its path under the root, its stamp, and its code
//!   items, or `u32::MAX` items for a file that no grammar claims. A code
//!   item is its row, its kind, and the numbers of its name and its parent.
//!
//! The scan of a new build reads every file again, because a new build can
//! find other code items. A file of another format, build or root, or a
//! file with bad bytes, is not used: the scan then reads every file and
//! writes the file again.

use super::{Contents, Index, IndexedFile, Item};
use crate::scan::Stamp;
use crate::syntax::Kind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const MAGIC: &[u8; 8] = b"RCNINDEX";
const FORMAT: u32 = 2;
/// The items count of a file that no grammar claims.
const UNCLAIMED: u32 = u32::MAX;
/// The bytes of one code item: its row, its kind, its name and its parent.
const ITEM: usize = 4 + 1 + 4 + 4;
/// A cache file that no session wrote for this long is deleted, so that
/// the folder does not keep the index of each project recon ever saw.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Where recon keeps the index of each project, and which build of recon
/// writes and reads it.
pub(crate) struct Cache {
    pub(crate) dir: PathBuf,
    pub(crate) build: &'static str,
}

impl Cache {
    /// The index that a session saved for the project at `root`, if it is
    /// there and good.
    pub(crate) fn load(&self, root: &Path) -> Option<Index> {
        let bytes = std::fs::read(self.file(root)?).ok()?;
        decode(&bytes, self.build, root)
    }

    /// Save `index`, the index of the project at `root`. Then delete the
    /// other cache files that no session wrote for 30 days.
    ///
    /// # Errors
    /// The reason when the file could not be written.
    pub(crate) fn save(&self, root: &Path, index: &Index) -> std::io::Result<()> {
        let Some(file) = self.file(root) else {
            return Ok(());
        };
        let bytes = encode(index, self.build, root);
        std::fs::create_dir_all(&self.dir)?;
        // Write to a name of this process, then rename: a session that
        // reads the file at the same time sees the old file or the new.
        let part = file.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&part, bytes)
            .and_then(|()| std::fs::rename(&part, &file))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&part);
            })?;
        self.prune(&file);
        Ok(())
    }

    /// Delete the saved index of the project at `root`.
    ///
    /// # Errors
    /// The reason when the file is there and could not be deleted.
    pub(crate) fn clear(&self, root: &Path) -> std::io::Result<()> {
        let Some(file) = self.file(root) else {
            return Ok(());
        };
        match std::fs::remove_file(file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// The cache file of the project at `root`: `None` for a root that
    /// has no bytes on this system.
    fn file(&self, root: &Path) -> Option<PathBuf> {
        let hash = path_bytes(root)?
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        Some(self.dir.join(format!("{hash:016x}.idx")))
    }

    /// Delete each cache file in the folder, other than `kept`, that no
    /// session wrote for [`MAX_AGE`].
    fn prune(&self, kept: &Path) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let now = SystemTime::now();
        for entry in entries.flatten() {
            let path = entry.path();
            let ours = path
                .extension()
                .is_some_and(|extension| extension == "idx" || extension == "tmp");
            let old = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|modified| now.duration_since(modified).is_ok_and(|age| age > MAX_AGE));
            if ours && old && path != kept {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// One file as the cache keeps it.
struct Saved<'a> {
    /// The path under the root.
    path: &'a [u8],
    /// The time of the last change, after 1970.
    since: Duration,
    len: u64,
    /// `None` for a file that no grammar claims.
    items: Option<&'a [Item]>,
}

/// The texts that the written items use, numbered again from 0 in the order
/// of their first use.
struct Used<'a> {
    /// The new number of each text, by its number in the index.
    numbers: Vec<Option<u32>>,
    texts: Vec<&'a str>,
}

impl<'a> Used<'a> {
    fn of(all: &[&'a str], numbers: impl Iterator<Item = u32>) -> Self {
        let mut used = Self {
            numbers: vec![None; all.len()],
            texts: Vec::new(),
        };
        for number in numbers {
            let at = number as usize;
            if used.numbers[at].is_none() {
                used.numbers[at] = Some(len32(used.texts.len()));
                used.texts.push(all[at]);
            }
        }
        used
    }

    fn put_texts(&self, out: &mut Vec<u8>) {
        put_u32(out, len32(self.texts.len()));
        for text in &self.texts {
            put_bytes(out, text.as_bytes());
        }
    }

    fn put_number(&self, out: &mut Vec<u8>, number: u32) {
        put_u32(out, self.numbers[number as usize].expect("a used text"));
    }
}

/// The bytes of `index`, the index of the project at `root`. A file that
/// is gone is not written, and nor is a file that is not under `root` or
/// that has a stamp from before 1970: the next scan reads that file again.
fn encode(index: &Index, build: &str, root: &Path) -> Vec<u8> {
    let mut text: Vec<&str> = vec![""; index.holders.len()];
    for (name, &number) in &index.numbers {
        text[number as usize] = name;
    }
    let files: Vec<Saved> = index
        .files
        .iter()
        .filter(|file| !matches!(file.contents, Contents::Gone))
        .filter_map(|file| {
            Some(Saved {
                path: path_bytes(file.path.strip_prefix(root).ok()?)?,
                since: file.stamp.0.duration_since(SystemTime::UNIX_EPOCH).ok()?,
                len: file.stamp.1,
                items: file.items(),
            })
        })
        .collect();
    let items = || files.iter().filter_map(|file| file.items).flatten();
    let names = Used::of(&text, items().map(|item| item.name));
    let parents: Vec<&str> = index.parents.texts.iter().map(|text| &**text).collect();
    let parents = Used::of(&parents, items().map(|item| item.parent));

    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    put_u32(&mut out, FORMAT);
    put_bytes(&mut out, build.as_bytes());
    put_bytes(&mut out, path_bytes(root).unwrap_or_default());
    names.put_texts(&mut out);
    parents.put_texts(&mut out);
    put_u32(&mut out, len32(files.len()));
    for file in files {
        put_bytes(&mut out, file.path);
        out.extend_from_slice(&file.since.as_secs().to_le_bytes());
        put_u32(&mut out, file.since.subsec_nanos());
        out.extend_from_slice(&file.len.to_le_bytes());
        let Some(items) = file.items else {
            put_u32(&mut out, UNCLAIMED);
            continue;
        };
        put_u32(&mut out, len32(items.len()));
        for item in items {
            put_u32(&mut out, item.row);
            out.push(kind_byte(item.kind));
            names.put_number(&mut out, item.name);
            parents.put_number(&mut out, item.parent);
        }
    }
    out
}

/// The index in `bytes`: `None` when the bytes are not an index that
/// `build` wrote for the project at `root`, or are bad.
fn decode(bytes: &[u8], build: &str, root: &Path) -> Option<Index> {
    let mut bytes = Bytes(bytes);
    if bytes.take(MAGIC.len())? != MAGIC
        || bytes.u32()? != FORMAT
        || bytes.bytes()? != build.as_bytes()
        || bytes.bytes()? != path_bytes(root)?
    {
        return None;
    }
    let mut index = Index::default();
    // The number in the index of each name in the file, and of each parent.
    let names = bytes.texts(|text| index.number(text.to_owned()))?;
    let parents = bytes.texts(|text| index.parents.number(text))?;
    let files = bytes.count(4 + 8 + 4 + 8 + 4)?;
    index.files.reserve(files);
    for file in 0..len32(files) {
        let path = path_from(bytes.bytes()?).filter(|path| path.is_relative())?;
        let stamp = stamp_from(bytes.u64()?, bytes.u32()?, bytes.u64()?)?;
        let contents = match bytes.u32()? {
            UNCLAIMED => Contents::Unclaimed,
            items => {
                if !bytes.fits(items, ITEM) {
                    return None;
                }
                let items = (0..items)
                    .map(|_| {
                        let row = bytes.u32()?;
                        let kind = *Kind::ALL.get(usize::from(bytes.u8()?))?;
                        let name = *names.get(bytes.u32()? as usize)?;
                        let parent = *parents.get(bytes.u32()? as usize)?;
                        index.holders[name as usize].add(file);
                        Some(Item {
                            row,
                            kind,
                            name,
                            parent,
                        })
                    })
                    .collect::<Option<Box<[Item]>>>()?;
                Contents::Items(items)
            }
        };
        index.files.push(IndexedFile {
            path: root.join(path),
            stamp,
            contents,
        });
    }
    bytes.0.is_empty().then_some(index)
}

/// What is left of the bytes of a cache file, read from the front. Each
/// read is `None` when the bytes end first.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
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

    /// Bytes that their length comes before.
    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.u32()?;
        self.take(usize::try_from(len).ok()?)
    }

    /// The number that `number` gives each text of a table that
    /// [`Used::put_texts`] wrote.
    fn texts(&mut self, mut number: impl FnMut(&str) -> u32) -> Option<Vec<u32>> {
        let count = self.count(4)?;
        (0..count)
            .map(|_| Some(number(std::str::from_utf8(self.bytes()?).ok()?)))
            .collect()
    }

    /// A count of things that are each `least` bytes or more: `None` when
    /// the bytes left cannot hold them, so that bad bytes reserve no
    /// memory.
    fn count(&mut self, least: usize) -> Option<usize> {
        let count = self.u32()?;
        self.fits(count, least).then_some(count as usize)
    }

    /// Whether the bytes left can hold `count` things of `least` bytes or
    /// more each.
    fn fits(&self, count: u32, least: usize) -> bool {
        usize::try_from(count).is_ok_and(|count| count <= self.0.len() / least)
    }
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_u32(out, len32(bytes.len()));
    out.extend_from_slice(bytes);
}

/// `n` as a `u32`. The index numbers its files and names in a `u32`, and a
/// path or a name is far shorter than 4 GiB.
fn len32(n: usize) -> u32 {
    u32::try_from(n).expect("fewer than 2^32")
}

fn kind_byte(kind: Kind) -> u8 {
    let at = Kind::ALL.iter().position(|&each| each == kind);
    u8::try_from(at.expect("each kind is in Kind::ALL")).expect("fewer than 256 kinds")
}

fn stamp_from(secs: u64, nanos: u32, len: u64) -> Option<Stamp> {
    let since = (nanos < 1_000_000_000).then(|| Duration::new(secs, nanos))?;
    Some((SystemTime::UNIX_EPOCH.checked_add(since)?, len))
}

#[cfg(unix)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the signature of other systems, where a path can have no bytes"
)]
fn path_bytes(path: &Path) -> Option<&[u8]> {
    use std::os::unix::ffi::OsStrExt;
    Some(path.as_os_str().as_bytes())
}

#[cfg(unix)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the signature of other systems, where bytes can be no path"
)]
fn path_from(bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Some(std::ffi::OsStr::from_bytes(bytes).into())
}

/// A path that is not UTF-8 is not written: the next scan reads its file
/// again.
#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Option<&[u8]> {
    path.to_str().map(str::as_bytes)
}

#[cfg(not(unix))]
fn path_from(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}

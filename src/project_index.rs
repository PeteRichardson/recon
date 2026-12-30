//! The project index (#739): the code items of every source file in a
//! project, by name, so that a jump can find a definition in a file that
//! is not open (#740).
//!
//! A [`Scan`] walks the project as a search of it would: the rules of its
//! `.gitignore` and `.ignore` files apply, and hidden files are passed
//! over. It reads only the files a grammar claims, on worker threads at a
//! low priority, so that the view of the open file gets the CPU first
//! (ADR 0007). The [`Index`] it makes keeps the stamp of each file, and a
//! lookup reads a file again when it changed after the scan. A scan that
//! starts from the index of an earlier scan reads only the files that are
//! new or changed since, and drops the files that are gone (#743).

use crate::document::{self, Sniff};
use crate::lines::Lines;
use crate::scan::{Stamp, stamp};
use crate::syntax::{self, Kind, Name};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod cache;

pub(crate) use cache::Cache;

/// One definition the index holds: the line that starts a code item of
/// the name looked up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) path: PathBuf,
    pub(crate) row: usize,
    pub(crate) kind: Kind,
    /// See [`Name::parent`].
    pub(crate) parent: String,
}

/// What the scan of one file found: the stamp the file had when it was
/// read, and its named code items.
struct Record {
    stamp: Stamp,
    /// `None` when no grammar claims the file.
    names: Option<Vec<Name>>,
}

/// The code items of a project, by name.
///
/// Each file and each name has a number, so that the index keeps the path
/// of a file and the text of a name one time only (#752). The items of a
/// file give their name by its number, and the holders of a name give
/// their files by number.
#[derive(Default)]
pub(crate) struct Index {
    /// Each file the scan found, by its number, so that the next scan
    /// reads only what changed. A file that is gone keeps its number.
    files: Vec<IndexedFile>,
    /// The number of each name.
    numbers: HashMap<Box<str>, u32>,
    /// The files that hold a code item of each name, by the number of the
    /// name.
    holders: Vec<Holders>,
    parents: Parents,
}

/// The parents of the code items (#796), each one time, by its number.
#[derive(Default)]
struct Parents {
    texts: Vec<Arc<str>>,
    numbers: HashMap<Arc<str>, u32>,
}

impl Parents {
    /// The number of the parent `text`. A new parent gets the next number.
    fn number(&mut self, text: &str) -> u32 {
        if let Some(&number) = self.numbers.get(text) {
            return number;
        }
        let number = u32::try_from(self.texts.len()).expect("fewer than 2^32 parents");
        let text: Arc<str> = text.into();
        self.texts.push(Arc::clone(&text));
        self.numbers.insert(text, number);
        number
    }
}

/// One file of the index, and the stamp it had when the index read it.
struct IndexedFile {
    path: PathBuf,
    stamp: Stamp,
    contents: Contents,
}

/// What the index knows of one file.
enum Contents {
    /// A grammar claims the file: its named code items, if any.
    Items(Box<[Item]>),
    /// No grammar claims the file: a binary file, a file larger than the
    /// view reads whole, or text in no language recon knows.
    Unclaimed,
    Gone,
}

/// The stamp and the number of each file of an index that is not gone, by
/// path: what a scan that starts from the index compares.
type Known = HashMap<PathBuf, (Stamp, u32)>;

/// One named code item of a file.
struct Item {
    /// The line that starts the code item. A file that the index reads is
    /// 10 MiB or less, so its rows fit in a `u32`.
    row: u32,
    kind: Kind,
    /// The number of the item's name.
    name: u32,
    /// The number of its parent in [`Index::parents`]. No parent, the empty
    /// text, has a number too.
    parent: u32,
}

/// The files that hold a code item of one name, each file one time. Most
/// names are in one file only, and one file needs no list.
#[derive(Default)]
enum Holders {
    #[default]
    None,
    One(u32),
    /// Two files or more.
    Many(Vec<u32>),
}

impl Holders {
    fn files(&self) -> &[u32] {
        match self {
            Self::None => &[],
            Self::One(file) => std::slice::from_ref(file),
            Self::Many(files) => files,
        }
    }

    /// Add `file`. The index adds all the items of one file together, so
    /// a second item of the same name finds its file last.
    fn add(&mut self, file: u32) {
        match self {
            Self::None => *self = Self::One(file),
            Self::One(first) if *first != file => *self = Self::Many(vec![*first, file]),
            Self::Many(files) if files.last() != Some(&file) => files.push(file),
            _ => {}
        }
    }

    fn remove(&mut self, file: u32) {
        match self {
            Self::One(only) if *only == file => *self = Self::None,
            Self::Many(files) => {
                files.retain(|&other| other != file);
                if let [only] = files[..] {
                    *self = Self::One(only);
                }
            }
            _ => {}
        }
    }
}

impl Index {
    /// How many files a grammar claimed.
    pub(crate) fn files(&self) -> usize {
        self.files
            .iter()
            .filter(|file| file.items().is_some())
            .count()
    }

    /// How many named code items the index holds.
    pub(crate) fn items(&self) -> usize {
        self.files
            .iter()
            .filter_map(IndexedFile::items)
            .map(<[Item]>::len)
            .sum()
    }

    /// Every code item named `name`, by path and then by row.
    ///
    /// Each file that holds one is checked first: a file whose stamp
    /// changed is read again, and a file that is gone leaves the index.
    pub(crate) fn lookup(&mut self, name: &str) -> Vec<Entry> {
        let Some(&number) = self.numbers.get(name) else {
            return Vec::new();
        };
        for file in self.holders[number as usize].files().to_vec() {
            self.refresh(file);
        }
        let mut entries: Vec<Entry> = self.holders[number as usize]
            .files()
            .iter()
            .flat_map(|&file| {
                let file = &self.files[file as usize];
                file.items()
                    .unwrap_or_default()
                    .iter()
                    .filter(|item| item.name == number)
                    .map(|item| Entry {
                        path: file.path.clone(),
                        row: item.row as usize,
                        kind: item.kind,
                        parent: self.parents.texts[item.parent as usize].to_string(),
                    })
            })
            .collect();
        entries.sort_by(|a, b| (&a.path, a.row).cmp(&(&b.path, b.row)));
        entries
    }

    /// Add what the scan of a new file found.
    fn add(&mut self, path: PathBuf, record: Option<Record>) {
        let Some(record) = record else {
            return;
        };
        let file = u32::try_from(self.files.len()).expect("fewer than 2^32 files");
        self.files.push(IndexedFile {
            path,
            stamp: record.stamp,
            contents: Contents::Unclaimed,
        });
        self.set(file, Some(record));
    }

    /// Give `file` what a read of it found: `None` when it is gone. Its
    /// old code items leave the holders of their names, and the new ones
    /// join them.
    fn set(&mut self, file: u32, record: Option<Record>) {
        let indexed = &mut self.files[file as usize];
        if let Contents::Items(items) = std::mem::replace(&mut indexed.contents, Contents::Gone) {
            for item in items {
                self.holders[item.name as usize].remove(file);
            }
        }
        let Some(record) = record else {
            return;
        };
        self.files[file as usize].stamp = record.stamp;
        self.files[file as usize].contents = match record.names {
            Some(names) => Contents::Items(
                names
                    .into_iter()
                    .map(|name| {
                        let number = self.number(name.text);
                        self.holders[number as usize].add(file);
                        Item {
                            row: u32::try_from(name.row)
                                .expect("a row of a file of 10 MiB or less"),
                            kind: name.kind,
                            name: number,
                            parent: self.parents.number(&name.parent),
                        }
                    })
                    .collect(),
            ),
            None => Contents::Unclaimed,
        };
    }

    /// The number of the name `text`. A new name gets the next number.
    fn number(&mut self, text: String) -> u32 {
        if let Some(&number) = self.numbers.get(text.as_str()) {
            return number;
        }
        let number = u32::try_from(self.holders.len()).expect("fewer than 2^32 names");
        self.numbers.insert(text.into_boxed_str(), number);
        self.holders.push(Holders::None);
        number
    }

    /// Read `file` again if its stamp changed since the index read it.
    fn refresh(&mut self, file: u32) {
        let indexed = &self.files[file as usize];
        if stamp(&indexed.path).is_ok_and(|now| now == indexed.stamp) {
            return;
        }
        let record = read(&indexed.path);
        self.set(file, record);
    }

    /// What a scan that starts from this index compares.
    fn known(&self) -> Known {
        self.files
            .iter()
            .zip(0..)
            .filter(|(file, _)| !matches!(file.contents, Contents::Gone))
            .map(|(file, number)| (file.path.clone(), (file.stamp, number)))
            .collect()
    }
}

impl IndexedFile {
    /// The named code items of the file: `None` when no grammar claims it
    /// or it is gone.
    fn items(&self) -> Option<&[Item]> {
        match &self.contents {
            Contents::Items(items) => Some(items),
            Contents::Unclaimed | Contents::Gone => None,
        }
    }
}

/// What the file at `path` holds: `None` when it is gone. A file no
/// grammar claims has no names: a binary file, a file larger than the view
/// reads whole, or text in no language recon knows.
fn read(path: &Path) -> Option<Record> {
    let stamp = stamp(path).ok()?;
    let names = (stamp.1 <= crate::views::read::MAX_PREVIEW_BYTES)
        .then(|| read_lines(path))
        .flatten()
        .and_then(|lines| syntax::code_items(path, &lines))
        .map(|items| items.names);
    Some(Record { stamp, names })
}

/// What a scan learned of one file the walk found.
enum Look {
    /// The file has the stamp it had in the index the scan started from,
    /// where it has this number.
    Same(u32),
    /// What a read of the file found, and its number in the index the
    /// scan started from, when it was there.
    Read(Option<u32>, Option<Record>),
}

/// Read the file at `path`, unless `known` has it with the stamp it has
/// now.
fn look(path: &Path, known: &Known) -> Look {
    let was = known.get(path).copied();
    if let Some((stamp_was, file)) = was
        && stamp(path).is_ok_and(|now| now == stamp_was)
    {
        return Look::Same(file);
    }
    // A grammar that panics on one file costs that file, not the scan.
    let record = std::panic::catch_unwind(|| read(path)).unwrap_or(None);
    Look::Read(was.map(|(_, file)| file), record)
}

/// The lines of the text file at `path`, as the view reads them: `None`
/// for a binary file or one that cannot be read.
pub(crate) fn read_lines(path: &Path) -> Option<Lines> {
    let mut file = File::open(path).ok()?;
    let (sniff, mut bytes) = document::sniff(&mut file).ok()?;
    match sniff {
        Sniff::Text => {
            file.read_to_end(&mut bytes).ok()?;
            Some(Lines::from_bytes(bytes))
        }
        Sniff::Utf16(endian) => document::read_utf16_lines(bytes, &mut file, endian).ok(),
        Sniff::Binary => None,
    }
}

/// The files of the project at `root` that a grammar may claim, as the
/// walk finds them.
fn walk(root: &Path) -> impl Iterator<Item = PathBuf> {
    ignore::WalkBuilder::new(root)
        // A project that is not a git repository has `.gitignore` files
        // too, and they say what is not source.
        .require_git(false)
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(ignore::DirEntry::into_path)
        .filter(|path| syntax::claims_by_path(path) != Some(false))
}

/// One scan of a project, while it runs.
pub(crate) struct Scan {
    root: PathBuf,
    started: Instant,
    /// Whether the scan started from an index of the whole project.
    complete: bool,
    /// Whether the walk found more files than the scan's limit, and so
    /// stopped the scan (#741).
    too_large: Arc<AtomicBool>,
    taken: Taken,
    source: Source,
}

/// What a scan took in so far.
struct Taken {
    /// The index the scan started from, with what the scan found so far.
    index: Index,
    /// Which files of the index the scan started from the walk found.
    found: Vec<bool>,
    /// The files the scan took in so far, read or not.
    scanned: usize,
    /// The files the scan read so far.
    read: usize,
}

impl Taken {
    fn new(index: Index) -> Self {
        Self {
            found: vec![false; index.files.len()],
            index,
            scanned: 0,
            read: 0,
        }
    }

    /// Take in what the scan learned of the file at `path`.
    fn take(&mut self, path: PathBuf, look: Look) {
        self.scanned += 1;
        match look {
            Look::Same(file) => self.found[file as usize] = true,
            Look::Read(Some(file), record) => {
                self.read += 1;
                self.found[file as usize] = true;
                self.index.set(file, record);
            }
            Look::Read(None, record) => {
                self.read += 1;
                self.index.add(path, record);
            }
        }
    }
}

/// Where a scan's files come from.
enum Source {
    /// The files to read, one for each poll, in the caller's thread: a
    /// test sees the same progress on each run.
    #[cfg(test)]
    Here {
        files: std::vec::IntoIter<PathBuf>,
        listed: usize,
        known: Known,
    },
    Threads {
        /// The files the walk found so far.
        listed: Arc<AtomicUsize>,
        results: Receiver<(PathBuf, Look)>,
        _stop: StopOnDrop,
    },
}

/// Stops the threads of a scan when the scan is dropped, as when recon
/// quits: each one stops at its next file.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Scan {
    /// Start a scan of the project at `root`: one thread walks it, and
    /// `workers` threads read the files the walk finds. A scan `from` the
    /// index of an earlier scan reads only the files that are new or
    /// changed since. A walk that finds more files than `limit` stops the
    /// scan: see [`too_large`](Self::too_large).
    ///
    /// # Errors
    /// The reason when no thread could start.
    pub(crate) fn start(
        root: PathBuf,
        from: Option<Index>,
        workers: usize,
        limit: Option<usize>,
    ) -> Result<Self, String> {
        let complete = from.is_some();
        let taken = Taken::new(from.unwrap_or_default());
        let known = Arc::new(taken.index.known());
        let listed = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let too_large = Arc::new(AtomicBool::new(false));
        let (paths, queue) = mpsc::channel();
        let queue = Arc::new(Mutex::new(queue));
        let (send, results) = mpsc::channel();
        let mut started = 0;
        for _ in 0..workers {
            let (queue, send, cancel, known) = (
                Arc::clone(&queue),
                send.clone(),
                Arc::clone(&cancel),
                Arc::clone(&known),
            );
            let spawned = std::thread::Builder::new()
                .name("recon-index".into())
                .spawn(move || work(&queue, &send, &cancel, &known));
            started += usize::from(spawned.is_ok());
        }
        if started == 0 {
            return Err("index: no thread could start".to_string());
        }
        {
            let (root, listed, cancel, too_large) = (
                root.clone(),
                Arc::clone(&listed),
                Arc::clone(&cancel),
                Arc::clone(&too_large),
            );
            std::thread::Builder::new()
                .name("recon-index-walk".into())
                .spawn(move || list(&root, &paths, &listed, &cancel, limit, &too_large))
                .map_err(|err| format!("index: {err}"))?;
        }
        Ok(Self {
            root,
            started: Instant::now(),
            complete,
            too_large,
            taken,
            source: Source::Threads {
                listed,
                results,
                _stop: StopOnDrop(cancel),
            },
        })
    }

    /// A scan that reads one file for each [`poll`](Self::poll), in the
    /// caller's thread, in the order of their paths. With more files than
    /// `limit` it reads none.
    #[cfg(test)]
    pub(crate) fn here(root: PathBuf, from: Option<Index>, limit: Option<usize>) -> Self {
        let mut files: Vec<PathBuf> = walk(&root).collect();
        files.sort();
        let too_large = limit.is_some_and(|limit| files.len() > limit);
        if too_large {
            files.clear();
        }
        let complete = from.is_some();
        let taken = Taken::new(from.unwrap_or_default());
        Self {
            root,
            started: Instant::now(),
            complete,
            too_large: Arc::new(AtomicBool::new(too_large)),
            source: Source::Here {
                listed: files.len(),
                files: files.into_iter(),
                known: taken.index.known(),
            },
            taken,
        }
    }

    /// The root of the project this scan reads.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The files read so far, and the files found so far.
    pub(crate) fn progress(&self) -> (usize, usize) {
        let listed = match &self.source {
            #[cfg(test)]
            Source::Here { listed, .. } => *listed,
            Source::Threads { listed, .. } => listed.load(Ordering::Relaxed),
        };
        (self.taken.scanned, listed)
    }

    /// Whether the index of the scan holds the whole project: an earlier
    /// scan's, brought up to date as the scan goes on. A first scan has
    /// only what it found so far.
    pub(crate) fn complete(&self) -> bool {
        self.complete
    }

    /// Whether the walk found more files than the scan's limit: then the
    /// scan stopped, and what it read is not the index of the project.
    pub(crate) fn too_large(&self) -> bool {
        self.too_large.load(Ordering::Acquire)
    }

    /// The index of the scan.
    pub(crate) fn index_mut(&mut self) -> &mut Index {
        &mut self.taken.index
    }

    /// Take in what the threads read since the last poll. `true` when the
    /// scan is done.
    pub(crate) fn poll(&mut self) -> bool {
        match &mut self.source {
            #[cfg(test)]
            Source::Here { files, known, .. } => {
                if let Some(path) = files.next() {
                    let look = look(&path, known);
                    self.taken.take(path, look);
                }
                files.len() == 0
            }
            Source::Threads { results, .. } => loop {
                match results.try_recv() {
                    Ok((path, look)) => self.taken.take(path, look),
                    Err(TryRecvError::Empty) => return false,
                    // Every worker is gone, and so all they read is in.
                    Err(TryRecvError::Disconnected) => return true,
                }
            },
        }
    }

    /// What the scan made. A file of the index the scan started from that
    /// the walk did not find is gone.
    pub(crate) fn finish(self) -> Scanned {
        let Taken {
            mut index,
            found,
            read,
            ..
        } = self.taken;
        for (file, found) in (0..).zip(found) {
            if !found {
                index.set(file, None);
            }
        }
        Scanned {
            took: self.started.elapsed(),
            read,
            root: self.root,
            index,
        }
    }
}

/// What a scan made, when it is done.
pub(crate) struct Scanned {
    pub(crate) root: PathBuf,
    pub(crate) index: Index,
    pub(crate) took: Duration,
    /// How many files the scan read.
    pub(crate) read: usize,
}

/// The walk thread: send each file to read to the workers, and count it.
/// Its end closes the queue, so the workers stop when it is empty. A file
/// over `limit` marks the scan too large and stops the workers at once.
fn list(
    root: &Path,
    paths: &Sender<PathBuf>,
    listed: &AtomicUsize,
    cancel: &AtomicBool,
    limit: Option<usize>,
    too_large: &AtomicBool,
) {
    lower_priority();
    for (found, path) in walk(root).enumerate() {
        if limit.is_some_and(|limit| found == limit) {
            // Release, and Acquire in the workers: a poll that sees the
            // last worker gone sees the mark too.
            too_large.store(true, Ordering::Release);
            cancel.store(true, Ordering::Release);
            return;
        }
        if cancel.load(Ordering::Relaxed) || paths.send(path).is_err() {
            return;
        }
        listed.fetch_add(1, Ordering::Relaxed);
    }
}

/// A worker thread: look at the files from the queue until it closes.
fn work(
    queue: &Mutex<Receiver<PathBuf>>,
    send: &Sender<(PathBuf, Look)>,
    cancel: &AtomicBool,
    known: &Known,
) {
    lower_priority();
    loop {
        // One worker at a time waits at the queue, with the lock held.
        let Some(path) = queue.lock().ok().and_then(|queue| queue.recv().ok()) else {
            return;
        };
        if cancel.load(Ordering::Acquire) {
            return;
        }
        let look = look(&path, known);
        if send.send((path, look)).is_err() {
            return;
        }
    }
}

/// Give the CPU to the rest of recon first: the `QoS` class "utility" on
/// macOS, nice 10 on Linux. A failure leaves the thread at its normal priority.
fn lower_priority() {
    #[cfg(target_vendor = "apple")]
    // SAFETY: sets the QoS class of the thread that calls it, and only that.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(target_os = "linux")]
    // SAFETY: `gettid` cannot fail, and on Linux `setpriority` with
    // `PRIO_PROCESS` and a thread id sets the nice value of that thread.
    unsafe {
        if let Ok(thread) = libc::id_t::try_from(libc::gettid()) {
            libc::setpriority(libc::PRIO_PROCESS, thread, 10);
        }
    }
}

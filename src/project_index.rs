//! The project index (#739): the code items of every source file in a
//! project, by name, so that a jump can find a definition in a file that
//! is not open (#740).
//!
//! A [`Scan`] walks the project as a search of it would: the rules of its
//! `.gitignore` and `.ignore` files apply, and hidden files are passed
//! over. It reads only the files a grammar claims, on worker threads at a
//! low priority, so that the view of the open file gets the CPU first
//! (ADR 0007). The [`Index`] it makes keeps the stamp of each file, and a
//! lookup reads a file again when it changed after the scan.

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

/// One definition the index holds: the line that starts a code item of
/// the name looked up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) path: PathBuf,
    pub(crate) row: usize,
    pub(crate) kind: Kind,
}

/// What the scan of one file found: the stamp the file had when it was
/// read, and its named code items.
struct Record {
    stamp: Stamp,
    names: Vec<Name>,
}

/// The code items of a project, by name.
///
/// Each file and each name has a number, so that the index keeps the path
/// of a file and the text of a name one time only (#752). The items of a
/// file give their name by its number, and the holders of a name give
/// their files by number.
#[derive(Default)]
pub(crate) struct Index {
    /// Each file that has a named code item, by its number. A file that
    /// has none after a change, or that is gone, keeps its number with no
    /// items.
    files: Vec<IndexedFile>,
    /// The number of each name.
    numbers: HashMap<Box<str>, u32>,
    /// The files that hold a code item of each name, by the number of the
    /// name.
    holders: Vec<Holders>,
    /// The files a grammar claimed, with code items or not.
    claimed: usize,
}

/// One file of the index, and the stamp it had when the index read it.
struct IndexedFile {
    path: PathBuf,
    stamp: Stamp,
    items: Box<[Item]>,
}

/// One named code item of a file.
struct Item {
    /// The line that starts the code item. A file that the index reads is
    /// 10 MiB or less, so its rows fit in a `u32`.
    row: u32,
    kind: Kind,
    /// The number of the item's name.
    name: u32,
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
        self.claimed
    }

    /// How many named code items the index holds.
    pub(crate) fn items(&self) -> usize {
        self.files.iter().map(|file| file.items.len()).sum()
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
                file.items
                    .iter()
                    .filter(|item| item.name == number)
                    .map(|item| Entry {
                        path: file.path.clone(),
                        row: item.row as usize,
                        kind: item.kind,
                    })
            })
            .collect();
        entries.sort_by(|a, b| (&a.path, a.row).cmp(&(&b.path, b.row)));
        entries
    }

    /// Add what the scan of one file found.
    fn add(&mut self, path: PathBuf, record: Option<Record>) {
        let Some(record) = record else {
            return;
        };
        self.claimed += 1;
        if record.names.is_empty() {
            return;
        }
        let file = u32::try_from(self.files.len()).expect("fewer than 2^32 files");
        self.files.push(IndexedFile {
            path,
            stamp: record.stamp,
            items: Box::default(),
        });
        self.fill(file, record.names);
    }

    /// Give `file` the code items of `names`, and add the file to the
    /// holders of each name.
    fn fill(&mut self, file: u32, names: Vec<Name>) {
        let items = names
            .into_iter()
            .map(|name| {
                let number = self.number(name.text);
                self.holders[number as usize].add(file);
                Item {
                    row: u32::try_from(name.row).expect("a row of a file of 10 MiB or less"),
                    kind: name.kind,
                    name: number,
                }
            })
            .collect();
        self.files[file as usize].items = items;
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
        let indexed = &mut self.files[file as usize];
        let now = stamp(&indexed.path).ok();
        if now.is_some_and(|now| now == indexed.stamp) {
            return;
        }
        for item in std::mem::take(&mut indexed.items) {
            self.holders[item.name as usize].remove(file);
        }
        match now.and_then(|_| read(&self.files[file as usize].path)) {
            Some(record) => {
                self.files[file as usize].stamp = record.stamp;
                self.fill(file, record.names);
            }
            None => self.claimed -= 1,
        }
    }
}

/// The code items of the file at `path`: `None` for a file no grammar
/// claims, a binary file, or a file larger than the view reads whole.
fn read(path: &Path) -> Option<Record> {
    let stamp = stamp(path).ok()?;
    if stamp.1 > crate::views::read::MAX_PREVIEW_BYTES {
        return None;
    }
    let lines = read_lines(path)?;
    let items = syntax::code_items(path, &lines)?;
    Some(Record {
        stamp,
        names: items.names,
    })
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
    /// What the scan found so far.
    index: Index,
    /// The files read so far.
    scanned: usize,
    source: Source,
}

/// Where a scan's files come from.
enum Source {
    /// The files to read, one for each poll, in the caller's thread: a
    /// test sees the same progress on each run.
    #[cfg(test)]
    Here {
        files: std::vec::IntoIter<PathBuf>,
        listed: usize,
    },
    Threads {
        /// The files the walk found so far.
        listed: Arc<AtomicUsize>,
        results: Receiver<(PathBuf, Option<Record>)>,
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
    /// `workers` threads read the files the walk finds.
    ///
    /// # Errors
    /// The reason when no thread could start.
    pub(crate) fn start(root: PathBuf, workers: usize) -> Result<Self, String> {
        let listed = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (paths, queue) = mpsc::channel();
        let queue = Arc::new(Mutex::new(queue));
        let (send, results) = mpsc::channel();
        let mut started = 0;
        for _ in 0..workers {
            let (queue, send, cancel) = (Arc::clone(&queue), send.clone(), Arc::clone(&cancel));
            let spawned = std::thread::Builder::new()
                .name("recon-index".into())
                .spawn(move || work(&queue, &send, &cancel));
            started += usize::from(spawned.is_ok());
        }
        if started == 0 {
            return Err("index: no thread could start".to_string());
        }
        {
            let (root, listed, cancel) = (root.clone(), Arc::clone(&listed), Arc::clone(&cancel));
            std::thread::Builder::new()
                .name("recon-index-walk".into())
                .spawn(move || list(&root, &paths, &listed, &cancel))
                .map_err(|err| format!("index: {err}"))?;
        }
        Ok(Self {
            root,
            started: Instant::now(),
            index: Index::default(),
            scanned: 0,
            source: Source::Threads {
                listed,
                results,
                _stop: StopOnDrop(cancel),
            },
        })
    }

    /// A scan that reads one file for each [`poll`](Self::poll), in the
    /// caller's thread, in the order of their paths.
    #[cfg(test)]
    pub(crate) fn here(root: PathBuf) -> Self {
        let mut files: Vec<PathBuf> = walk(&root).collect();
        files.sort();
        Self {
            root,
            started: Instant::now(),
            index: Index::default(),
            scanned: 0,
            source: Source::Here {
                listed: files.len(),
                files: files.into_iter(),
            },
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
        (self.scanned, listed)
    }

    /// What the scan found so far.
    pub(crate) fn index_mut(&mut self) -> &mut Index {
        &mut self.index
    }

    /// Take in what the threads read since the last poll. `true` when the
    /// scan is done.
    pub(crate) fn poll(&mut self) -> bool {
        match &mut self.source {
            #[cfg(test)]
            Source::Here { files, .. } => {
                if let Some(path) = files.next() {
                    let record = read(&path);
                    self.index.add(path, record);
                    self.scanned += 1;
                }
                files.len() == 0
            }
            Source::Threads { results, .. } => loop {
                match results.try_recv() {
                    Ok((path, record)) => {
                        self.index.add(path, record);
                        self.scanned += 1;
                    }
                    Err(TryRecvError::Empty) => return false,
                    // Every worker is gone, and so all they read is in.
                    Err(TryRecvError::Disconnected) => return true,
                }
            },
        }
    }

    /// The root, the index the scan made, and how long the scan took.
    pub(crate) fn finish(self) -> (PathBuf, Index, Duration) {
        (self.root, self.index, self.started.elapsed())
    }
}

/// The walk thread: send each file to read to the workers, and count it.
/// Its end closes the queue, so the workers stop when it is empty.
fn list(root: &Path, paths: &Sender<PathBuf>, listed: &AtomicUsize, cancel: &AtomicBool) {
    lower_priority();
    for path in walk(root) {
        if cancel.load(Ordering::Relaxed) || paths.send(path).is_err() {
            return;
        }
        listed.fetch_add(1, Ordering::Relaxed);
    }
}

/// A worker thread: read the files from the queue until it closes.
fn work(
    queue: &Mutex<Receiver<PathBuf>>,
    send: &Sender<(PathBuf, Option<Record>)>,
    cancel: &AtomicBool,
) {
    lower_priority();
    loop {
        // One worker at a time waits at the queue, with the lock held.
        let Some(path) = queue.lock().ok().and_then(|queue| queue.recv().ok()) else {
            return;
        };
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        // A grammar that panics on one file costs that file, not the scan.
        let record = std::panic::catch_unwind(|| read(&path)).unwrap_or(None);
        if send.send((path, record)).is_err() {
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

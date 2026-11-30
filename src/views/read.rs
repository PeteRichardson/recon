//! The read jobs for the built-in views: raw and hex, and a directory's
//! listing (#455). They run on a worker, never on the main thread.

use super::View;
use super::cycle::Head;
use crate::document::{self, Sniff, sniff};
use crate::hex;
use crate::lines::Lines;
use crate::widgets::explorer::Entry;
use ratatui::style::Color;
use std::fs::File;
use std::io::{Cursor, ErrorKind, Read};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use unicode_width::UnicodeWidthStr;

/// Lines read for a preview.
///
/// Not "enough to fill the pane", which is what this was: at 500 lines it
/// truncated essentially every real file recon is pointed at, and a truncated
/// document is one that filters and counts report wrong answers over — the
/// defect in #27. The cap exists to bound work on a genuinely enormous log,
/// not to avoid reading a log-sized log.
///
/// 50,000 is ~5x the largest file in the corpus this was measured against
/// (a few thousand real log files: p50 1,084 lines, max 10,000), and
/// `MAX_PREVIEW_BYTES` is the binding limit well before it at any realistic
/// line length.
///
/// `pub(crate)` for the tests in `app/tests/`: reaching the truncated branch
/// through `App` means a fixture past this cap, and one that hard-coded the
/// number would quietly stop testing truncation the next time it moves.
pub(crate) const PREVIEW_LINES: usize = 50_000;

/// Byte ceiling for a preview. A file with no newlines is a single enormous
/// line, which the line cap alone would happily read in full.
///
/// 10 MiB is ~10x the largest measured file and bounds the worst-case blocking
/// read at roughly 10 ms — read, `Document` clone and a filter pass together
/// run about 1 ms/MB, so this stays far inside the ~100 ms a delay would have
/// to reach before anyone noticed it.
pub(crate) const MAX_PREVIEW_BYTES: u64 = 10 << 20;

/// Shown when the explorer's selection is a directory with nothing in it.
///
/// A directory now renders as its listing, so this survives only for the case
/// where there is no listing to show. Distinguished from `<directory>`, which
/// this used to be: "I gave you a directory and got nothing" is the one case
/// that could otherwise read as a bug rather than as an answer.
pub(crate) const EMPTY_DIRECTORY_MESSAGE: &str = "<empty directory>";

/// What a read job found: the lines it read, whether more
/// remain, and how many lines the whole file probably has.
#[derive(Debug, Clone, Default)]
pub(crate) struct Contents {
    pub(crate) lines: Arc<Lines>,
    pub(crate) truncated: bool,
    /// `None` when the file was read whole (the count is not a guess then, it
    /// is `lines.len()`) or when there was nothing to estimate from.
    pub(crate) estimated_lines: Option<usize>,
    /// Whether `lines` are the file's own text, as opposed to a directory
    /// listing or a message standing in for a file that could not be shown.
    /// Only text is syntax-coloured (#122): `<binary file>` beside a `.rs`
    /// path is not Rust, and a listing is not whatever its directory is
    /// named after.
    pub(crate) text: bool,
    /// Whether `lines` are a hex dump of the file (#242). A dump is the
    /// file's own content, so `text` is true for it too, but it is never
    /// syntax-coloured and never numbered: the offset in each line is its
    /// position.
    pub(crate) hex: bool,
    /// Whether `lines` are a directory's listing.
    pub(crate) directory: bool,
    /// Why the view asked for could not run on this file, when these lines
    /// are the fallback: hex for a binary file asked for as raw, or raw (hex
    /// for a binary file) when a command view failed (#457).
    pub(crate) fallback: Option<String>,
    /// The MIME type whose grammar colours the lines: a command's `output`
    /// (#457). `None` colours them by the file's name, as raw is.
    pub(crate) mime: Option<String>,
    /// The picture the image view shows (#458). An image has no lines, so
    /// `lines` is empty when this is set.
    pub(crate) image: Option<Arc<image::DynamicImage>>,
    /// The bytes the read took from the file, or from the command's output,
    /// for the log (#491). 0 from a read of the whole file: the job's own
    /// stat has its size.
    pub(crate) bytes: u64,
    /// How the picture was decoded, for the log (#491).
    pub(crate) decoded: Option<Decoded>,
    /// The colour of each listing row's icon, by line (#512): the glyph
    /// leads its line, and the file view paints this over it. Empty unless
    /// `lines` are a listing with icons on.
    pub(crate) icon_colours: Arc<Vec<Option<Color>>>,
}

/// How long a picture took to decode, and at which scale (#491).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Decoded {
    pub(crate) took: Duration,
    /// The JPEG scale's denominator: 2, 4 or 8, or 1 for the full size.
    pub(crate) scale: u32,
}

impl Contents {
    /// Whether these are the file in a view: its lines, its dump or its
    /// picture. Not a listing, and not a message in place of the file.
    pub(crate) fn shows_the_file(&self) -> bool {
        self.text || self.hex || self.image.is_some()
    }

    /// Contents that are really an error or a placeholder. Not truncated —
    /// there is nothing better to re-read later — and nothing to estimate.
    pub(crate) fn message(text: String) -> Self {
        Self {
            lines: Arc::new(Lines::from(vec![text])),
            ..Contents::default()
        }
    }

    /// Contents carrying several lines, for the one case where one line cannot
    /// say the thing: a link whose target is gone names the target *and* quotes
    /// the OS (#404).
    fn messages(texts: Vec<String>) -> Self {
        Self {
            lines: Arc::new(Lines::from(texts)),
            ..Contents::default()
        }
    }
}

/// The pane's answer for a link whose target is gone: where it pointed, then
/// the OS's own words, on two lines (#404). The first line is the whole point —
/// `ENOENT` on its own cannot say the row was a link, nor what it named.
///
/// `None` for anything else: a plain missing file, and any failure that is not
/// about the target (`EACCES` through a directory above it, `ESTALE`, `ELOOP`),
/// all of which keep the single `<{err}>` line they have always had.
///
/// Asked only where an open has already failed, so the `readlink` is free on
/// the path that works.
fn broken_link(path: &Path, err: &std::io::Error) -> Option<Contents> {
    if err.kind() != ErrorKind::NotFound {
        return None;
    }
    let target = std::fs::read_link(path).ok()?;
    Some(Contents::messages(vec![
        format!("broken symlink to {}", target.display()),
        err.to_string(),
    ]))
}

/// Log a failed read the way every reader does (#83), and say what the pane
/// shows in place of the file: the two lines for a link whose target is gone
/// (#404), the OS's words in angle brackets for anything else.
///
/// `what` is the verb the three readers differ on — `read`, `preview`,
/// `read as hex` — so the log still tells them apart while the pane's answer
/// lives in one place.
fn cannot(path: &Path, what: &str, err: &std::io::Error) -> Contents {
    log::warn!("cannot {what} {}: {err}", path.display());
    broken_link(path, err).unwrap_or_else(|| Contents::message(format!("<{err}>")))
}

/// Read `path` whole, or a message describing why it could not be read: one
/// line of the OS's words, or the two of a broken link (#404). The reading
/// itself is `document::read_lines` (#143); this wraps its error the way the
/// pane shows it.
///
/// Never `truncated`, and never estimating: the whole file is here.
///
/// `view` is `Raw` for the file's text, or `Hex` for its dump (#242). A
/// binary file asked for as raw falls back to its dump.
pub(crate) fn read_lines(path: &Path, view: View, index_bytes: u64) -> Contents {
    // See `read_preview_with_caps`: a directory opens fine and then fails to read, so
    // it is recognised up front rather than surfacing an OS error string.
    if path.is_dir() {
        return directory_listing(path, usize::MAX, crate::filetype::Icons::Off);
    }
    if view == View::Hex {
        return read_hex(path, None);
    }
    match document::read_lines_with_threshold(path, index_bytes) {
        Ok(lines) => Contents {
            lines: Arc::new(lines),
            text: true,
            ..Contents::default()
        },
        Err(err) if document::is_binary(&err) => binary(path, None),
        // Logged as well as shown (#83). The pane gets the OS's words in place
        // of the file — two lines when the path was a link (#404) — which tells
        // the user *that* it failed; the log is where the full path lives, and
        // the pane's title is elided when the pane is narrow.
        Err(err) => cannot(path, "read", &err),
    }
}

/// Read at most a screenful of `path`, reporting whether anything was left.
///
/// Bounded on both axes: `PREVIEW_LINES` lines and `MAX_PREVIEW_BYTES` bytes.
/// Because the reader stops as soon as either is reached, the cost does not
/// grow with the size of the file and there is no long-running work to cancel
/// when the selection moves on.
///
/// A file that cannot be read reports the reason and is *not* marked truncated
/// — there is nothing better to re-read later.
/// Both caps are injected rather than read from the constants.
///
/// The preview job is the only caller outside tests and always passes
/// `PREVIEW_LINES` and `MAX_PREVIEW_BYTES`. The parameters exist because those
/// constants are now 50,000 lines and 10 MiB: exercising either cap against
/// them means building a multi-megabyte fixture per test, and the byte cap
/// alone cost more than the entire rest of the suite. With the caps injectable
/// a handful of bytes is enough, and a test states the cap it is testing
/// instead of deriving it from a constant it does not control.
///
/// `view` is as `read_lines` takes it. A dump's caps are in bytes, sixteen to
/// a line, so the line cap binds long before the byte cap does: 50,000 lines
/// is only 800 KB of file.
pub(crate) fn read_preview_with_caps(
    path: &Path,
    max_lines: usize,
    max_bytes: u64,
    view: View,
) -> Contents {
    // Checked before opening, not after failing to read. `File::open` on a
    // directory *succeeds* on macOS and the read then fails `EISDIR`, so
    // falling through to the error path below would display
    // `<Is a directory (os error 21)>` — platform-specific and meaningless
    // to a reader.
    if path.is_dir() {
        return directory_listing(path, max_lines, crate::filetype::Icons::Off);
    }
    let hex_bytes = (max_lines as u64)
        .saturating_mul(hex::BYTES_PER_LINE as u64)
        .min(max_bytes);
    if view == View::Hex {
        return read_hex(path, Some(hex_bytes));
    }
    // Logged as well as shown, as `read_lines` does (#83, #189). The
    // preview is the arrow-key case: the pane's title is elided when the
    // pane is narrow, so the log is where the path survives.
    let fail = |err: std::io::Error| cannot(path, "preview", &err);
    // The same stat guards a FIFO (#221): its open would block until a
    // writer appeared, and this runs on every selection move.
    let file = match document::refuse_unreadable(path).and_then(|()| File::open(path)) {
        Ok(file) => file,
        Err(err) => return fail(err),
    };
    // Read before the bytes are consumed; a file that cannot be stat'd simply
    // gets no estimate rather than failing the preview.
    let file_bytes = file.metadata().ok().map(|meta| meta.len());

    // Up to the byte cap in one buffer (#593); the line cap cuts it after.
    let mut reader = file.take(max_bytes);
    let mut lines = match document::read_text(&mut reader) {
        Ok(lines) => lines,
        Err(err) if document::is_binary(&err) => return binary(path, Some(hex_bytes)),
        Err(err) => return fail(err),
    };
    let remaining = reader.limit();
    // What the kept lines took, for the estimate: the lines past the cap
    // are not counted in it.
    let bytes_read = if lines.len() > max_lines {
        lines.truncate(max_lines);
        lines.text_len() as u64
    } else {
        max_bytes - remaining
    };

    // Either the line budget ran out, or the byte allowance did. A file that
    // ends exactly on a cap is reported as truncated, which only costs a
    // redundant re-read the first time the view is used.
    let truncated = lines.len() == max_lines || remaining == 0;
    capped(lines, truncated, file_bytes, bytes_read)
}

/// A command's output as lines (#457), decoded as raw text is: lossy
/// UTF-8, one line for each `\n`. `mime` is the command's `output`.
///
/// `align` (#575) is the command's `align` key: the output is read as CSV
/// and shown with its columns lined up, one line for each record. The
/// delimiter comes from `mime`: `text/tab-separated-values` aligns on
/// tabs, anything else on commas.
pub(crate) fn command_output(output: Vec<u8>, mime: Option<&str>, align: bool) -> Contents {
    if align {
        let delimiter = crate::csv_fmt::delimiter_for_mime(mime);
        let text = String::from_utf8_lossy(&output);
        return Contents {
            lines: Arc::new(Lines::from(crate::csv_fmt::align(
                &text,
                delimiter,
                crate::csv_fmt::SAMPLE_RECORDS,
            ))),
            text: true,
            mime: mime.map(str::to_string),
            bytes: output.len() as u64,
            ..Contents::default()
        };
    }
    Contents {
        bytes: output.len() as u64,
        lines: Arc::new(Lines::from_bytes(output)),
        text: true,
        mime: mime.map(str::to_string),
        ..Contents::default()
    }
}

/// A spooled command's output (#573), before its first line: the app
/// follows the spool for them. An aligned command shows its lines as they
/// come, not aligned: the columns of a spool are not known up front.
pub(crate) fn spooled(mime: Option<&str>) -> Contents {
    Contents {
        text: true,
        mime: mime.map(str::to_string),
        ..Contents::default()
    }
}

/// The lines of a raw read re-flowed as an aligned CSV table (#575): one
/// line for each record, columns padded into line.
///
/// Anything that is not the file's own text is returned as it came: a hex
/// dump, a directory, a message standing in for a file. A preview cut
/// mid-record shows that record's fields so far, as it does raw.
pub(crate) fn csv_aligned(contents: Contents, delimiter: u8) -> Contents {
    if !contents.text || contents.hex || contents.directory || contents.fallback.is_some() {
        return contents;
    }
    let text = contents.lines.iter().collect::<Vec<_>>().join("\n");
    Contents {
        lines: Arc::new(Lines::from(crate::csv_fmt::align(
            &text,
            delimiter,
            crate::csv_fmt::SAMPLE_RECORDS,
        ))),
        ..contents
    }
}

/// The longest side, in pixels, of a picture the image view keeps (#458).
///
/// A pane on a large display is about 2,000 pixels wide, so a larger
/// picture only costs memory in the cache and time in each draw. A 24 MP
/// photo becomes 2048 × 1365: 8 MiB as RGB, and 30 of them fit the cache.
pub(crate) const MAX_IMAGE_SIDE: u32 = 2048;

/// The most memory a decoder may take for one picture (#458). It refuses
/// a picture past it, so a crafted or a huge file cannot fill the memory.
const MAX_IMAGE_ALLOC: u64 = 512 << 20;

/// `path` decoded as a picture, for the image view (#458).
///
/// # Errors
///
/// Why the file is not a picture this build can decode, for the status line.
///
/// The decoder reads the file as it decodes, so the time it took is the
/// read and the decode together.
pub(crate) fn image_file(path: &Path) -> Result<Contents, String> {
    let reader = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|err| err.to_string())?;
    decode(reader)
}

/// The bytes a command wrote, decoded as a picture (#458).
///
/// # Errors
///
/// As `image_file`.
pub(crate) fn image_bytes(bytes: &[u8]) -> Result<Contents, String> {
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|err| err.to_string())?;
    decode(reader).map(|contents| Contents {
        bytes: bytes.len() as u64,
        ..contents
    })
}

/// Decode, inside the memory limit, and shrink to `MAX_IMAGE_SIDE`.
fn decode<R: std::io::BufRead + std::io::Seek>(
    reader: image::ImageReader<R>,
) -> Result<Contents, String> {
    let started = Instant::now();
    let (mut image, scale) = if reader.format() == Some(image::ImageFormat::Jpeg) {
        decode_jpeg(reader.into_inner())?
    } else {
        (decode_whole(reader)?, 1)
    };
    if image.width().max(image.height()) > MAX_IMAGE_SIDE {
        image = image.resize(
            MAX_IMAGE_SIDE,
            MAX_IMAGE_SIDE,
            image::imageops::FilterType::Triangle,
        );
    }
    Ok(Contents {
        image: Some(Arc::new(image)),
        decoded: Some(Decoded {
            took: started.elapsed(),
            scale,
        }),
        ..Contents::default()
    })
}

/// The picture at its full size, inside the memory limit.
fn decode_whole<R: std::io::BufRead + std::io::Seek>(
    mut reader: image::ImageReader<R>,
) -> Result<image::DynamicImage, String> {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_IMAGE_ALLOC);
    reader.limits(limits);
    reader.decode().map_err(|err| err.to_string())
}

/// A JPEG, decoded at the smallest DCT scale (½, ¼ or ⅛) that keeps its
/// longest side at `MAX_IMAGE_SIDE` or more (#484). A block then becomes
/// fewer pixels as it is decoded, so the full-size picture is never in
/// memory and a scan too large to decode whole still shows.
///
/// A JPEG too small to scale, or one `jpeg-decoder` cannot give as grey
/// or RGB, is decoded whole as before, so its pixels do not change.
///
/// With the picture comes the scale's denominator, 1 for the full size.
fn decode_jpeg<R: std::io::BufRead + std::io::Seek>(
    mut reader: R,
) -> Result<(image::DynamicImage, u32), String> {
    use jpeg_decoder::{CodingProcess, PixelFormat};

    let start = reader.stream_position().map_err(|err| err.to_string())?;
    let mut decoder = jpeg_decoder::Decoder::new(&mut reader);
    let scalable = decoder.read_info().ok().and(decoder.info()).filter(|info| {
        u32::from(info.width.max(info.height)) >= 2 * MAX_IMAGE_SIDE
            && info.coding_process != CodingProcess::Lossless
            && matches!(info.pixel_format, PixelFormat::L8 | PixelFormat::RGB24)
    });
    let Some(info) = scalable else {
        reader
            .seek(std::io::SeekFrom::Start(start))
            .map_err(|err| err.to_string())?;
        let image = decode_whole(image::ImageReader::with_format(
            reader,
            image::ImageFormat::Jpeg,
        ))?;
        return Ok((image, 1));
    };
    // A progressive JPEG keeps its coefficients for the whole picture, two
    // bytes for each sample, at any scale.
    let samples =
        u64::from(info.width) * u64::from(info.height) * info.pixel_format.pixel_bytes() as u64;
    if info.coding_process == CodingProcess::DctProgressive && 2 * samples > MAX_IMAGE_ALLOC {
        return Err("Memory limit exceeded".to_string());
    }
    let side = MAX_IMAGE_SIDE as u16;
    let (width, height) = decoder.scale(side, side).map_err(|err| err.to_string())?;
    decoder.set_max_decoding_buffer_size(MAX_IMAGE_ALLOC as usize);
    let pixels = decoder.decode().map_err(|err| err.to_string())?;
    let (width, height) = (u32::from(width), u32::from(height));
    let image = match info.pixel_format {
        PixelFormat::L8 => image::GrayImage::from_raw(width, height, pixels).map(Into::into),
        _ => image::RgbImage::from_raw(width, height, pixels).map(Into::into),
    };
    let scale = u32::from(info.width).div_ceil(width.max(1));
    image
        .map(|image| (image, scale))
        .ok_or_else(|| "the JPEG decoded to fewer pixels than its size".to_string())
}

/// What a binary file shows: its dump (#242). A binary file asked for as
/// raw has no text to show, so raw fails and the dump is its fallback.
///
/// `preview` is as `read_hex` takes it.
fn binary(path: &Path, preview: Option<u64>) -> Contents {
    let mut contents = read_hex(path, preview);
    contents.fallback = contents.hex.then(|| "binary file".to_string());
    contents
}

/// `path` as a hex dump (#242): whole, up to `hex::MAX_HEX_BYTES`, or no
/// more than `preview` bytes of it.
///
/// A preview cut short is `truncated`, so the rest is read as soon as the
/// view is used, exactly as a text preview's is. Its line count is not an
/// estimate — a dump's length follows from the file's size. A full read that
/// reaches `MAX_HEX_BYTES` is not truncated, since reading again would get no
/// further; it ends with a line that says how much was left out instead.
fn read_hex(path: &Path, preview: Option<u64>) -> Contents {
    let cap = preview.map_or(hex::MAX_HEX_BYTES, |bytes| bytes.min(hex::MAX_HEX_BYTES));
    let dump = match hex::read(path, cap) {
        Ok(dump) => dump,
        // Logged as well as shown, as `read_lines` does (#83).
        Err(err) => return cannot(path, "read as hex", &err),
    };
    let mut lines = dump.lines;
    let (truncated, estimated_lines) = match dump.unread {
        None => (false, None),
        Some(unread) if cap < hex::MAX_HEX_BYTES => {
            let size = cap.saturating_add(unread);
            let stop_line = usize::from(size > hex::MAX_HEX_BYTES);
            let dumped = hex::line_count(size.min(hex::MAX_HEX_BYTES));
            (true, Some(dumped + stop_line))
        }
        Some(unread) => {
            lines.push(hex::stop_line(unread));
            (false, None)
        }
    };
    Contents {
        lines: Arc::new(Lines::from(lines)),
        truncated,
        estimated_lines,
        text: true,
        hex: true,
        bytes: dump.read,
        ..Contents::default()
    }
}

/// A preview's `Contents`, with a line estimate only when it was cut short —
/// there is nothing to estimate about a file that was read whole.
fn capped(lines: Lines, truncated: bool, file_bytes: Option<u64>, bytes_read: u64) -> Contents {
    let estimated_lines = if truncated {
        estimate_lines(file_bytes, bytes_read, lines.len())
    } else {
        None
    };
    Contents {
        lines: Arc::new(lines),
        truncated,
        estimated_lines,
        text: true,
        bytes: bytes_read,
        ..Contents::default()
    }
}

/// Widest a name column grows before long names are allowed to push the
/// metadata out of line on their own row.
///
/// Same trade `MAX_EXPLORER_WIDTH` makes: one pathological 200-character filename
/// would otherwise pad *every* row out to 200 columns and push the size and
/// time off screen for all of them. Capping means that one row misaligns
/// instead of all of them going blank.
const NAME_COLUMN_MAX: usize = 40;

/// Columns a size occupies, right-aligned. The unit changes at 1024, so a
/// value can have four whole digits: `1023.9K`, `1023.9M`, `1023.9G` (#402).
/// Every size below 1000 TiB fits; nothing a listing shows is that large.
const SIZE_COLUMN: usize = 7;

/// `bytes` as something readable at a glance, in the width `SIZE_COLUMN` gives.
///
/// Binary units, since this reports what the filesystem reports. One decimal
/// above 1 KiB: `18.4K` says as much as `18841` in fewer columns, and the
/// exact byte count is not what anyone scans a listing for.
pub(crate) fn format_size(bytes: u64) -> String {
    const UNITS: [(u64, char); 5] = [
        (1 << 40, 'T'),
        (1 << 30, 'G'),
        (1 << 20, 'M'),
        (1 << 10, 'K'),
        (1, 'B'),
    ];
    for (scale, suffix) in UNITS {
        if bytes >= scale {
            return if scale == 1 {
                format!("{bytes}B")
            } else {
                // Truncating rather than rounding, so a listing never claims a
                // file reached the next unit before it did.
                let whole = bytes / scale;
                let tenth = (bytes % scale) * 10 / scale;
                format!("{whole}.{tenth}{suffix}")
            };
        }
    }
    "0B".to_string()
}

/// `time` as a local calendar datetime, or `None` if it cannot be represented.
///
/// Local, not UTC: the logs recon reads carry local timestamps, and a listing
/// disagreeing with the lines inside the files would be its own small bug.
/// `jiff` resolves the zone from the system (`/etc/localtime` on Unix), which
/// is the part that is genuinely hard to get right by hand.
pub(crate) fn format_modified(time: SystemTime) -> Option<String> {
    let zoned = jiff::Zoned::try_from(time).ok()?;
    Some(zoned.strftime("%Y-%m-%d %H:%M").to_string())
}

/// One row: name, then size, then when it changed.
///
/// The metadata sits to the *right* of the name deliberately. The view pane
/// narrows when the explorer is wide, and a row clipped at the pane's edge
/// then loses the time first, the size next, and the name last — which is the
/// priority order this wants, achieved by layout rather than by logic that
/// would need a width the listing does not have when it is built.
///
/// `icon` leads the row when icons are on (#512): the glyph and one space,
/// two columns, inside `name_width`, so the size column stays in line.
pub(crate) fn listing_row(entry: &Entry, name_width: usize, icon: Option<char>) -> String {
    let size = entry.size.map_or_else(|| "-".to_string(), format_size);
    let modified = entry.modified.and_then(format_modified).unwrap_or_default();
    // Padded by hand rather than with `{:<name_width$}`, which counts `char`s.
    // `name_width` is terminal columns, so a CJK name would otherwise be padded
    // as though its ideographs were one column each and push its own size
    // column one place right per glyph (#97).
    let mut name = icon.map(|glyph| format!("{glyph} ")).unwrap_or_default();
    name.push_str(&entry.display());
    let pad = " ".repeat(name_width.saturating_sub(UnicodeWidthStr::width(name.as_str())));
    format!("{name}{pad}  {size:>SIZE_COLUMN$}  {modified}")
        .trim_end()
        .to_string()
}

/// A directory rendered as its contents, bounded by `max_lines`.
///
/// The view is the widest pane on screen and was spending all of it on the
/// word `<directory>`. Listing what is actually there turns a selected
/// directory into a look-ahead — and `l` on that selection makes the listing
/// the explorer's own, which is what stops it being a navigable-looking list
/// that cannot be navigated.
///
/// `..` is absent deliberately: it is the explorer's way back out, and there
/// is nothing here that could act on it.
pub(crate) fn directory_listing(
    path: &Path,
    max_lines: usize,
    icons: crate::filetype::Icons,
) -> Contents {
    let entries = match crate::widgets::explorer::sorted_entries(path) {
        Ok(entries) => entries,
        // Same shape as an unreadable file: say why, verbatim from the OS.
        // Worded distinctly from the explorer's own "cannot list" (#83, in
        // explorer.rs): that is a different subsystem failing at the same
        // directory, and a reader of the log should be able to tell them
        // apart rather than seeing two identical lines.
        Err(err) => {
            log::warn!("cannot show the listing for {}: {err}", path.display());
            return Contents {
                directory: true,
                ..Contents::message(format!("<{err}>"))
            };
        }
    };
    if entries.is_empty() {
        return Contents {
            directory: true,
            ..Contents::message(EMPTY_DIRECTORY_MESSAGE.to_string())
        };
    }
    let total = entries.len();
    let shown = &entries[..entries.len().min(max_lines)];
    // Padded to the longest name actually on screen, so the columns line up
    // without every listing being as wide as the widest possible name.
    // The icon and its space are part of the name column: the same two
    // columns on every row when icons are on, none when they are off.
    let prefix = if icons == crate::filetype::Icons::Off {
        0
    } else {
        crate::filetype::ICON_COLUMNS
    };
    let name_width = shown
        .iter()
        .map(|entry| prefix + UnicodeWidthStr::width(entry.display().as_str()))
        .max()
        .unwrap_or(0)
        .min(NAME_COLUMN_MAX);
    let (lines, icon_colours): (Vec<String>, Vec<Option<Color>>) = shown
        .iter()
        .map(|entry| {
            let icon = icons.of(entry);
            let row = listing_row(entry, name_width, icon.map(|icon| icon.glyph));
            (row, icon.and_then(|icon| icon.colour))
        })
        .unzip();
    // With icons off every colour is `None`: keep none, so the view has
    // nothing to walk.
    let icon_colours = if prefix == 0 {
        Vec::new()
    } else {
        icon_colours
    };
    let truncated = total > lines.len();
    Contents {
        lines: Arc::new(Lines::from(lines)),
        icon_colours: Arc::new(icon_colours),
        directory: true,
        truncated,
        // Unlike a file, the real count is known exactly rather than scaled
        // from a sample — there is no guessing to do.
        estimated_lines: truncated.then_some(total),
        ..Contents::default()
    }
}

/// How many lines a file of `file_bytes` probably holds, given that its first
/// `bytes_read` bytes held `lines_read` lines.
///
/// Scaling the sample's bytes-per-line up to the whole file is a guess, but a
/// cheap one — the alternative is reading the file to count its newlines,
/// which is exactly the unbounded work a preview exists to avoid. It only
/// has to be right to the *digit*, since all it feeds is a gutter width, so
/// being off by 10% costs nothing and being off by 10x costs one redraw: the
/// same redraw as having made no estimate at all.
///
/// `None` when there is nothing to scale from — no readable size, an empty
/// read, or a preview that consumed no bytes.
fn estimate_lines(file_bytes: Option<u64>, bytes_read: u64, lines_read: usize) -> Option<usize> {
    let file_bytes = file_bytes?;
    if bytes_read == 0 || lines_read == 0 {
        return None;
    }
    // u128: `file_bytes` is a real file size and `lines_read` is at most
    // PREVIEW_LINES, but their product still overflows u64 on a file above
    // ~37 PiB. Cheap to rule out rather than reason about.
    let estimate = (u128::from(file_bytes) * lines_read as u128).div_ceil(u128::from(bytes_read));
    Some(usize::try_from(estimate).unwrap_or(usize::MAX))
}

/// What the head of `path` says: whether it has a NUL, the check that
/// picks the built-in binary row, and the file's MIME type, which a mime
/// row asks for (#465) and the title shows (#467). A file that cannot be
/// read has an empty head; its read says why.
pub(crate) fn head(path: &Path) -> Head {
    document::refuse_unreadable(path)
        .and_then(|()| File::open(path))
        .and_then(|mut file| sniff(&mut file))
        .map(|(verdict, bytes)| Head {
            binary: verdict == Sniff::Binary,
            mime: Some(crate::mime::of(path, &bytes, verdict == Sniff::Binary)),
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{fixture_dir, fixture_file};

    const MACH_O: Option<&str> = Some("application/x-mach-binary");

    #[test]
    fn the_head_of_a_mach_o_file_names_its_type() {
        let thin = fixture_file(
            "read_head_thin.bin",
            &[0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0x00, 0x00, 0x01, 0, 0, 0, 0],
        );
        let fat = fixture_file(
            "read_head_fat.bin",
            &[0xca, 0xfe, 0xba, 0xbe, 0x00, 0x00, 0x00, 0x02, 0, 0, 0, 0],
        );
        assert_eq!(head(&thin).mime, MACH_O);
        assert!(head(&thin).binary);
        assert_eq!(head(&fat).mime, MACH_O);
    }

    #[test]
    fn a_java_class_file_is_not_a_fat_mach_o_file() {
        let class = fixture_file(
            "read_head_class.bin",
            &[0xca, 0xfe, 0xba, 0xbe, 0x00, 0x00, 0x00, 0x41, 0, 0, 0, 0],
        );
        assert_eq!(head(&class).mime, Some("application/java"));
    }

    /// A text file has no magic bytes, so its type comes from its name, and
    /// with no known name it is plain text (#467).
    #[test]
    fn a_text_file_is_typed_by_its_extension_and_is_not_binary() {
        let rust = fixture_file("read_head_main.rs", b"fn main() {}\n");
        let readme = fixture_file("read_head_README", b"hello\n");
        assert_eq!(head(&rust).mime, Some("text/x-rust"));
        assert!(!head(&rust).binary);
        assert_eq!(head(&readme).mime, Some("text/plain"));
    }

    /// The type the head names is the type a `mime =` row matches: a row
    /// for `text/x-rust` shows a Rust file as hex, with no glob (#467).
    #[test]
    fn a_mime_row_matches_a_text_file_by_the_type_its_head_names() {
        use crate::views::{FileType, View, cycle::Table};
        let rust = fixture_file("read_head_row.rs", b"fn main() {}\n");
        let readme = fixture_file("read_head_row_README", b"hello\n");
        let table = Table::new(&[
            FileType::with_views("*", &[View::Hex]).matching_mime(None, "text/x-rust"),
            FileType::with_views("*", &[View::Image]).matching_mime(None, "text/plain"),
        ]);
        let views = |path: &Path| table.views(table.row_for(path, || head(path)));
        assert_eq!(views(&rust), [View::Hex]);
        assert_eq!(views(&readme), [View::Image]);
    }

    #[test]
    fn a_file_that_cannot_be_read_has_an_empty_head() {
        assert_eq!(head(Path::new("/no/such/file")), Head::default());
    }

    /// A link to nothing says what it pointed at, and then the OS's own words
    /// (#404). The pane used to show only `<No such file or directory (os error
    /// 2)>`, which told you the read failed but not that the row was a link at
    /// all, nor where it pointed.
    #[cfg(unix)]
    #[test]
    fn a_broken_symlink_names_the_target_it_cannot_find() {
        let dir = fixture_dir("read_broken_link");
        std::os::unix::fs::symlink("nowhere.log", dir.join("gone.log")).expect("ln");
        let link = dir.join("gone.log");

        let preview = read_preview_with_caps(&link, 24, MAX_PREVIEW_BYTES, View::Raw);
        assert_eq!(preview.lines.line(0), "broken symlink to nowhere.log");
        assert_eq!(
            preview.lines.line(1),
            "No such file or directory (os error 2)",
            "the OS's words follow, verbatim"
        );
        assert_eq!(preview.lines.len(), 2, "nothing else is invented");
        assert!(
            !preview.shows_the_file(),
            "it is still a message in place of the file"
        );

        let whole = read_lines(&link, View::Raw, 0);
        assert_eq!(whole.lines.line(0), "broken symlink to nowhere.log");
        assert_eq!(whole.lines.line(1), preview.lines.line(1));
    }

    /// The two lines are for a link, whose extra fact — where it pointed — is
    /// exactly what the OS cannot say. Any other failure keeps the single
    /// `<{err}>` line the pane has always shown (#404).
    #[test]
    fn a_missing_file_keeps_the_plain_error_line() {
        let contents = read_preview_with_caps(
            Path::new("/no/such/file-at-all"),
            24,
            MAX_PREVIEW_BYTES,
            View::Raw,
        );
        assert_eq!(contents.lines.len(), 1);
        assert!(
            contents.lines.line(0).starts_with('<'),
            "not the link form: {}",
            contents.lines.line(0)
        );
    }

    /// The widest size below a change of unit is `1023.9K`: the unit changes
    /// at 1024, not 1000. Its row must put the time where every other row
    /// does (#402).
    #[test]
    fn the_time_column_aligns_for_the_widest_size() {
        use crate::widgets::explorer::{Kind, Match};
        let sized = |size: u64| Entry {
            name: "a.log".into(),
            kind: Kind::Plain,
            size: Some(size),
            modified: Some(SystemTime::UNIX_EPOCH),
            matched: Match::Unknown,
        };
        let time_at = |row: &str| row.rfind(' ').expect("a row has a time");

        let widest = listing_row(&sized(1_048_575), 8, None);
        let small = listing_row(&sized(1), 8, None);

        assert!(widest.contains("1023.9K"), "{widest:?}");
        assert_eq!(time_at(&widest), time_at(&small), "\n{widest:?}\n{small:?}");
    }

    /// Without a `T`, 10 TiB is `10240.0G`, one column wider than the size
    /// column (#402).
    #[test]
    fn ten_tebibytes_is_given_in_t() {
        assert_eq!(format_size(10 << 40), "10.0T");
        assert_eq!(format_size((1 << 40) - 1), "1023.9G");
    }
}

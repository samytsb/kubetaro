//! Reads an archive of `tar` as it arrives: the small part of the format that `tar -cf -`
//! writes in an image (GNU tar, BusyBox, and the POSIX form with its longer headers).
//!
//! An archive is a run of blocks of 512 bytes: a header, the content of the entry filled up
//! to a whole block, the next header, and blocks of zeros at the end. A name too long for a
//! header comes before it, as an entry of its own (`L` and `K` of GNU, `x` of POSIX).
//!
//! Nothing is trusted: each header carries a checksum that is checked, a number that does
//! not read is an error, and a name is given as it is written. What a name may do is decided
//! by who writes the files ([`super::save`]).

/// The size of a block.
const BLOCK: usize = 512;

/// The longest name, or set of names, that comes before its header.
const MAX_LONG: u64 = 64 * 1024;

/// What an entry is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Kind {
    /// A folder.
    Folder,
    /// A file; its content follows.
    File,
    /// Another name of a file of the archive.
    SameAs(Vec<u8>),
    /// A symbolic link, and where it says it leads.
    Link(Vec<u8>),
    /// A device, a pipe, or something this reader does not know.
    Special,
}

/// The header of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    /// Its name, as the archive writes it.
    pub(super) name: Vec<u8>,
    /// What it is.
    pub(super) kind: Kind,
    /// The bytes of its content.
    pub(super) size: u64,
}

/// Who gets the entries, in their order.
pub(super) trait Sink {
    /// Why it stops.
    type Error;
    /// An entry starts.
    fn entry(&mut self, entry: Entry) -> Result<(), Self::Error>;
    /// Bytes of the file that started last.
    fn content(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;
}

/// Why the reading stopped.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Stop<E> {
    /// It is not an archive, or one that this reader does not know.
    Unreadable,
    /// The sink wanted no more.
    Sink(E),
}

/// What the content being read is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Content {
    /// The sink.
    File,
    /// Nobody.
    Nothing,
    /// The name of the next entry (GNU `L`).
    Name,
    /// The target of the next entry (GNU `K`).
    Target,
    /// The fields of the next entry (POSIX `x`).
    Fields,
}

/// The fields that come before the header they are for.
#[derive(Default)]
struct Ahead {
    name: Option<Vec<u8>>,
    target: Option<Vec<u8>>,
    size: Option<u64>,
    /// A file with holes, in a form this reader does not know.
    holes: bool,
}

/// The reader.
pub(super) struct Reader {
    /// The header being filled.
    block: [u8; BLOCK],
    filled: usize,
    /// The bytes left of a content, then those that fill its last block.
    left: u64,
    padding: usize,
    content: Content,
    /// A content that is kept: a long name, the fields of an entry.
    long: Vec<u8>,
    ahead: Ahead,
    ended: bool,
}

impl Reader {
    pub(super) fn new() -> Reader {
        Reader {
            block: [0; BLOCK],
            filled: 0,
            left: 0,
            padding: 0,
            content: Content::Nothing,
            long: Vec::new(),
            ahead: Ahead::default(),
            ended: false,
        }
    }

    /// Whether the end of the archive was read: without it the archive was cut.
    pub(super) fn ended(&self) -> bool {
        self.ended
    }

    /// Reads the next bytes of the archive.
    pub(super) fn read<S: Sink>(
        &mut self,
        mut bytes: &[u8],
        sink: &mut S,
    ) -> Result<(), Stop<S::Error>> {
        while !bytes.is_empty() && !self.ended {
            if self.left > 0 {
                let most = usize::try_from(self.left).unwrap_or(usize::MAX);
                let (now, rest) = bytes.split_at(bytes.len().min(most));
                bytes = rest;
                self.left -= now.len() as u64;
                match self.content {
                    Content::File => sink.content(now).map_err(Stop::Sink)?,
                    Content::Nothing => {}
                    _ => self.long.extend_from_slice(now),
                }
                if self.left == 0 {
                    self.end_content().ok_or(Stop::Unreadable)?;
                }
            } else if self.padding > 0 {
                let skipped = bytes.len().min(self.padding);
                bytes = &bytes[skipped..];
                self.padding -= skipped;
            } else {
                let taken = bytes.len().min(BLOCK - self.filled);
                self.block[self.filled..self.filled + taken].copy_from_slice(&bytes[..taken]);
                self.filled += taken;
                bytes = &bytes[taken..];
                if self.filled == BLOCK {
                    self.filled = 0;
                    if let Some(entry) = self.header().ok_or(Stop::Unreadable)? {
                        sink.entry(entry).map_err(Stop::Sink)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Reads the header in the block; `Some(None)` when it is not the one of an entry.
    fn header(&mut self) -> Option<Option<Entry>> {
        if self.block.iter().all(|byte| *byte == 0) {
            self.ended = true;
            return Some(None);
        }
        if !checked(&self.block) {
            return None;
        }
        let letter = self.block[156];
        let size = number(&self.block[124..136])?;
        // A name or fields for the next header.
        let content = match letter {
            b'L' => Some(Content::Name),
            b'K' => Some(Content::Target),
            b'x' => Some(Content::Fields),
            // Fields for every entry that follows: none is one this reader needs.
            b'g' => Some(Content::Nothing),
            _ => None,
        };
        if let Some(content) = content {
            if size > MAX_LONG {
                return None;
            }
            self.long.clear();
            self.start(content, size);
            if size == 0 {
                self.end_content()?;
            }
            return Some(None);
        }
        let ahead = std::mem::take(&mut self.ahead);
        let name = ahead.name.unwrap_or_else(|| name_of(&self.block));
        let target = || {
            ahead
                .target
                .clone()
                .unwrap_or_else(|| text(&self.block[157..257]).to_vec())
        };
        let kind = match letter {
            // An old archive writes a folder as a file whose name ends with a slash.
            b'0' | 0 | b'7' if name.ends_with(b"/") => Kind::Folder,
            b'0' | 0 | b'7' if ahead.holes => Kind::Special,
            b'0' | 0 | b'7' => Kind::File,
            b'1' => Kind::SameAs(target()),
            b'2' => Kind::Link(target()),
            b'5' => Kind::Folder,
            // Blocks of a file with holes may follow its header: where the next one starts
            // is not known. `tar` writes them only when asked to (`-S`).
            b'S' => return None,
            _ => Kind::Special,
        };
        // The others have no content, whatever their header says.
        let size = match letter {
            b'1'..=b'6' => 0,
            _ => ahead.size.unwrap_or(size),
        };
        let content = if kind == Kind::File {
            Content::File
        } else {
            Content::Nothing
        };
        self.start(content, size);
        Some(Some(Entry { name, kind, size }))
    }

    fn start(&mut self, content: Content, size: u64) {
        self.content = content;
        self.left = size;
        let over = (size % BLOCK as u64) as usize;
        self.padding = if over == 0 { 0 } else { BLOCK - over };
    }

    /// A content was read whole: what was kept of it is for the next header.
    fn end_content(&mut self) -> Option<()> {
        match self.content {
            Content::Name => self.ahead.name = Some(text(&self.long).to_vec()),
            Content::Target => self.ahead.target = Some(text(&self.long).to_vec()),
            Content::Fields => fields(&self.long, &mut self.ahead)?,
            Content::File | Content::Nothing => {}
        }
        Some(())
    }
}

/// Whether the checksum of a header is right: the sum of its bytes, its own field counted
/// as spaces.
fn checked(block: &[u8; BLOCK]) -> bool {
    let sum: u64 = block
        .iter()
        .enumerate()
        .map(|(at, byte)| match at {
            148..156 => u64::from(b' '),
            _ => u64::from(*byte),
        })
        .sum();
    number(&block[148..156]) == Some(sum)
}

/// A number of a header: octal digits, or for a large one its bytes after a first one
/// of `0x80`.
fn number(field: &[u8]) -> Option<u64> {
    if field.first() == Some(&0x80) {
        return field[1..].iter().try_fold(0u64, |number, byte| {
            Some(number.checked_mul(256)? | u64::from(*byte))
        });
    }
    let digits = text(field).trim_ascii();
    if digits.is_empty() {
        return Some(0);
    }
    digits.iter().try_fold(0u64, |number, byte| match byte {
        b'0'..=b'7' => Some(number.checked_mul(8)? | u64::from(byte - b'0')),
        _ => None,
    })
}

/// A field up to its first NUL.
fn text(field: &[u8]) -> &[u8] {
    field.split(|byte| *byte == 0).next().unwrap_or_default()
}

/// The name a header holds: in POSIX archives its start is in a second field.
fn name_of(block: &[u8; BLOCK]) -> Vec<u8> {
    let name = text(&block[..100]);
    let start = text(&block[345..500]);
    // GNU keeps other things there, and says so with a space.
    if &block[257..263] == b"ustar\0" && !start.is_empty() {
        return [start, b"/", name].concat();
    }
    name.to_vec()
}

/// The fields of POSIX: `<length> <name>=<value>\n`, the length counting all of it.
fn fields(mut long: &[u8], ahead: &mut Ahead) -> Option<()> {
    while !long.is_empty() {
        let space = long.iter().position(|byte| *byte == b' ')?;
        let length: usize = std::str::from_utf8(&long[..space]).ok()?.parse().ok()?;
        let field = long.get(space + 1..length)?.strip_suffix(b"\n")?;
        long = &long[length..];
        let equal = field.iter().position(|byte| *byte == b'=')?;
        let (name, value) = (&field[..equal], &field[equal + 1..]);
        match name {
            b"path" => ahead.name = Some(value.to_vec()),
            b"linkpath" => ahead.target = Some(value.to_vec()),
            b"size" => ahead.size = Some(std::str::from_utf8(value).ok()?.parse().ok()?),
            name if name.starts_with(b"GNU.sparse.") => ahead.holes = true,
            _ => {}
        }
    }
    Some(())
}

/// Archives for the tests: what `tar` writes, and what it would never write.
#[cfg(any(test, feature = "testkit"))]
pub mod build {
    use super::BLOCK;

    /// The header of an entry, in the form of GNU.
    pub fn header(name: &[u8], letter: u8, target: &[u8], size: u64) -> Vec<u8> {
        let mut block = vec![0; BLOCK];
        let mut put = |at: usize, text: &[u8]| block[at..at + text.len()].copy_from_slice(text);
        put(0, &name[..name.len().min(100)]);
        put(100, b"0000644\0");
        put(108, b"0000000\0");
        put(116, b"0000000\0");
        put(124, format!("{size:011o}\0").as_bytes());
        put(136, b"00000000000\0");
        put(148, b"        ");
        put(156, &[letter]);
        put(157, &target[..target.len().min(100)]);
        put(257, b"ustar  \0");
        let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
        block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        block
    }

    /// An entry with its content; a name too long for a header comes before it.
    pub fn entry(name: &[u8], letter: u8, target: &[u8], content: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (long, before) in [(name, b'L'), (target, b'K')] {
            if long.len() > 100 {
                let text = [long, b"\0"].concat();
                bytes.extend(entry(b"././@LongLink", before, b"", &text));
            }
        }
        bytes.extend(header(name, letter, target, content.len() as u64));
        bytes.extend(content);
        bytes.resize(bytes.len().next_multiple_of(BLOCK), 0);
        bytes
    }

    /// A file.
    pub fn file(name: &str, content: &[u8]) -> Vec<u8> {
        entry(name.as_bytes(), b'0', b"", content)
    }

    /// A folder.
    pub fn folder(name: &str) -> Vec<u8> {
        entry(name.as_bytes(), b'5', b"", b"")
    }

    /// A symbolic link.
    pub fn link(name: &str, target: &str) -> Vec<u8> {
        entry(name.as_bytes(), b'2', target.as_bytes(), b"")
    }

    /// Another name of a file.
    pub fn same_as(name: &str, target: &str) -> Vec<u8> {
        entry(name.as_bytes(), b'1', target.as_bytes(), b"")
    }

    /// The whole archive of `entries`, with its end.
    pub fn archive(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = entries.concat();
        bytes.extend([0; BLOCK * 2]);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything read, as text.
    #[derive(Default)]
    struct Seen(Vec<String>);

    impl Sink for Seen {
        type Error = ();

        fn entry(&mut self, entry: Entry) -> Result<(), ()> {
            let name = String::from_utf8_lossy(&entry.name).into_owned();
            let kind = match entry.kind {
                Kind::Folder => String::from("folder"),
                Kind::File => format!("file {}", entry.size),
                Kind::SameAs(target) => format!("same as {}", String::from_utf8_lossy(&target)),
                Kind::Link(target) => format!("link to {}", String::from_utf8_lossy(&target)),
                Kind::Special => String::from("special"),
            };
            self.0.push(format!("{name}: {kind}"));
            Ok(())
        }

        fn content(&mut self, bytes: &[u8]) -> Result<(), ()> {
            let last = self.0.last_mut().ok_or(())?;
            last.push_str(&format!("[{}]", String::from_utf8_lossy(bytes)));
            Ok(())
        }
    }

    fn read(bytes: &[u8], piece: usize) -> (Result<(), Stop<()>>, Vec<String>, bool) {
        let (mut reader, mut seen) = (Reader::new(), Seen::default());
        let result = bytes
            .chunks(piece)
            .try_for_each(|piece| reader.read(piece, &mut seen));
        (result, seen.0, reader.ended())
    }

    /// A header of POSIX, `edit` applied before its checksum.
    fn posix(name: &[u8], letter: u8, size: u64, edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
        let mut block = build::header(name, letter, b"", size);
        block[257..265].copy_from_slice(b"ustar\x0000");
        edit(&mut block);
        block[148..156].copy_from_slice(b"        ");
        let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
        block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        block
    }

    #[test]
    fn an_archive_reads_the_same_whatever_the_pieces_it_comes_in() {
        let long = format!("./{}/{}", "d".repeat(90), "f".repeat(90));
        let bytes = build::archive(&[
            build::folder("./"),
            build::file("./a b", b"one"),
            build::file("./empty", b""),
            build::file(&long, b"two"),
            build::link("./l", "a b"),
            build::same_as("./h", "./a b"),
            build::entry(b"./p", b'6', b"", b""),
        ]);
        let expected = [
            String::from("./: folder"),
            String::from("./a b: file 3[one]"),
            String::from("./empty: file 0"),
            format!("{long}: file 3[two]"),
            String::from("./l: link to a b"),
            String::from("./h: same as ./a b"),
            String::from("./p: special"),
        ];
        assert_eq!(read(&bytes, bytes.len()), (Ok(()), expected.to_vec(), true));
        // One byte at a time: the contents come in more pieces, nothing else changes.
        let (result, seen, ended) = read(&bytes, 1);
        let joined: Vec<String> = seen.iter().map(|line| line.replace("][", "")).collect();
        assert_eq!((result, joined, ended), (Ok(()), expected.to_vec(), true));
    }

    #[test]
    fn the_longer_headers_of_posix_are_read() {
        let field = |name: &str, value: &str| {
            let body = format!(" {name}={value}\n");
            // The length counts its own digits.
            let length = (body.len()..)
                .find(|length| length.to_string().len() + body.len() == *length)
                .expect("a length");
            format!("{length}{body}")
        };
        let fields = [
            field("mtime", "1766600000.5"),
            field("path", "./é\nx"),
            field("size", "3"),
        ]
        .concat();
        let mut bytes = posix(b"PaxHeaders/x", b'x', fields.len() as u64, |_| {});
        bytes.extend(fields.as_bytes());
        bytes.resize(bytes.len().next_multiple_of(BLOCK), 0);
        bytes.extend(posix(b"cut", b'0', 0, |_| {}));
        bytes.extend(b"abc");
        bytes.resize(bytes.len().next_multiple_of(BLOCK), 0);
        // The start of a name in its second field, and a size in bytes and not in digits.
        bytes.extend(posix(b"name", b'0', 0, |block| {
            block[345..350].copy_from_slice(b"./dir");
            block[124..136].copy_from_slice(&[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);
        }));
        bytes.extend(b"xy");
        bytes.resize(bytes.len().next_multiple_of(BLOCK) + BLOCK, 0);
        let expected = ["./é\nx: file 3[abc]", "./dir/name: file 2[xy]"].map(String::from);
        assert_eq!(read(&bytes, bytes.len()), (Ok(()), expected.to_vec(), true));
    }

    #[test]
    fn what_is_not_an_archive_is_refused() {
        let mut broken = build::archive(&[build::file("./a", b"one")]);
        broken[0] = b'x';
        let mut signed = build::header(b"./a", b'0', b"", 3);
        signed[124] = b'-';
        let huge = build::header(b"././@LongLink", b'L', b"", MAX_LONG + 1);
        let holes = build::header(b"./a", b'S', b"", 3);
        let page = b"tar: can't open '.': Permission denied\n".repeat(20);
        for bytes in [broken, signed, huge, holes, page] {
            assert_eq!(read(&bytes, bytes.len()).0, Err(Stop::Unreadable));
        }
    }

    #[test]
    fn an_archive_that_was_cut_has_no_end() {
        let whole = build::archive(&[build::file("./a", b"one"), build::file("./b", b"two")]);
        for length in [0, 100, 512, 514, 1_024, 1_500, 2_048] {
            let (result, _, ended) = read(&whole[..length], 512);
            assert_eq!((result, ended), (Ok(()), false), "{length}");
        }
        assert!(read(&whole, 512).2);
    }
}

//! Reads what [`super::scripts::LIST`] writes.

use kd_api::pod_files::{FileEntry, FileKind, Folder, LinkTo};

use std::collections::HashMap;

/// The bits of a mode that say what an entry is.
const KIND_BITS: u32 = 0o170_000;
const FOLDER: u32 = 0o040_000;
const FILE: u32 = 0o100_000;
const LINK: u32 = 0o120_000;

/// What `stat` writes for an owner without a name.
const NO_NAME: &[u8] = b"UNKNOWN";

/// One line of `stat`.
struct Stat<'a> {
    mode: u32,
    size: u64,
    modified: i64,
    owner: String,
    group: String,
    name: &'a [u8],
}

/// The folder a listing describes; `None` when it is not whole, or not a listing.
pub(super) fn read(output: &[u8]) -> Option<Folder> {
    // Every part ends with a NUL: nothing comes after the last one.
    let parts = output.strip_suffix(b"\0")?;
    let mut found: Vec<Stat<'_>> = Vec::new();
    let mut targets: HashMap<&[u8], String> = HashMap::new();
    let mut leads: HashMap<&[u8], LinkTo> = HashMap::new();
    let mut link: Option<&[u8]> = None;
    let mut end = None;
    for part in parts.split(|byte| *byte == 0) {
        // Something after the end.
        if end.is_some() {
            return None;
        }
        let (letter, content) = part.split_first()?;
        match letter {
            b'S' => found.extend(stats(content)?),
            b'N' => link = Some(content.strip_prefix(b"./")?),
            b'T' => {
                let target = content.strip_suffix(b"\n").unwrap_or(content);
                targets.insert(link.take()?, String::from_utf8_lossy(target).into_owned());
            }
            b'L' => leads.extend(stats(content)?.into_iter().map(|stat| {
                let to = match stat.mode & KIND_BITS {
                    FOLDER => LinkTo::Folder,
                    FILE => LinkTo::File { size: stat.size },
                    _ => LinkTo::Special,
                };
                (stat.name, to)
            })),
            b'E' => match content {
                [more, writable, tar] => {
                    end = Some([*more, *writable, *tar].map(|bit| bit == b'1'))
                }
                _ => return None,
            },
            _ => return None,
        }
    }
    let [more, writable, tar] = end?;
    let mut entries: Vec<FileEntry> = found
        .into_iter()
        .map(|stat| {
            let kind = match stat.mode & KIND_BITS {
                FOLDER => FileKind::Folder,
                FILE => FileKind::File,
                LINK => FileKind::Link {
                    target: targets.remove(stat.name).unwrap_or_default(),
                    to: leads.get(stat.name).copied().unwrap_or(LinkTo::Nothing),
                },
                _ => FileKind::Special,
            };
            FileEntry {
                exact: std::str::from_utf8(stat.name).is_ok(),
                name: String::from_utf8_lossy(stat.name).into_owned(),
                kind,
                size: stat.size,
                modified: stat.modified.saturating_mul(1_000),
                owner: stat.owner,
                group: stat.group,
                mode: stat.mode & 0o7777,
            }
        })
        .collect();
    entries.sort_by_cached_key(|entry| {
        (
            !entry.opens(),
            entry.name.to_lowercase(),
            entry.name.clone(),
        )
    });
    Some(Folder {
        entries,
        more,
        writable,
        tar,
    })
}

/// The lines of `stat`: `/mode/size/time/uid/gid/user/group/./name`, each up to the `/` that
/// starts the next one.
fn stats(mut text: &[u8]) -> Option<Vec<Stat<'_>>> {
    let mut read = Vec::new();
    while !text.is_empty() {
        text = text.strip_prefix(b"/")?;
        let mut field = || {
            let end = text.iter().position(|byte| *byte == b'/')?;
            let (field, rest) = text.split_at(end);
            text = &rest[1..];
            Some(field)
        };
        let [mode, size, modified, uid, gid, user, group, here] = [
            field()?,
            field()?,
            field()?,
            field()?,
            field()?,
            field()?,
            field()?,
            field()?,
        ];
        if here != b"." {
            return None;
        }
        let end = text
            .iter()
            .position(|byte| *byte == b'/')
            .unwrap_or(text.len());
        let (line, rest) = text.split_at(end);
        text = rest;
        read.push(Stat {
            mode: u32::from_str_radix(std::str::from_utf8(mode).ok()?, 16).ok()?,
            size: number(size)?,
            modified: number(modified)?,
            owner: account(user, uid),
            group: account(group, gid),
            name: line.strip_suffix(b"\n")?,
        });
    }
    Some(read)
}

fn number<N: std::str::FromStr>(text: &[u8]) -> Option<N> {
    std::str::from_utf8(text).ok()?.parse().ok()
}

/// The name of an account, or its number when the image gives it none.
fn account(name: &[u8], id: &[u8]) -> String {
    let shown = if name.is_empty() || name == NO_NAME {
        id
    } else {
        name
    };
    String::from_utf8_lossy(shown).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mounted_secret_reads_as_the_kubelet_lays_it() {
        // The kubelet writes the keys in a dated folder, and links to them.
        let output = b"S/41ed/60/1766600000/0/0/root/root/./..2026_12_25\n\
/a1ff/12/1766600000/0/0/root/root/./..data\n\
/a1ff/14/1766600000/0/0/root/root/./tls.crt\n\0\
N./..data\0T..2026_12_25\n\0N./tls.crt\0T..data/tls.crt\n\0\
L/41ed/60/1766600000/0/0/root/root/./..2026_12_25\n\
/41ed/60/1766600000/0/0/root/root/./..data\n\
/81a4/1204/1766600000/0/0/root/root/./tls.crt\n\0\
E001\0";
        let folder = read(output).expect("a folder");
        let names: Vec<&str> = folder.entries.iter().map(|entry| &*entry.name).collect();
        assert_eq!(names, ["..2026_12_25", "..data", "tls.crt"]);
        assert!(folder.entries[1].opens());
        assert_eq!(folder.entries[2].file_size(), Some(1_204));
        assert_eq!(folder.entries[2].modified, 1_766_600_000_000);
        assert!(
            folder.entries[2].kind
                == FileKind::Link {
                    target: String::from("..data/tls.crt"),
                    to: LinkTo::File { size: 1_204 },
                }
        );
        assert_eq!(
            (folder.more, folder.writable, folder.tar),
            (false, false, true)
        );
    }

    #[test]
    fn any_name_is_read_whole() {
        // A new line and what looks like the next line, a leading dash, spaces, quotes, a
        // name that is not UTF-8, an owner without a name.
        let output = b"S/81a4/1/2/3/4/UNKNOWN//./two\nlines 81a4\n\
/81a4/1/2/0/0/root/root/./-rf\n\
/81a4/1/2/0/0/root/root/./a 'b' \"c\" $(id)\n\
/81a4/1/2/0/0/root/root/./caf\xe9\n\0E110\0";
        let folder = read(output).expect("a folder");
        let names: Vec<&str> = folder.entries.iter().map(|entry| &*entry.name).collect();
        assert_eq!(
            names,
            ["-rf", "a 'b' \"c\" $(id)", "caf\u{fffd}", "two\nlines 81a4"]
        );
        assert_eq!(folder.entries[2].file_size(), Some(1));
        assert!(!folder.entries[2].exact);
        let lines = &folder.entries[3];
        assert_eq!((&*lines.owner, &*lines.group), ("3", "4"));
        assert_eq!(
            (folder.more, folder.writable, folder.tar),
            (true, true, false)
        );
    }

    #[test]
    fn a_link_to_nothing_and_a_special_file_are_neither_opened_nor_copied() {
        let output = b"S/a1ff/4/2/0/0/root/root/./gone\n/21b6/0/2/0/0/root/tty/./null\n\0\
N./gone\0Taway\n\0L/21b6/0/2/0/0/root/tty/./null\n\0E011\0";
        let folder = read(output).expect("a folder");
        for entry in &folder.entries {
            assert!(!entry.opens() && entry.file_size().is_none());
        }
    }

    #[test]
    fn an_empty_folder_is_not_a_listing_cut_short() {
        assert_eq!(read(b"E011\0").map(|folder| folder.entries.len()), Some(0));
        for cut in [
            &b""[..],
            b"\0",
            b"S/81a4/1/2/0/0/root/root/./a\n\0",
            b"S/81a4/1/2/0/0/root\0E011\0",
            b"S/81a4/1/2/0/0/root/root/up/a\n\0E011\0",
            b"E011",
            b"E01\0",
            b"E011\0S\0",
            b"Welcome to the machine\0",
        ] {
            assert!(read(cut).is_none(), "{cut:?}");
        }
    }
}

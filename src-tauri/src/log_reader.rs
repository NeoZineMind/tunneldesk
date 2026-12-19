use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

use crate::commands::{parse_log_entry, strip_ansi_codes};
use crate::model::LogEntry;

const BLOCK: usize = 32 * 1024;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_LINE: usize = 64 * 1024;

#[derive(serde::Serialize)]
pub struct LogSnapshot {
    pub(crate) revision: String,
    pub(crate) entries: Vec<LogEntry>,
}

pub fn snapshot(
    dir: &Path,
    limit: usize,
    previous: Option<&str>,
) -> io::Result<Option<LogSnapshot>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("tunneldesk.log") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_file() {
            files.push((
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                name,
                meta.len(),
            ));
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    files.truncate(8);
    let mut hash = DefaultHasher::new();
    (limit, &files).hash(&mut hash);
    let revision = format!("{:016x}", hash.finish());
    if previous == Some(&revision) {
        return Ok(None);
    }

    let mut entries = Vec::with_capacity(limit);
    let mut remaining = MAX_BYTES;
    for (_, name, length) in files {
        if entries.len() == limit || remaining == 0 {
            break;
        }
        let mut file = File::open(dir.join(&name))?;
        remaining -= read_tail(&mut file, &name, length, remaining, limit, &mut entries)?;
    }
    entries.reverse();
    Ok(Some(LogSnapshot { revision, entries }))
}

// Walk backwards only until there are enough non-empty lines, including across
// block and UTF-8 boundaries. Byte offsets remain stable as new lines arrive.
fn read_tail(
    file: &mut (impl Read + Seek),
    name: &str,
    length: u64,
    budget: usize,
    limit: usize,
    entries: &mut Vec<LogEntry>,
) -> io::Result<usize> {
    let mut buffer = vec![0; BLOCK];
    let mut line = Vec::new();
    let mut truncated = false;
    let mut offset = length;
    let mut consumed = 0;
    while offset > 0 && consumed < budget {
        let size = offset.min(BLOCK.min(budget - consumed) as u64) as usize;
        offset -= size as u64;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut buffer[..size])?;
        consumed += size;
        for (index, &byte) in buffer[..size].iter().enumerate().rev() {
            if byte == b'\n' {
                append(
                    entries,
                    name,
                    offset + index as u64 + 1,
                    &mut line,
                    truncated,
                );
                truncated = false;
                if entries.len() == limit {
                    return Ok(consumed);
                }
            } else if line.len() < MAX_LINE {
                line.push(byte);
            } else {
                truncated = true;
            }
        }
    }
    if offset == 0 || truncated {
        append(entries, name, offset, &mut line, truncated);
    }
    Ok(consumed)
}

fn append(
    entries: &mut Vec<LogEntry>,
    name: &str,
    offset: u64,
    line: &mut Vec<u8>,
    truncated: bool,
) {
    if line.is_empty() {
        return;
    }
    line.reverse();
    let mut raw = strip_ansi_codes(&String::from_utf8_lossy(line))
        .trim_end()
        .to_owned();
    line.clear();
    if raw.trim().is_empty() {
        return;
    }
    if truncated {
        raw.insert_str(0, "[仅显示长行末尾] ");
    }
    entries.push(parse_log_entry(format!("{name}:{offset}"), raw));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn stops_after_one_block_for_short_tail_and_skips_blank_lines() {
        let mut data = vec![b'x'; MAX_BYTES * 2];
        data.extend_from_slice("\nINFO service: 中文😀\r\n  \nWARN tcp: retry".as_bytes());
        let length = data.len() as u64;
        let mut entries = vec![];
        let count = read_tail(
            &mut Cursor::new(data),
            "a",
            length,
            MAX_BYTES,
            2,
            &mut entries,
        )
        .unwrap();
        assert_eq!(count, BLOCK);
        assert_eq!(entries[0].message, "retry");
        assert_eq!(entries[1].message, "中文😀");
    }

    #[test]
    fn handles_split_unicode_and_bounded_oversized_lines() {
        let mut data = "INFO test: 中".as_bytes().to_vec();
        data.extend(vec![b'x'; BLOCK - 1]);
        let mut entries = vec![];
        read_tail(
            &mut Cursor::new(&data),
            "a",
            data.len() as u64,
            MAX_BYTES,
            2,
            &mut entries,
        )
        .unwrap();
        assert!(entries[0].message.starts_with('中'));
        let mut huge = Cursor::new(vec![b'y'; MAX_BYTES * 2]);
        entries.clear();
        let count = read_tail(
            &mut huge,
            "b",
            (MAX_BYTES * 2) as u64,
            MAX_BYTES,
            2,
            &mut entries,
        )
        .unwrap();
        assert_eq!(count, MAX_BYTES);
        assert!(entries[0].raw.starts_with("[仅显示长行末尾]"));
        assert!(entries[0].raw.len() < MAX_LINE + 64);
    }

    #[test]
    fn revisions_skip_unchanged_files_and_ids_survive_appends() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let file = dir.join("tunneldesk.log.2");
        fs::write(dir.join("tunneldesk.log.1"), "INFO old: old\n").unwrap();
        fs::write(&file, "INFO a: one\n").unwrap();
        fs::write(dir.join("other.log"), "ignore").unwrap();
        let first = snapshot(dir, 2, None).unwrap().unwrap();
        assert_eq!(first.entries[0].message, "old");
        assert_eq!(first.entries[1].message, "one");
        assert!(snapshot(dir, 2, Some(&first.revision)).unwrap().is_none());
        fs::write(&file, "INFO a: one\nINFO a: two\n").unwrap();
        let next = snapshot(dir, 2, Some(&first.revision)).unwrap().unwrap();
        assert_eq!(next.entries[0].id, first.entries[1].id);
        assert_eq!(next.entries[1].message, "two");
        assert!(snapshot(dir, 1, Some(&next.revision)).unwrap().is_some());
    }
}

//! Fork compatibility (CHANGELOG 3.9.9, "Unlimited uploads"): before 4.6.0
//! this fork stored a file over 2 GB as plain Telegram documents named
//! "<name>.tgdpart<NNN>-<TTT>", each caption optionally ending with the part's
//! SHA-256 ("#<hex>"). New uploads use upstream's TDMP1 multipart format
//! instead. These helpers keep the older sets usable: a set is listed as one
//! file, downloads as one verified file, and is renamed, moved and deleted as
//! a whole.
use crate::models::FileMetadata;
use grammers_client::types::{Media, Message, Peer};
use grammers_client::Client;
use std::collections::HashMap;

const MARKER: &str = ".tgdpart";

/// A part name split into (base name, part index, part count, checksum).
pub type PartName<'a> = (&'a str, u32, u32, Option<&'a str>);

/// Parses "<base>.tgdpart<NNN>-<TTT>[#<sha256 hex>]". Strict: exactly three
/// digits on each side of '-', 1 <= index <= count, and a checksum, when
/// present, of exactly 64 lowercase hex characters. Parts uploaded before
/// checksums existed carry none and stay valid.
pub fn parse_part_name(name: &str) -> Option<PartName<'_>> {
    let pos = name.rfind(MARKER)?;
    let suffix = &name[pos + MARKER.len()..];
    let (numbers, hash) = match suffix.find('#') {
        Some(at) => {
            let hash = &suffix[at + 1..];
            if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return None;
            }
            (&suffix[..at], Some(hash))
        }
        None => (suffix, None),
    };
    let bytes = numbers.as_bytes();
    if bytes.len() != 7
        || bytes[3] != b'-'
        || !bytes[..3].iter().all(u8::is_ascii_digit)
        || !bytes[4..].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let index: u32 = numbers[..3].parse().ok()?;
    let count: u32 = numbers[4..].parse().ok()?;
    if index == 0 || count == 0 || index > count || name[..pos].is_empty() {
        return None;
    }
    Some((&name[..pos], index, count, hash))
}

fn part_caption(base: &str, index: u32, count: u32, hash: Option<&str>) -> String {
    let name = format!("{base}{MARKER}{index:03}-{count:03}");
    match hash {
        Some(hash) => format!("{name}#{hash}"),
        None => name,
    }
}

/// The caption when set (renames edit it), otherwise the document name. This
/// mirrors how the listing names a message.
pub fn display_name(message: &Message) -> String {
    let caption = message.text();
    if !caption.is_empty() {
        return caption.to_string();
    }
    match message.media() {
        Some(Media::Document(document)) => document.name().to_string(),
        _ => String::new(),
    }
}

/// True when the message is one part of a legacy split set.
pub fn is_part(message: &Message) -> bool {
    matches!(message.media(), Some(Media::Document(_)))
        && parse_part_name(&display_name(message)).is_some()
}

/// Scans the chat for the parts of (base, count): part index to (message id,
/// document size). The first message found for an index wins.
async fn find_parts(
    client: &Client,
    peer: &Peer,
    base: &str,
    count: u32,
) -> Result<HashMap<u32, (i32, u64)>, String> {
    let mut found = HashMap::new();
    let mut messages = client.iter_messages(peer);
    while let Some(message) = messages.next().await.map_err(|e| e.to_string())? {
        let size = match message.media() {
            Some(Media::Document(document)) => document.size() as u64,
            _ => continue,
        };
        if let Some((b, index, total, _)) = parse_part_name(&display_name(&message)) {
            if b == base && total == count {
                found.entry(index).or_insert((message.id(), size));
            }
        }
    }
    Ok(found)
}

/// The ordered message ids of the set `message` belongs to, or None when it
/// is not a part. With `require_complete`, a missing part is an error.
/// Otherwise the parts that still exist are returned, which lets a delete
/// clean up an interrupted set.
pub async fn resolve_parts(
    client: &Client,
    peer: &Peer,
    message: &Message,
    require_complete: bool,
) -> Result<Option<Vec<i32>>, String> {
    if !is_part(message) {
        return Ok(None);
    }
    let name = display_name(message);
    let Some((base, _, count, _)) = parse_part_name(&name) else {
        return Ok(None);
    };
    let found = find_parts(client, peer, base, count).await?;
    let mut ids = Vec::with_capacity(count as usize);
    for index in 1..=count {
        match found.get(&index) {
            Some((id, _)) => ids.push(*id),
            None if require_complete => {
                return Err(format!(
                    "Split file '{base}': part {index}/{count} is missing"
                ));
            }
            None => {}
        }
    }
    Ok(Some(ids))
}

/// One part to download: its media, the size its document declares and the
/// checksum stored in its caption.
pub struct DownloadPart {
    pub media: Media,
    pub size: u64,
    pub sha256: Option<String>,
}

/// The ordered parts of the set `message` belongs to, or None for an
/// ordinary message. Every part must be present.
pub async fn download_plan(
    client: &Client,
    peer: &Peer,
    message: &Message,
) -> Result<Option<Vec<DownloadPart>>, String> {
    if !is_part(message) {
        return Ok(None);
    }
    let Some(ids) = resolve_parts(client, peer, message, true).await? else {
        return Ok(None);
    };
    let messages: Vec<Message> = client
        .get_messages_by_id(peer, &ids)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .flatten()
        .collect();
    if messages.len() != ids.len() {
        return Err("Some parts of this file are missing. Please refresh the folder.".into());
    }
    let mut parts = Vec::with_capacity(messages.len());
    for message in &messages {
        let Some(media @ Media::Document(_)) = message.media() else {
            return Err("A part of this file is not a document".into());
        };
        let size = match &media {
            Media::Document(document) => document.size() as u64,
            _ => 0,
        };
        let sha256 = parse_part_name(&display_name(message))
            .and_then(|(_, _, _, hash)| hash.map(String::from));
        parts.push(DownloadPart {
            media,
            size,
            sha256,
        });
    }
    Ok(Some(parts))
}

/// The caption edits that rename a whole set, keeping each part's suffix and
/// checksum, or None when `message` is not a part.
pub async fn rename_edits(
    client: &Client,
    peer: &Peer,
    message: &Message,
    new_name: &str,
) -> Result<Option<Vec<(i32, String)>>, String> {
    if !is_part(message) {
        return Ok(None);
    }
    let Some(ids) = resolve_parts(client, peer, message, true).await? else {
        return Ok(None);
    };
    let messages = client
        .get_messages_by_id(peer, &ids)
        .await
        .map_err(|e| e.to_string())?;
    let mut edits = Vec::with_capacity(ids.len());
    for message in messages.iter().flatten() {
        let name = display_name(message);
        let (_, index, count, hash) = parse_part_name(&name).ok_or_else(|| {
            "A part of this file lost its name. Please refresh the folder.".to_string()
        })?;
        edits.push((message.id(), part_caption(new_name, index, count, hash)));
    }
    Ok(Some(edits))
}

/// Adds every sibling part of the selected sets to `ids`, so a move keeps
/// each set together. Forwarding keeps captions, so the set stays intact.
pub async fn expand_selection(
    client: &Client,
    peer: &Peer,
    selected: &[&Message],
    ids: &mut Vec<i32>,
) -> Result<(), String> {
    let sets: Vec<(String, u32)> = selected
        .iter()
        .filter(|message| is_part(message))
        .filter_map(|message| {
            parse_part_name(&display_name(message)).map(|(base, _, count, _)| (base.into(), count))
        })
        .collect();
    if sets.is_empty() {
        return Ok(());
    }
    let mut messages = client.iter_messages(peer);
    while let Some(message) = messages.next().await.map_err(|e| e.to_string())? {
        if !is_part(&message) {
            continue;
        }
        if let Some((base, _, count, _)) = parse_part_name(&display_name(&message)) {
            if sets.iter().any(|(b, c)| b == base && *c == count) && !ids.contains(&message.id()) {
                ids.push(message.id());
            }
        }
    }
    Ok(())
}

/// Collects the parts met while listing a folder and turns each set into a
/// single entry once the scan is done.
#[derive(Default)]
pub struct ListingGroups {
    groups: HashMap<(String, u32), Vec<(u32, FileMetadata)>>,
}

impl ListingGroups {
    /// Takes `file` when it is a part. Otherwise it is handed back.
    pub fn take(&mut self, file: FileMetadata) -> Option<FileMetadata> {
        if file.is_multipart || file.encryption_state != "plain" {
            return Some(file);
        }
        let Some((base, index, count, _)) = parse_part_name(&file.name) else {
            return Some(file);
        };
        self.groups
            .entry((base.to_string(), count))
            .or_default()
            .push((index, file));
        None
    }

    /// One entry per set, carrying the first part's message id, the set's
    /// real name and its total size. An incomplete set (interrupted upload)
    /// is still listed. Its download names the missing part.
    pub fn collapse(self) -> Vec<FileMetadata> {
        let mut files = Vec::with_capacity(self.groups.len());
        for ((base, _), mut parts) in self.groups {
            parts.sort_by_key(|(index, _)| *index);
            let size = parts.iter().map(|(_, part)| part.size).sum();
            let (_, mut first) = parts.swap_remove(0);
            first.file_ext = std::path::Path::new(&base)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(String::from);
            first.name = base;
            first.size = size;
            first.is_split = true;
            files.push(first);
        }
        files.sort_by_key(|file| std::cmp::Reverse(file.id));
        files
    }
}

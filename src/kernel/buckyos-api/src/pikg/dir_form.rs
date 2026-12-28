//! The `dir` form of a sub package (design/pikg/format.md): the content is a DirObject; every object of its closure is
//! an entry `objects/<objid>.json` and every chunk a stored entry `chunks/<chunk id>`.

use super::{canonical_object, invalid, io_err, open_archive, read_entry_limited, PikgResult, PikgSource};
use super::{CHUNKS_PREFIX, OBJECTS_PREFIX, PIKG_MAX_METADATA_ENTRY_BYTES};
use ndn_lib::{ChunkId, ChunkType, ObjId, CHUNK_DEFAULT_SIZE, OBJ_TYPE_CHUNK_LIST, OBJ_TYPE_DIR, OBJ_TYPE_FILE};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek};
use std::path::Path;

/// Nesting below the root a dir sub package may have, and the entries (files and dirs, a shared sub tree counted
/// each time it is reached) it may expand to.
pub const MAX_DIR_DEPTH: u64 = 64;
pub const MAX_DIR_ENTRIES: u64 = 100_000;

pub(super) enum DirNode {
    Dir {
        total_size: u64,
        file_count: u64,
        file_size: u64,
        children: Vec<(String, ObjId)>,
    },
    File {
        size: u64,
        content: String,
    },
    ChunkList {
        chunks: Vec<ChunkId>,
    },
}

pub(super) struct ChunkEntry {
    pub index: usize,
    pub size: u64,
}

pub(super) struct DirClosure {
    pub root: ObjId,
    pub total_size: u64,
    /// Children before their parents, the order a store wants them in.
    pub objects: Vec<ObjId>,
    pub chunks: Vec<ChunkId>,
}

/// Everything under `objects/` and `chunks/`, checked at open, and the closure of every `dir` sub package.
#[derive(Default)]
pub(super) struct DirIndex {
    pub nodes: HashMap<String, DirNode>,
    /// Dir, file and chunk list objects whose shape is wrong: an error once a closure reaches them.
    pub bad_nodes: HashMap<String, String>,
    pub object_entries: HashMap<String, usize>,
    pub chunk_entries: HashMap<String, ChunkEntry>,
    pub closures: BTreeMap<String, DirClosure>,
}

/// A file of a `dir` sub package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PikgDirFile {
    /// `/`-separated path under the sub package root.
    pub path: String,
    pub file_obj_id: ObjId,
    pub size: u64,
}

fn validate_child_name(name: &str) -> PikgResult<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0'])
    {
        return Err(invalid(format!("dir object child name {name:?} is not a plain name")));
    }
    Ok(())
}

/// The length a `mix256` chunk id carries; the id must be the varint length and a 32-byte digest.
fn mix256_length(chunk: &ChunkId) -> PikgResult<u64> {
    let length = (chunk.chunk_type == ChunkType::Mix256)
        .then(|| chunk.get_length())
        .flatten()
        .filter(|length| {
            let encoded = ChunkId::mix_length_and_hash_result(*length, &[0u8; 32]);
            encoded.len() == chunk.hash_result.len()
        });
    length.ok_or_else(|| invalid(format!("chunk `{}` must be a mix256 id", chunk.to_string())))
}

/// The fields a DirObject's id covers (`DirObject::gen_obj_id`): the base content fields, the three counters and
/// the body. Anything else (`meta`) would be carried without being part of what the id names.
const DIR_FIELDS: [&str; 17] = [
    "did", "name", "author", "owner", "create_time", "last_update_time", "copyright", "tags", "categories",
    "base_on", "directory", "references", "exp", "total_size", "file_count", "file_size", "body",
];

/// An id string in its canonical `type:hex` form.
fn canonical_obj_id(text: &str) -> Option<ObjId> {
    ObjId::new(text).ok().filter(|id| id.to_string() == text)
}

fn parse_node(id: &ObjId, value: &Value) -> PikgResult<Option<DirNode>> {
    let label = id.to_string();
    let object = || {
        value
            .as_object()
            .ok_or_else(|| invalid(format!("object `{label}` must be a JSON object")))
    };
    let times = |object: &serde_json::Map<String, Value>| -> PikgResult<()> {
        for field in ["create_time", "last_update_time"] {
            if object.get(field).and_then(Value::as_u64).is_none() {
                return Err(invalid(format!("object `{label}` {field} must be a non-negative integer")));
            }
        }
        Ok(())
    };
    let counter = |object: &serde_json::Map<String, Value>, field: &str| -> PikgResult<u64> {
        object
            .get(field)
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid(format!("dir object `{label}` has no {field}")))
    };
    match id.obj_type.as_str() {
        OBJ_TYPE_DIR => {
            let object = object()?;
            if let Some(stray) = object.keys().find(|key| !DIR_FIELDS.contains(&key.as_str())) {
                return Err(invalid(format!("dir object `{label}` has a field its id does not cover: {stray}")));
            }
            times(object)?;
            let mut children = Vec::new();
            if let Some(body) = object.get("body") {
                let body = body
                    .as_object()
                    .ok_or_else(|| invalid(format!("dir object `{label}` body is not a map")))?;
                for (name, child) in body {
                    let child = child.as_str().and_then(canonical_obj_id).ok_or_else(|| {
                        invalid(format!("dir object `{label}` must reference child {name:?} by object id"))
                    })?;
                    children.push((name.clone(), child));
                }
            }
            Ok(Some(DirNode::Dir {
                total_size: counter(object, "total_size")?,
                file_count: counter(object, "file_count")?,
                file_size: counter(object, "file_size")?,
                children,
            }))
        }
        OBJ_TYPE_FILE => {
            let object = object()?;
            times(object)?;
            let size = match object.get("size") {
                None => 0,
                Some(size) => size
                    .as_u64()
                    .ok_or_else(|| invalid(format!("file object `{label}` size is invalid")))?,
            };
            let content = match object.get("content") {
                None => String::new(),
                Some(content) => content
                    .as_str()
                    .ok_or_else(|| invalid(format!("file object `{label}` content is invalid")))?
                    .to_string(),
            };
            Ok(Some(DirNode::File { size, content }))
        }
        OBJ_TYPE_CHUNK_LIST => {
            let list = ndn_lib::ChunkList::from_json_value(value.clone())
                .map_err(|err| invalid(format!("chunk list `{label}` is invalid: {err}")))?;
            Ok(Some(DirNode::ChunkList { chunks: list.body }))
        }
        _ => Ok(None),
    }
}

/// Checks every `objects/<objid>.json` (id recomputed) and every `chunks/<chunk id>` entry (name, size, stored).
/// Objects nobody references are attached objects (proofs, receipts): checked and kept, otherwise ignored.
pub(super) fn scan_named_entries<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    entry_index: &HashMap<String, usize>,
) -> PikgResult<DirIndex> {
    let mut named: Vec<(usize, &str)> = entry_index
        .iter()
        .filter(|(name, _)| name.starts_with(OBJECTS_PREFIX) || name.starts_with(CHUNKS_PREFIX))
        .map(|(name, index)| (*index, name.as_str()))
        .collect();
    named.sort_unstable();
    let mut out = DirIndex::default();
    for (index, name) in named {
        if let Some(rest) = name.strip_prefix(OBJECTS_PREFIX) {
            let stem = rest
                .strip_suffix(".json")
                .ok_or_else(|| invalid(format!("`{name}` must be objects/<objid>.json")))?;
            let id = ObjId::new(stem)
                .ok()
                .filter(|id| id.to_string() == stem)
                .ok_or_else(|| invalid(format!("`{name}` is not named by an object id")))?;
            let mut entry = archive
                .by_index(index)
                .map_err(|err| io_err("open object entry", err))?;
            let bytes = read_entry_limited(&mut entry, PIKG_MAX_METADATA_ENTRY_BYTES, name)?;
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|err| invalid(format!("object entry `{name}` is not json: {err}")))?;
            let (computed, _) = canonical_object(&id.obj_type, &value)?;
            if computed != id {
                return Err(invalid(format!("object entry `{name}` failed obj id recheck")));
            }
            match parse_node(&id, &value) {
                Ok(Some(node)) => {
                    out.nodes.insert(stem.to_string(), node);
                }
                Ok(None) => {}
                Err(err) => {
                    out.bad_nodes.insert(stem.to_string(), err.to_string());
                }
            }
            out.object_entries.insert(stem.to_string(), index);
        } else if let Some(stem) = name.strip_prefix(CHUNKS_PREFIX) {
            let chunk = ChunkId::new(stem)
                .ok()
                .filter(|chunk| chunk.to_string() == stem)
                .ok_or_else(|| invalid(format!("`{name}` is not named by a chunk id")))?;
            let length = mix256_length(&chunk)?;
            if length > CHUNK_DEFAULT_SIZE {
                return Err(invalid(format!(
                    "chunk `{stem}` is larger than {CHUNK_DEFAULT_SIZE} bytes"
                )));
            }
            let entry = archive
                .by_index_raw(index)
                .map_err(|err| io_err("open chunk entry", err))?;
            if entry.compression() != zip::CompressionMethod::Stored {
                return Err(invalid(format!("chunk entry `{name}` must be stored, not compressed")));
            }
            if entry.size() != length {
                return Err(invalid(format!(
                    "chunk entry `{name}` holds {} bytes, its id says {length}",
                    entry.size()
                )));
            }
            out.chunk_entries.insert(stem.to_string(), ChunkEntry { index, size: length });
        }
    }
    Ok(out)
}

impl DirIndex {
    fn node(&self, sub_pkg: &str, id: &ObjId) -> PikgResult<&DirNode> {
        let key = id.to_string();
        if let Some(err) = self.bad_nodes.get(&key) {
            return Err(invalid(format!("dir sub package `{sub_pkg}`: {err}")));
        }
        self.nodes.get(&key).ok_or_else(|| {
            invalid(format!(
                "dir sub package `{sub_pkg}` misses object `{}`",
                id.to_string()
            ))
        })
    }

    fn require_chunk(&self, sub_pkg: &str, chunk: &ChunkId) -> PikgResult<u64> {
        let length = mix256_length(chunk)?;
        if !self.chunk_entries.contains_key(&chunk.to_string()) {
            return Err(invalid(format!(
                "dir sub package `{sub_pkg}` misses chunk `{}`",
                chunk.to_string()
            )));
        }
        Ok(length)
    }

    /// Walks the closure of `root`: every object present and of the right type, every chunk present, every size
    /// consistent (a file's chunks add up to its size, a dir's `total_size` to its files and sub dirs).
    pub fn walk_closure(&self, sub_pkg: &str, root: &ObjId) -> PikgResult<DirClosure> {
        if root.obj_type != OBJ_TYPE_DIR {
            return Err(invalid(format!(
                "dir sub package `{sub_pkg}` content `{}` is not a DirObject",
                root.to_string()
            )));
        }
        let mut objects = Vec::new();
        let mut chunks: Vec<ChunkId> = Vec::new();
        let mut seen_chunks: HashSet<String> = HashSet::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut sizes: HashMap<String, u64> = HashMap::new();
        // per dir: entries it expands to (a shared sub tree counted each time it is reached) and its height
        let mut expansion: HashMap<String, (u64, u64)> = HashMap::new();
        let mut stack: Vec<(ObjId, bool)> = vec![(root.clone(), false)];
        while let Some((id, expanded)) = stack.pop() {
            let key = id.to_string();
            if expanded {
                let size = match self.node(sub_pkg, &id)? {
                    DirNode::Dir {
                        total_size,
                        file_count,
                        file_size,
                        children,
                    } => {
                        let overflow = || invalid(format!("dir object `{key}` size overflows"));
                        let (mut sum, mut files, mut direct) = (0u64, 0u64, 0u64);
                        let (mut entries, mut height) = (0u64, 0u64);
                        for (_, child) in children {
                            let child_key = child.to_string();
                            let child_size = *sizes.get(&child_key).ok_or_else(|| {
                                invalid(format!("dir object `{key}` child `{child_key}` was not walked"))
                            })?;
                            sum = sum.checked_add(child_size).ok_or_else(overflow)?;
                            entries = entries.saturating_add(1);
                            if child.obj_type == OBJ_TYPE_FILE {
                                files += 1;
                                direct = direct.checked_add(child_size).ok_or_else(overflow)?;
                            } else {
                                let (child_entries, child_height) = expansion[&child_key];
                                entries = entries.saturating_add(child_entries);
                                height = height.max(child_height + 1);
                            }
                        }
                        if sum != *total_size || files != *file_count || direct != *file_size {
                            return Err(invalid(format!(
                                "dir object `{key}` sizes or counts do not add up"
                            )));
                        }
                        if height > MAX_DIR_DEPTH {
                            return Err(invalid(format!(
                                "dir sub package `{sub_pkg}` is nested deeper than {MAX_DIR_DEPTH}"
                            )));
                        }
                        if entries > MAX_DIR_ENTRIES {
                            return Err(invalid(format!(
                                "dir sub package `{sub_pkg}` expands to more than {MAX_DIR_ENTRIES} entries"
                            )));
                        }
                        expansion.insert(key.clone(), (entries, height));
                        sum
                    }
                    DirNode::File { size, .. } => *size,
                    DirNode::ChunkList { .. } => 0,
                };
                sizes.insert(key, size);
                objects.push(id);
                continue;
            }
            if !visited.insert(key.clone()) {
                continue;
            }
            stack.push((id.clone(), true));
            match self.node(sub_pkg, &id)? {
                DirNode::Dir { children, .. } => {
                    let mut names: HashSet<&str> = HashSet::new();
                    for (name, child) in children {
                        validate_child_name(name)?;
                        if !names.insert(name.as_str()) {
                            return Err(invalid(format!("dir object `{key}` lists {name:?} twice")));
                        }
                        if child.obj_type != OBJ_TYPE_DIR && child.obj_type != OBJ_TYPE_FILE {
                            return Err(invalid(format!(
                                "dir object `{key}` child {name:?} is not a file or dir object"
                            )));
                        }
                        if !visited.contains(&child.to_string()) {
                            stack.push((child.clone(), false));
                        }
                    }
                }
                DirNode::File { size, content } => {
                    let mut file_chunks = Vec::new();
                    if content.is_empty() {
                        if *size != 0 {
                            return Err(invalid(format!("file object `{key}` of {size} bytes has no content")));
                        }
                    } else {
                        let content_id = canonical_obj_id(content)
                            .ok_or_else(|| invalid(format!("file object `{key}` content `{content}` is not an id")))?;
                        let total = if content_id.is_chunk() {
                            let chunk = ChunkId::from_obj_id(&content_id);
                            let length = self.require_chunk(sub_pkg, &chunk)?;
                            file_chunks.push(chunk);
                            length
                        } else if content_id.obj_type == OBJ_TYPE_CHUNK_LIST {
                            let DirNode::ChunkList { chunks: list } = self.node(sub_pkg, &content_id)? else {
                                return Err(invalid(format!("file object `{key}` content is not a chunk list")));
                            };
                            let mut total: u64 = 0;
                            for chunk in list {
                                total = total
                                    .checked_add(self.require_chunk(sub_pkg, chunk)?)
                                    .ok_or_else(|| invalid(format!("chunk list `{content}` size overflows")))?;
                                file_chunks.push(chunk.clone());
                            }
                            let list_key = content_id.to_string();
                            if visited.insert(list_key.clone()) {
                                sizes.insert(list_key, 0);
                                objects.push(content_id);
                            }
                            total
                        } else {
                            return Err(invalid(format!(
                                "file object `{key}` content `{content}` is not a chunk or chunk list"
                            )));
                        };
                        if total != *size {
                            return Err(invalid(format!(
                                "file object `{key}` says {size} bytes, its content holds {total}"
                            )));
                        }
                    }
                    for chunk in file_chunks {
                        if seen_chunks.insert(chunk.to_string()) {
                            chunks.push(chunk);
                        }
                    }
                }
                DirNode::ChunkList { .. } => {
                    return Err(invalid(format!("dir object child `{key}` is a chunk list")));
                }
            }
        }
        let total_size = *sizes.get(&root.to_string()).unwrap_or(&0);
        Ok(DirClosure {
            root: root.clone(),
            total_size,
            objects,
            chunks,
        })
    }

    /// Every `chunks/` entry belongs to some dir sub package.
    pub fn check_no_stray_chunks(&self) -> PikgResult<()> {
        let used: HashSet<String> = self
            .closures
            .values()
            .flat_map(|closure| closure.chunks.iter().map(ChunkId::to_string))
            .collect();
        if let Some(stray) = self.chunk_entries.keys().find(|chunk| !used.contains(*chunk)) {
            return Err(invalid(format!(
                "chunk entry `{CHUNKS_PREFIX}{stray}` belongs to no dir sub package"
            )));
        }
        Ok(())
    }

    pub fn files(&self, sub_pkg: &str) -> PikgResult<Vec<PikgDirFile>> {
        let closure = self.closure(sub_pkg)?;
        let mut out = Vec::new();
        let mut stack: Vec<(String, ObjId)> = vec![(String::new(), closure.root.clone())];
        while let Some((prefix, id)) = stack.pop() {
            match self.node(sub_pkg, &id)? {
                DirNode::Dir { children, .. } => {
                    for (name, child) in children {
                        let path = if prefix.is_empty() {
                            name.clone()
                        } else {
                            format!("{prefix}/{name}")
                        };
                        stack.push((path, child.clone()));
                    }
                }
                DirNode::File { size, .. } => out.push(PikgDirFile {
                    path: prefix,
                    file_obj_id: id,
                    size: *size,
                }),
                DirNode::ChunkList { .. } => {}
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// `objects/` entries no dir closure reaches, sorted.
    pub fn objects_outside_closures(&self) -> Vec<ObjId> {
        let reached: HashSet<String> = self
            .closures
            .values()
            .flat_map(|closure| closure.objects.iter().map(ObjId::to_string))
            .collect();
        let mut ids: Vec<ObjId> = self
            .object_entries
            .keys()
            .filter(|key| !reached.contains(*key))
            .filter_map(|key| ObjId::new(key).ok())
            .collect();
        ids.sort_by_key(ObjId::to_string);
        ids
    }

    pub fn closure(&self, sub_pkg: &str) -> PikgResult<&DirClosure> {
        self.closures
            .get(sub_pkg)
            .ok_or_else(|| invalid(format!("sub package `{sub_pkg}` is not in the dir form")))
    }

    /// The chunks of the file at `path`, or None when there is no such file.
    pub fn file_chunks(&self, sub_pkg: &str, path: &str) -> PikgResult<Option<Vec<ChunkId>>> {
        let closure = self.closure(sub_pkg)?;
        let mut current = closure.root.clone();
        for name in path.split('/').filter(|segment| !segment.is_empty() && *segment != ".") {
            let DirNode::Dir { children, .. } = self.node(sub_pkg, &current)? else {
                return Ok(None);
            };
            let Some((_, child)) = children.iter().find(|(child_name, _)| child_name == name) else {
                return Ok(None);
            };
            current = child.clone();
        }
        let DirNode::File { content, .. } = self.node(sub_pkg, &current)? else {
            return Ok(None);
        };
        if content.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let content_id = ObjId::new(content).map_err(|err| invalid(err.to_string()))?;
        if content_id.is_chunk() {
            return Ok(Some(vec![ChunkId::from_obj_id(&content_id)]));
        }
        match self.node(sub_pkg, &content_id)? {
            DirNode::ChunkList { chunks } => Ok(Some(chunks.clone())),
            _ => Err(invalid(format!("file content `{content}` is not a chunk list"))),
        }
    }

    fn chunk_entry(&self, chunk: &ChunkId) -> PikgResult<&ChunkEntry> {
        self.chunk_entries
            .get(&chunk.to_string())
            .ok_or_else(|| invalid(format!("chunk `{}` is not in the pikg", chunk.to_string())))
    }
}

/// Reads one chunk entry, checking its bytes against the chunk id.
pub(super) fn read_chunk<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    index: &DirIndex,
    chunk: &ChunkId,
) -> PikgResult<Vec<u8>> {
    let entry = index.chunk_entry(chunk)?;
    let mut zentry = archive
        .by_index(entry.index)
        .map_err(|err| io_err("open chunk entry", err))?;
    let mut bytes = Vec::with_capacity(entry.size as usize);
    (&mut zentry)
        .take(entry.size + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| io_err("read chunk entry", err))?;
    let sha = Sha256::digest(&bytes);
    let expected = ChunkId::from_mix_hash_result(bytes.len() as u64, &sha, ChunkType::Mix256);
    if expected != *chunk {
        return Err(invalid(format!(
            "chunk entry `{CHUNKS_PREFIX}{}` does not match its id",
            chunk.to_string()
        )));
    }
    Ok(bytes)
}

/// Verify level: every chunk of the closure hashed.
pub(super) fn verify_closure_blocking(source: &PikgSource, index: &DirIndex, sub_pkg: &str) -> PikgResult<()> {
    let closure = index.closure(sub_pkg)?;
    let mut archive = open_archive(source)?;
    let mut ordered: Vec<(usize, &ChunkId)> = closure
        .chunks
        .iter()
        .map(|chunk| index.chunk_entry(chunk).map(|entry| (entry.index, chunk)))
        .collect::<PikgResult<_>>()?;
    ordered.sort_unstable_by_key(|(entry_index, _)| *entry_index);
    for (_, chunk) in ordered {
        read_chunk(&mut archive, index, chunk)?;
    }
    Ok(())
}

pub(super) fn read_file_blocking(
    source: &PikgSource,
    index: &DirIndex,
    sub_pkg: &str,
    path: &str,
) -> PikgResult<Option<Vec<u8>>> {
    let Some(chunks) = index.file_chunks(sub_pkg, path)? else {
        return Ok(None);
    };
    let mut archive = open_archive(source)?;
    let mut bytes = Vec::new();
    for chunk in &chunks {
        bytes.extend(read_chunk(&mut archive, index, chunk)?);
    }
    Ok(Some(bytes))
}

/// What a landing side writes into a named store, in order: chunks first, then objects with children before parents.
pub(super) enum ImportItem {
    Chunk(ChunkId, Vec<u8>),
    Object(ObjId, String),
}

/// Reads every chunk of the closure out of the archive and checks it against its id, sending only those in
/// `write_chunks` to `sink`, then the `objects`; stops when `sink` refuses.
pub(super) fn read_import_items_blocking(
    source: &PikgSource,
    index: &DirIndex,
    sub_pkg: &str,
    write_chunks: &HashSet<String>,
    objects: &[ObjId],
    mut sink: impl FnMut(ImportItem) -> bool,
) -> PikgResult<()> {
    let closure = index.closure(sub_pkg)?;
    let mut archive = open_archive(source)?;
    for chunk in &closure.chunks {
        let bytes = read_chunk(&mut archive, index, chunk)?;
        if write_chunks.contains(&chunk.to_string()) && !sink(ImportItem::Chunk(chunk.clone(), bytes)) {
            return Ok(());
        }
    }
    for id in objects {
        let key = id.to_string();
        let entry_index = *index
            .object_entries
            .get(&key)
            .ok_or_else(|| invalid(format!("object `{key}` is not in the pikg")))?;
        let name = format!("{OBJECTS_PREFIX}{key}.json");
        let mut entry = archive
            .by_index(entry_index)
            .map_err(|err| io_err("open object entry", err))?;
        let bytes = read_entry_limited(&mut entry, PIKG_MAX_METADATA_ENTRY_BYTES, &name)?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|err| invalid(format!("object entry `{name}` is not json: {err}")))?;
        let (computed, canonical) = canonical_object(&id.obj_type, &value)?;
        if computed != *id {
            return Err(invalid(format!("object entry `{name}` failed obj id recheck")));
        }
        if !sink(ImportItem::Object(id.clone(), canonical)) {
            return Ok(());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Building a dir sub package from a local directory
// ---------------------------------------------------------------------------

/// A local directory as the content of a `dir` sub package: its DirObject id, the canonical text of every object of
/// the closure, and where every chunk's bytes are.
#[derive(Debug, Clone)]
pub struct PikgDirContent {
    pub root: ObjId,
    pub total_size: u64,
    pub objects: BTreeMap<String, String>,
    /// chunk id → (file, offset, length)
    pub chunks: BTreeMap<String, (std::path::PathBuf, u64, u64)>,
}

fn sha256_range(path: &Path, offset: u64, length: u64) -> PikgResult<Vec<u8>> {
    use std::io::SeekFrom;
    let mut file = std::fs::File::open(path).map_err(|err| io_err("open file", err))?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|err| io_err("seek file", err))?;
    let mut hasher = Sha256::new();
    let mut remaining = length;
    let mut buf = vec![0u8; 256 * 1024];
    while remaining > 0 {
        let want = remaining.min(buf.len() as u64) as usize;
        let read = file
            .read(&mut buf[..want])
            .map_err(|err| io_err("read file", err))?;
        if read == 0 {
            return Err(io_err("read file", format!("{} is shorter than expected", path.display())));
        }
        hasher.update(&buf[..read]);
        remaining -= read as u64;
    }
    Ok(hasher.finalize().to_vec())
}

impl PikgDirContent {
    /// Files up to 32 MiB are one mix256 chunk, larger ones a chunk list of 32 MiB chunks; empty files have no
    /// content. Every time field is 0 and the root DirObject is named `name` (the sub package key), so the same tree
    /// always gives the same ids, the ones `buckyos pikg build` gives.
    pub fn from_local_dir(root: &Path, name: &str) -> PikgResult<Self> {
        let mut content = Self {
            root: ObjId::new_by_raw(OBJ_TYPE_DIR.to_string(), Vec::new()),
            total_size: 0,
            objects: BTreeMap::new(),
            chunks: BTreeMap::new(),
        };
        let (root_id, total_size) = content.add_dir(root, name)?;
        content.root = root_id;
        content.total_size = total_size;
        Ok(content)
    }

    fn put(&mut self, obj_type: &str, value: &Value) -> PikgResult<ObjId> {
        let (id, canonical) = canonical_object(obj_type, value)?;
        self.objects.insert(id.to_string(), canonical);
        Ok(id)
    }

    fn add_file(&mut self, path: &Path, name: &str) -> PikgResult<(ObjId, u64)> {
        let size = std::fs::metadata(path)
            .map_err(|err| io_err("stat file", err))?
            .len();
        let mut chunks = Vec::new();
        let mut offset = 0u64;
        while offset < size {
            let length = (size - offset).min(CHUNK_DEFAULT_SIZE);
            let sha = sha256_range(path, offset, length)?;
            let chunk = ChunkId::from_mix_hash_result(length, &sha, ChunkType::Mix256);
            self.chunks
                .insert(chunk.to_string(), (path.to_path_buf(), offset, length));
            chunks.push(chunk);
            offset += length;
        }
        let content = match chunks.len() {
            0 => String::new(),
            1 => chunks[0].to_string(),
            _ => {
                let list = ndn_lib::ChunkList::from_chunk_list(chunks)
                    .map_err(|err| invalid(format!("chunk list: {err}")))?;
                let value = serde_json::to_value(&list.body)
                    .map_err(|err| invalid(format!("chunk list: {err}")))?;
                self.put(OBJ_TYPE_CHUNK_LIST, &value)?.to_string()
            }
        };
        let file = ndn_lib::FileObject::new(name.to_string(), size, content);
        let value = serde_json::to_value(&file).map_err(|err| invalid(format!("file object: {err}")))?;
        Ok((self.put(OBJ_TYPE_FILE, &value)?, size))
    }

    fn add_dir(&mut self, path: &Path, dir_name: &str) -> PikgResult<(ObjId, u64)> {
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .map_err(|err| io_err("read dir", err))?
            .collect::<Result<_, _>>()
            .map_err(|err| io_err("read dir", err))?;
        entries.sort_by_key(|entry| entry.file_name());
        let mut dir = ndn_lib::DirObject::new(Some(dir_name.to_string()));
        for entry in entries {
            let name = entry
                .file_name()
                .into_string()
                .map_err(|name| invalid(format!("file name {name:?} is not utf-8")))?;
            validate_child_name(&name)?;
            let file_type = entry.file_type().map_err(|err| io_err("stat", err))?;
            if file_type.is_dir() {
                let (id, size) = self.add_dir(&entry.path(), &name)?;
                dir.add_directory(name, id, size)
                    .map_err(|err| invalid(err.to_string()))?;
            } else if file_type.is_file() {
                let (id, size) = self.add_file(&entry.path(), &name)?;
                dir.file_size += size;
                dir.file_count += 1;
                dir.total_size += size;
                dir.object_map
                    .insert(name, ndn_lib::SimpleMapItem::ObjId(id));
            } else {
                return Err(invalid(format!(
                    "{} is neither a file nor a directory",
                    entry.path().display()
                )));
            }
        }
        let (id, canonical) = dir
            .gen_obj_id()
            .map_err(|err| invalid(format!("dir object: {err}")))?;
        self.objects.insert(id.to_string(), canonical);
        Ok((id, dir.total_size))
    }
}

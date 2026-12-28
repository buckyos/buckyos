//! Where a model's weight files are on this node, from the named store alone (§4.8): the `cydir` must be complete
//! there, and each file's chunks must be Local Links into one file of the right size. No directory convention, and
//! nothing is fetched. A directory format (`mlx`) is the whole `cydir`: every file in it, subdirectories included,
//! must sit at its own relative path under one root directory, and that root is what the engine reads.

use buckyos_api::{format_is_directory, ModelSpecSection, MODEL_FILE_ROLE_MMPROJ, MODEL_FILE_ROLE_MODEL};
use named_store::{ChunkStoreState, NamedDataMgr};
use ndn_lib::{load_named_obj, ChunkId, DirObject, FileObject, ObjId};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WeightFiles {
    /// The model file, or for a directory format the weights directory.
    pub model: PathBuf,
    pub mmproj: Option<PathBuf>,
}

/// Whether the model's `cydir` is complete in the named store: not while an install still downloads it, nor once an
/// uninstall has deleted it.
pub(crate) async fn complete(store: &NamedDataMgr, spec: &ModelSpecSection) -> bool {
    match ObjId::new(&spec.content) {
        Ok(dir) => store.is_object_stored(&dir, None).await.unwrap_or(false),
        Err(_) => false,
    }
}

pub(crate) async fn locate(store: &NamedDataMgr, spec: &ModelSpecSection) -> Result<WeightFiles, String> {
    let dir = ObjId::new(&spec.content).map_err(|e| format!("model content `{}`: {e}", spec.content))?;
    if !dir.is_dir_object() {
        return Err(format!("model content {} is not a directory object", spec.content));
    }
    if !complete(store, spec).await {
        return Err(format!("the weights {} are not complete in this node's named store", spec.content));
    }
    if format_is_directory(&spec.format) {
        return Ok(WeightFiles { model: directory_root(store, &dir, &spec.content).await?, mmproj: None });
    }
    let mut model = None;
    let mut mmproj = None;
    for file in &spec.files {
        let path = file_path(store, &dir, &file.name).await?;
        match file.role.as_str() {
            MODEL_FILE_ROLE_MODEL => model = Some(path),
            MODEL_FILE_ROLE_MMPROJ => mmproj = Some(path),
            _ => {}
        }
    }
    let model = model.ok_or_else(|| format!("the model of {} names no file of role `model`", spec.content))?;
    Ok(WeightFiles { model, mmproj })
}

/// The one directory every file of the `cydir` sits under, each at its own relative path.
async fn directory_root(store: &NamedDataMgr, dir: &ObjId, content: &str) -> Result<PathBuf, String> {
    let mut pending = vec![(dir.clone(), String::new(), 0usize)];
    let mut root: Option<PathBuf> = None;
    while let Some((id, prefix, depth)) = pending.pop() {
        if depth > 32 {
            return Err(format!("the weights {content} nest deeper than 32 directories"));
        }
        let body = store.get_object(&id).await.map_err(|e| format!("{content}/{prefix}: {e}"))?;
        let object: DirObject = load_named_obj(&body).map_err(|e| format!("{content}/{prefix}: {e}"))?;
        let mut entries: Vec<_> = object.object_map.body.iter().collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        for (name, item) in entries {
            if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0', ':']) {
                return Err(format!("the weights {content} have an unsafe entry {name:?}"));
            }
            let relative = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            let (child, inline) = item.get_obj_id().map_err(|e| format!("{relative}: {e}"))?;
            if !inline.is_empty() {
                store.put_object(&child, &inline).await.map_err(|e| format!("{relative}: {e}"))?;
            }
            if child.is_dir_object() {
                pending.push((child, relative, depth + 1));
                continue;
            }
            let path = file_at(store, &child, &relative).await?;
            let base = path.ancestors().nth(relative.split('/').count()).map(Path::to_path_buf);
            let base = base.filter(|b| b.join(&relative) == path).ok_or_else(|| format!("{relative}: {} is not at that path of a weights directory", path.display()))?;
            match &root {
                None => root = Some(base),
                Some(first) if *first != base => {
                    return Err(format!("the files of {content} are in more than one directory ({} and {})", first.display(), base.display()))
                }
                Some(_) => {}
            }
        }
    }
    root.ok_or_else(|| format!("the weights {content} have no file"))
}

async fn file_path(store: &NamedDataMgr, dir: &ObjId, name: &str) -> Result<PathBuf, String> {
    let mut id = dir.clone();
    for part in name.split('/').filter(|p| !p.is_empty()) {
        id = store.get_dir_child(&id, part).await.map_err(|e| format!("{name}: {e}"))?;
    }
    file_at(store, &id, name).await
}

/// The file on disk a file object's chunks link to, whole and in order.
async fn file_at(store: &NamedDataMgr, id: &ObjId, name: &str) -> Result<PathBuf, String> {
    let body = store.get_object(id).await.map_err(|e| format!("{name}: {e}"))?;
    let file: FileObject = load_named_obj(&body).map_err(|e| format!("{name}: {e}"))?;
    let content = ObjId::new(&file.content).map_err(|e| format!("{name}: content {e}"))?;
    let chunks: Vec<ChunkId> = if content.is_chunk() {
        vec![ChunkId::from_obj_id(&content)]
    } else if content.is_chunk_list() {
        let list = store.get_object(&content).await.map_err(|e| format!("{name}: {e}"))?;
        serde_json::from_str(&list).map_err(|e| format!("{name}: chunk list {content}: {e}"))?
    } else {
        return Err(format!("{name}: content {content} is neither a chunk nor a chunk list"));
    };
    let single = chunks.len() == 1;
    let mut path: Option<String> = None;
    let mut covered = 0u64;
    for chunk in &chunks {
        let (state, size) = store.query_chunk_state(chunk).await.map_err(|e| format!("{name}: {e}"))?;
        let ChunkStoreState::LocalLink(link) = state else {
            return Err(format!("{name}: chunk {} is not linked to a file on this node ({})", chunk.to_string(), state.to_str()));
        };
        match &path {
            None => path = Some(link.path.clone()),
            Some(first) if *first != link.path => return Err(format!("{name}: its chunks link to more than one file")),
            Some(_) => {}
        }
        let in_place = match &link.range {
            Some(range) => range.start == covered && range.end.saturating_sub(range.start) == size,
            None => single,
        };
        if !in_place {
            return Err(format!("{name}: chunk {} is not where the file has it", chunk.to_string()));
        }
        covered += size;
    }
    let path = PathBuf::from(path.ok_or_else(|| format!("{name}: no chunk"))?);
    let on_disk = std::fs::metadata(&path).map(|m| m.len()).map_err(|e| format!("{name}: {}: {e}", path.display()))?;
    if covered != file.size || on_disk != file.size {
        return Err(format!("{name}: {} is {on_disk} bytes, the named store says {}", path.display(), file.size));
    }
    Ok(path)
}

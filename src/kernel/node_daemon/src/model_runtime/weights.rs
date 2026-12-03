//! Where a model's weight files are on this node, from the named store alone (§4.8): the `cydir` must be complete
//! there, and each file's chunks must be Local Links into one file of the right size. No directory convention, and
//! nothing is fetched.

use buckyos_api::{ModelSpecSection, MODEL_FILE_ROLE_MMPROJ, MODEL_FILE_ROLE_MODEL};
use named_store::{ChunkStoreState, NamedDataMgr};
use ndn_lib::{load_named_obj, ChunkId, FileObject, ObjId};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WeightFiles {
    pub model: PathBuf,
    pub mmproj: Option<PathBuf>,
}

pub(crate) async fn locate(store: &NamedDataMgr, spec: &ModelSpecSection) -> Result<WeightFiles, String> {
    let dir = ObjId::new(&spec.content).map_err(|e| format!("model content `{}`: {e}", spec.content))?;
    if !dir.is_dir_object() {
        return Err(format!("model content {} is not a directory object", spec.content));
    }
    let complete = store.is_object_stored(&dir, None).await.unwrap_or(false);
    if !complete {
        return Err(format!("the weights {} are not complete in this node's named store", spec.content));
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

async fn file_path(store: &NamedDataMgr, dir: &ObjId, name: &str) -> Result<PathBuf, String> {
    let mut id = dir.clone();
    for part in name.split('/').filter(|p| !p.is_empty()) {
        id = store.get_dir_child(&id, part).await.map_err(|e| format!("{name}: {e}"))?;
    }
    let body = store.get_object(&id).await.map_err(|e| format!("{name}: {e}"))?;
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

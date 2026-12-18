use buckyos_api::{NodeStorageVolume, StorageVolumeRole};

#[derive(Default)]
struct Volumes(Vec<(String, NodeStorageVolume)>);

impl Volumes {
    fn add(&mut self, id: String, volume: NodeStorageVolume) {
        if let Some((_, existing)) = self.0.iter_mut().find(|(key, _)| *key == id) {
            for role in volume.roles {
                if !existing.roles.contains(&role) {
                    existing.roles.push(role);
                }
            }
        } else {
            self.0.push((id, volume));
        }
    }

    fn into_report(self) -> Vec<NodeStorageVolume> {
        self.0.into_iter().map(|(_, volume)| volume).collect()
    }
}

#[cfg(windows)]
fn sample(
    path: &std::path::Path,
    role: Option<StorageVolumeRole>,
) -> Option<(String, NodeStorageVolume)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    };

    if !path.is_absolute() || (role.is_some() && !path.exists()) {
        return None;
    }
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut mount = vec![0u16; 32768];
    let mut guid = [0u16; 64];
    let mut available_bytes = 0;
    let mut total_bytes = 0;
    unsafe {
        if GetVolumePathNameW(path.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) == 0
            || GetVolumeNameForVolumeMountPointW(
                mount.as_ptr(),
                guid.as_mut_ptr(),
                guid.len() as u32,
            ) == 0
            || GetDiskFreeSpaceExW(
                mount.as_ptr(),
                &mut available_bytes,
                &mut total_bytes,
                std::ptr::null_mut(),
            ) == 0
            || total_bytes == 0
        {
            return None;
        }
    }
    let mount = String::from_utf16_lossy(&mount[..mount.iter().position(|&c| c == 0)?]);
    let mount_point = mount
        .trim_start_matches(r"\\?\")
        .trim_end_matches('\\')
        .to_string();
    let id = String::from_utf16_lossy(&guid[..guid.iter().position(|&c| c == 0)?]);
    Some((
        id,
        NodeStorageVolume {
            mount_point,
            total_bytes,
            available_bytes,
            roles: role.into_iter().collect(),
        },
    ))
}

#[cfg(windows)]
pub(crate) fn collect() -> Vec<NodeStorageVolume> {
    let root = buckyos_kit::get_buckyos_root_dir();
    let mut volumes = Volumes::default();
    for (role, path) in [
        (StorageVolumeRole::Data, Some(root.join("data"))),
        (StorageVolumeRole::Storage, Some(root.join("storage"))),
        (StorageVolumeRole::Wslc, crate::wslc::storage_path()),
    ] {
        if let Some((id, volume)) = path.and_then(|path| sample(&path, Some(role))) {
            volumes.add(id, volume);
        }
    }
    for disk in sysinfo::Disks::new_with_refreshed_list().list() {
        if let Some((id, volume)) = sample(disk.mount_point(), None) {
            volumes.add(id, volume);
        }
    }
    volumes.into_report()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_share_roles_but_equal_size_volumes_stay_separate() {
        use StorageVolumeRole::{Data, Storage, Wslc};
        let disk = |mount: &str, roles| NodeStorageVolume {
            mount_point: mount.into(),
            total_bytes: 100,
            available_bytes: 0,
            roles,
        };
        let mut volumes = Volumes::default();
        volumes.add("one".into(), disk("D:", vec![Data]));
        volumes.add("one".into(), disk(r"C:\mount", vec![Wslc]));
        volumes.add("two".into(), disk("C:", vec![Storage]));
        volumes.add("one".into(), disk("D:", vec![]));
        let report = volumes.into_report();
        assert_eq!(report.len(), 2);
        assert_eq!(report[0].mount_point, "D:");
        assert_eq!(report[0].roles, [Data, Wslc]);
        assert_eq!(report[1].roles, [Storage]);
    }

    #[cfg(windows)]
    #[test]
    fn directory_and_file_resolve_to_the_same_local_volume() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("storage.vhdx");
        std::fs::write(&file, []).unwrap();
        let (directory_id, volume) = sample(dir.path(), Some(StorageVolumeRole::Data)).unwrap();
        assert_eq!(
            directory_id,
            sample(&file, Some(StorageVolumeRole::Wslc)).unwrap().0
        );
        assert!(volume.total_bytes > 0);
        assert!(volume.available_bytes <= volume.total_bytes);
        assert!(!volume.mount_point.is_empty());
    }
}

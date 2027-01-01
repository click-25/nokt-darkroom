//! Construct local-only folders without consulting removable media.
use super::*;

impl Folder {
    pub(crate) fn offline_collection(
        scan: ScanOutcome,
        files: HashMap<PhotoId, SidecarFile>,
        local_edits: HashMap<PhotoId, LocalSidecar>,
        shots: ShotIndex,
        t: &CancellationToken,
    ) -> Result<Self, StateError> {
        let luts = load_folder_luts(&files, t)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::Interrupted))?;
        Ok(Self {
            scan,
            files,
            local_edits,
            shots,
            luts,
            sources: HashMap::new(),
            unavailable: HashMap::new(),
            proxy: None,
        })
    }
    pub(crate) fn offline(
        entry: PhotoEntry,
        location: LocalSidecar,
        preview: workspaces::OfflinePreview,
    ) -> Result<Self, StateError> {
        let mut files = HashMap::new();
        let mut luts = HashMap::new();
        if let Some(file) = location.read_local()? {
            if file.params.calibration != preview.calibration {
                return Err(std::io::Error::other(
                    "Camera calibration changed. Reconnect the card.",
                )
                .into());
            }
            if let Some(path) = &file.params.lut_path {
                luts.insert(path.clone(), Arc::new(load_cube_lut(Path::new(path))?));
            }
            files.insert(entry.id, file);
        }
        Ok(Self {
            local_edits: HashMap::from([(entry.id, location)]),
            scan: ScanOutcome {
                entries: vec![entry],
                initial_index: 0,
                skipped_extensions: vec![],
            },
            files,
            luts,
            sources: HashMap::new(),
            shots: ShotIndex::default(),
            unavailable: HashMap::new(),
            proxy: Some(preview),
        })
    }
}

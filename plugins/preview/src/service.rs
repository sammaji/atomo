//! The `atomo.preview` service: capability URLs and previewer resolution.

use std::sync::Arc;
use std::time::Duration;

use atomo_kernel::{KernelResult, RegistrySnapshot};
use atomo_protocol::EntryKind;
use atomo_types::{rank, Associations, ResourceInfo, Types, SNIFF_LEN};
use atomo_vfs::{Url, Vfs, VfsError};
use parking_lot::RwLock;

use crate::grants::Grants;
use crate::http::{self, host_url};
use crate::{
    previewers_from, PreviewOpenResult, Previewer, PreviewerMatch, ASSOCIATIONS_SETTING,
    IDLE_SETTING, SCHEME,
};

/// The `atomo.preview` service.
pub struct Preview {
    pub(crate) vfs: Arc<Vfs>,
    types: Arc<Types>,
    pub(crate) grants: Grants,
    previewers: RwLock<Arc<Vec<Previewer>>>,
    associations: RwLock<Arc<Associations>>,
}

impl Preview {
    pub fn new(vfs: Arc<Vfs>, types: Arc<Types>) -> Preview {
        Preview {
            vfs,
            types,
            grants: Grants::default(),
            previewers: RwLock::new(Arc::new(Vec::new())),
            associations: RwLock::new(Arc::new(Associations::default())),
        }
    }

    /// Tokens unused for this long expire.
    pub fn set_idle_timeout(&self, idle: Duration) {
        self.grants.set_idle(idle);
    }

    pub fn set_previewers(&self, previewers: Vec<Previewer>) {
        *self.previewers.write() = Arc::new(previewers);
    }

    pub fn set_associations(&self, associations: Associations) {
        *self.associations.write() = Arc::new(associations);
    }

    /// Live tokens.
    pub fn grant_count(&self) -> usize {
        self.grants.len()
    }

    /// Drop expired tokens; returns how many.
    pub fn sweep(&self) -> usize {
        self.grants.sweep()
    }

    /// Mint a capability URL for `uri` (a file, or a symlink to one).
    pub async fn open(&self, uri: &str) -> KernelResult<PreviewOpenResult> {
        let url = self.vfs.canonicalize(uri)?;
        let entry = self.vfs.stat(&url).await?;
        if entry.is_navigable() {
            return Err(VfsError::IsADirectory(url.to_string()).into());
        }
        let name = atomo_vfs::uri::file_name(&url).unwrap_or_else(|| entry.name.to_string());
        let prefix = self.vfs.read(&url, 0, SNIFF_LEN).await?;
        let mime = self
            .types
            .detect_with_prefix(&name, &prefix)
            .mime
            .to_string();
        let token = self.grants.mint(url.clone(), mime.clone());
        let path = format!("{token}/{}", http::encode_segment(&name));
        Ok(PreviewOpenResult {
            token,
            url: host_url(SCHEME, &path),
            entry: atomo_vfs::entry_json(&url, &entry, None),
            mime,
        })
    }

    /// Revoke a token; `false` if it was unknown or already expired.
    pub fn close(&self, token: &str) -> bool {
        self.grants.revoke(token)
    }

    /// The canonical URI a live token is bound to.
    pub fn uri_of(&self, token: &str) -> Option<Url> {
        self.grants.get(token, false).map(|g| g.uri)
    }

    /// Applicable previewers for `uri`, winner first.
    pub async fn resolve(&self, uri: &str) -> KernelResult<Vec<PreviewerMatch>> {
        let url = self.vfs.canonicalize(uri)?;
        let entry = self.vfs.stat(&url).await?;
        let previewers = self.previewers.read().clone();
        let associations = self.associations.read().clone();
        let name = atomo_vfs::uri::file_name(&url).unwrap_or_else(|| entry.name.to_string());
        let is_file = !entry.is_navigable();
        let prefix = if is_file && previewers.iter().any(|p| p.selector.needs_prefix()) {
            self.vfs.read(&url, 0, SNIFF_LEN).await.ok()
        } else {
            None
        };
        let mime = match &prefix {
            Some(p) => self.types.detect_with_prefix(&name, p).mime,
            None => self.types.detect(&name, !is_file).mime,
        };
        let path = percent_encoding::percent_decode_str(url.path())
            .decode_utf8_lossy()
            .into_owned();
        let kind = match entry.kind {
            EntryKind::Symlink if entry.link_to_dir => EntryKind::Directory,
            EntryKind::Symlink => EntryKind::File,
            k => k,
        };
        let mut info = ResourceInfo::new(&name, kind)
            .scheme(url.scheme())
            .path(&path)
            .mime(&mime)
            .size(entry.size)
            .types(&self.types);
        if let Some(p) = &prefix {
            info = info.prefix(p);
        }
        Ok(rank(&previewers, &info, &associations)
            .into_iter()
            .enumerate()
            .map(|(i, r)| {
                let p = r.candidate;
                PreviewerMatch {
                    id: p.id.clone(),
                    title: p.title.clone(),
                    plugin: p.plugin.clone(),
                    render: p.render,
                    surfaces: p.surfaces.clone(),
                    priority: p.priority,
                    streaming: p.streaming,
                    max_size: p.max_size,
                    too_large: !p.streaming && p.max_size.is_some_and(|m| entry.size > m),
                    is_default: i == 0,
                    associated: r.associated,
                    specificity: r.specificity,
                }
            })
            .collect())
    }

    pub(crate) fn reload(
        &self,
        registry: &RegistrySnapshot,
        setting: impl Fn(&str) -> Option<serde_json::Value>,
    ) {
        self.set_previewers(previewers_from(registry));
        self.set_associations(Associations::from_value(
            setting(ASSOCIATIONS_SETTING).as_ref(),
        ));
        if let Some(secs) = setting(IDLE_SETTING).and_then(|v| v.as_u64()) {
            self.set_idle_timeout(Duration::from_secs(secs));
        }
    }
}

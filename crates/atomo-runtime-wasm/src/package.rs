//! Reading a WASM package and checking its component against its manifest.

use std::path::{Component as PathComponent, Path, PathBuf};
use std::sync::Arc;

use atomo_kernel::KernelError;

use crate::check::{self, World};
use crate::limits::Limits;

/// Largest component accepted.
pub const MAX_COMPONENT_BYTES: usize = 64 << 20;

/// A component that passed the static checks, ready to be prepared.
#[derive(Debug, Clone)]
pub struct Package {
    pub id: String,
    pub world: World,
    pub sha256: [u8; 32],
    pub bytes: Arc<[u8]>,
    pub surface: check::Surface,
    pub limits: Limits,
}

pub(crate) fn invalid(id: &str, message: impl std::fmt::Display) -> KernelError {
    KernelError::new("invalidPackage", format!("{id}: {message}"))
}

/// `backend.module` resolved inside `dir` (relative, no `..`).
pub fn module_path(dir: &Path, module: &str) -> Result<PathBuf, String> {
    let rel = Path::new(module);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| !matches!(c, PathComponent::Normal(_) | PathComponent::CurDir))
    {
        return Err(format!(
            "backend.module `{module}` must be a relative path inside the package"
        ));
    }
    Ok(dir.join(rel))
}

/// The component bytes of an unpacked package, refusing oversized files.
pub fn read_component(dir: &Path, module: &str) -> Result<Arc<[u8]>, String> {
    let path = module_path(dir, module)?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() as usize > MAX_COMPONENT_BYTES {
        return Err(format!(
            "{} is larger than {MAX_COMPONENT_BYTES} bytes",
            path.display()
        ));
    }
    Ok(std::fs::read(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .into())
}

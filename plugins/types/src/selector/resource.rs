use atomo_protocol::EntryKind;

use crate::Types;

/// What a selector is matched against. Borrowed and cheap to build per row.
#[derive(Debug, Clone, Copy)]
pub struct ResourceInfo<'a> {
    /// The file name (last path segment, decoded).
    pub name: &'a str,
    pub kind: EntryKind,
    /// URI scheme (`file`, `sftp`…); empty when unknown.
    pub scheme: &'a str,
    /// The decoded path, for globs that contain `/`; the name is used when absent.
    pub path: Option<&'a str>,
    /// Detected MIME type. When absent and `types` is set, it is detected from the name.
    pub mime: Option<&'a str>,
    pub size: Option<u64>,
    pub provider_caps: &'a [String],
    /// Leading content bytes, for `magic` criteria.
    pub prefix: Option<&'a [u8]>,
    /// Resolves MIME aliases and parent chains.
    pub types: Option<&'a Types>,
}

impl<'a> ResourceInfo<'a> {
    pub fn new(name: &'a str, kind: EntryKind) -> Self {
        ResourceInfo {
            name,
            kind,
            scheme: "",
            path: None,
            mime: None,
            size: None,
            provider_caps: &[],
            prefix: None,
            types: None,
        }
    }

    pub fn scheme(mut self, scheme: &'a str) -> Self {
        self.scheme = scheme;
        self
    }
    pub fn path(mut self, path: &'a str) -> Self {
        self.path = Some(path);
        self
    }
    pub fn mime(mut self, mime: &'a str) -> Self {
        self.mime = Some(mime);
        self
    }
    pub fn size(mut self, size: u64) -> Self {
        self.size = Some(size);
        self
    }
    pub fn provider_caps(mut self, caps: &'a [String]) -> Self {
        self.provider_caps = caps;
        self
    }
    pub fn prefix(mut self, prefix: &'a [u8]) -> Self {
        self.prefix = Some(prefix);
        self
    }
    pub fn types(mut self, types: &'a Types) -> Self {
        self.types = Some(types);
        self
    }
}

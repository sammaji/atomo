//! The plugin API methods `vfs.stat`, `vfs.list`, `vfs.read`, `vfs.write`
//! and `vfs.diskUsage`, run in the caller's scope.

use std::sync::Arc;
use std::time::{Duration, Instant};

use atomo_kernel::{ActivationContext, CallContext, Kernel, KernelError, KernelResult};
use atomo_protocol::{
    DiskUsageEvent, DiskUsageParams, DiskUsageResult, ReadEncoding, UriParams, VfsEntry,
    VfsReadParams, VfsReadResult, VfsWriteParams,
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::codec::{base64, decode_base64};
use super::versioned::Expect;
use super::{caller_principal, ScopedVfs};
use crate::{entry_json, uri, EntryKind, Vfs, VfsError};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListArgs {
    uri: String,
    #[serde(default)]
    cursor: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ListPage {
    entries: Vec<VfsEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<usize>,
    done: bool,
}

/// Most entries one `vfs.list` page returns.
pub const LIST_PAGE_MAX: usize = 5000;
/// Most bytes one base64 `vfs.read` call returns.
pub const READ_MAX: usize = 1 << 20;
/// Largest file `vfs.read` returns as text.
pub const TEXT_MAX: usize = 8 << 20;
/// Largest content one `vfs.write` call takes.
pub const WRITE_MAX: usize = 16 << 20;
/// Deepest `maxDepth` a disk-usage scan reports.
const USAGE_MAX_DEPTH: u32 = 32;
const USAGE_DEFAULT_DEPTH: u32 = 6;
const USAGE_DEFAULT_MIN_FRACTION: f64 = 0.002;
const USAGE_PROGRESS_EVERY: Duration = Duration::from_millis(100);

fn version_text(version: u64) -> String {
    format!("{version:016x}")
}

/// Register the plugin API methods.
pub(crate) fn register_api(ctx: &mut ActivationContext<'_>, vfs: Arc<Vfs>) {
    let broker = ctx.kernel().broker().clone();
    let scoped = {
        let vfs = vfs.clone();
        move |call: &CallContext| vfs.scoped(&broker, caller_principal(call))
    };

    let s = scoped.clone();
    ctx.api("vfs.stat", move |call, p: UriParams| {
        let v = s(&call);
        async move {
            let url = uri::canonicalize(&p.uri)?;
            let entry = v.stat(&url).await?;
            let target = if entry.kind == EntryKind::Symlink {
                v.read_link(&url).await.ok()
            } else {
                None
            };
            Ok(entry_json(&url, &entry, target))
        }
    });

    let s = scoped.clone();
    ctx.api("vfs.list", move |call, p: ListArgs| {
        let v = s(&call);
        async move {
            let dir = uri::canonicalize(&p.uri)?;
            let mut all = v.list_all(&dir).await?;
            all.sort_by(|a, b| a.name.cmp(&b.name));
            let start = p.cursor.unwrap_or(0).min(all.len());
            let limit = p.limit.unwrap_or(1000).clamp(1, LIST_PAGE_MAX);
            let end = (start + limit).min(all.len());
            let entries = all[start..end]
                .iter()
                .filter_map(|e| {
                    uri::join(&dir, &e.name)
                        .ok()
                        .map(|u| entry_json(&u, e, None))
                })
                .collect();
            Ok(ListPage {
                entries,
                next: (end < all.len()).then_some(end),
                done: end >= all.len(),
            })
        }
    });

    let s = scoped.clone();
    ctx.api("vfs.read", move |call, p: VfsReadParams| {
        let v = s(&call);
        async move { read(&v, p).await }
    });

    let s = scoped.clone();
    ctx.api("vfs.write", move |call, p: VfsWriteParams| {
        let v = s(&call);
        async move { write(&v, p).await }
    });

    let s = scoped;
    let kernel = ctx.kernel();
    ctx.api("vfs.diskUsage", move |call, p: DiskUsageParams| {
        let (v, kernel) = (s(&call), kernel.clone());
        async move { disk_usage(&kernel, &v, &call, p).await }
    });
}

async fn read(v: &ScopedVfs, p: VfsReadParams) -> KernelResult<VfsReadResult> {
    let mut reader = v.open_reader(&p.uri).await?;
    let version = version_text(reader.entry().version);
    match p.encoding {
        ReadEncoding::Base64 => {
            let len = p.length.unwrap_or(64 << 10).min(READ_MAX);
            let bytes = reader.read_at(p.offset, len).await?;
            Ok(VfsReadResult {
                data: Some(base64(&bytes)),
                text: None,
                size: bytes.len() as f64,
                eof: bytes.len() < len,
                version,
            })
        }
        ReadEncoding::Utf8 => {
            let too_large = || VfsError::TooLarge(format!("{} is over {TEXT_MAX} bytes", p.uri));
            if reader.entry().size > TEXT_MAX as u64 {
                return Err(too_large().into());
            }
            let mut bytes = Vec::new();
            loop {
                let chunk = reader.read_at(bytes.len() as u64, READ_MAX).await?;
                if chunk.is_empty() {
                    break;
                }
                bytes.extend_from_slice(&chunk);
                if bytes.len() > TEXT_MAX {
                    return Err(too_large().into());
                }
            }
            let size = bytes.len() as f64;
            let text = String::from_utf8(bytes).map_err(|_| {
                KernelError::new("invalidEncoding", format!("{} is not UTF-8 text", p.uri))
            })?;
            Ok(VfsReadResult {
                data: None,
                text: Some(text),
                size,
                eof: true,
                version,
            })
        }
    }
}

async fn write(v: &ScopedVfs, p: VfsWriteParams) -> KernelResult<VfsEntry> {
    let data = match (p.text, p.base64) {
        (Some(text), None) => text.into_bytes(),
        (None, Some(b64)) => decode_base64(&b64)
            .ok_or_else(|| KernelError::invalid_params("`base64` is not valid base64"))?,
        _ => {
            return Err(KernelError::invalid_params(
                "pass exactly one of `text` and `base64`",
            ))
        }
    };
    if data.len() > WRITE_MAX {
        return Err(VfsError::TooLarge(format!("writes are limited to {WRITE_MAX} bytes")).into());
    }
    let expect = match p.expect_version.as_deref() {
        None => Expect::Anything,
        Some(text) => Expect::Version(
            u64::from_str_radix(text, 16)
                .map_err(|_| KernelError::invalid_params(format!("`{text}` is not a version")))?,
        ),
    };
    let url = uri::canonicalize(&p.uri)?;
    let entry = v.write_file(&url, data, expect).await?;
    Ok(entry_json(&url, &entry, None))
}

async fn disk_usage(
    kernel: &Kernel,
    v: &ScopedVfs,
    call: &CallContext,
    p: DiskUsageParams,
) -> KernelResult<DiskUsageResult> {
    let started = Instant::now();
    let root = uri::canonicalize(&p.uri)?;
    let depth = p
        .max_depth
        .unwrap_or(USAGE_DEFAULT_DEPTH)
        .min(USAGE_MAX_DEPTH);
    let cancel = kernel.call_cancellation(call);
    let scan = v.usage_scan(&root, depth as usize, cancel.token().child_token());
    let progress = scan.progress.clone();
    let done = CancellationToken::new();
    let _stop_reporting = done.clone().drop_guard();
    if let Some(sink) = call.sink.clone() {
        let progress = progress.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(USAGE_PROGRESS_EVERY);
            every.tick().await;
            loop {
                tokio::select! {
                    _ = every.tick() => {
                        let event = DiskUsageEvent::Progress {
                            scanned: progress.scanned() as f64,
                            bytes: progress.bytes() as f64,
                        };
                        sink(serde_json::to_value(event).expect("progress serializes"));
                    }
                    _ = done.cancelled() => break,
                }
            }
        });
    }
    let tree = v.usage(&root, scan).await?;
    let min_fraction = p.min_fraction.unwrap_or(USAGE_DEFAULT_MIN_FRACTION);
    Ok(DiskUsageResult {
        root: tree.prune(&root, min_fraction),
        scanned: progress.scanned() as f64,
        bytes: progress.bytes() as f64,
        errors: progress.errors() as f64,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    })
}

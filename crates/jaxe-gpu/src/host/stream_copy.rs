//! A COPY timeline for new texture-event resources. No existing readers, mip
//! operations or in-place refreshes. Graphics waits immediately before it
//! submits the first COMMON -> shader-read transition for this batch.
use super::*;
use std::sync::atomic::AtomicU64;

struct Timeline {
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    last: AtomicU64,
}

fn timeline() -> Option<&'static Timeline> {
    static QUEUE: OnceLock<Option<Timeline>> = OnceLock::new();
    QUEUE
        .get_or_init(|| {
            if std::env::var("JAXE_TEXTURE_QUEUE").as_deref() != Ok("1") {
                return None;
            }
            let h = host()?;
            // SAFETY: independent copy queue and fence on the host device.
            unsafe {
                let queue = h
                    .device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                        Type: D3D12_COMMAND_LIST_TYPE_COPY,
                        ..Default::default()
                    })
                    .ok()?;
                let fence = h.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?;
                Some(Timeline {
                    queue,
                    fence,
                    last: AtomicU64::new(0),
                })
            }
        })
        .as_ref()
}
pub(crate) fn enabled() -> bool {
    timeline().is_some()
}

pub(super) struct Batch {
    list: Option<Small>,
    copies: usize,
}

impl Batch {
    pub(super) fn new() -> Self {
        Self {
            list: None,
            copies: 0,
        }
    }
    pub(super) fn list(&mut self, host: &Host, count: usize) -> &ID3D12GraphicsCommandList {
        self.copies += count;
        &self
            .list
            .get_or_insert_with(|| {
                let kind = crate::allocators::COPY;
                let list = host
                    .closed_list(kind)
                    .unwrap_or_else(|| fail(format_args!("no list for texture copy")));
                let lease = crate::allocators::open(kind, &list)
                    .unwrap_or_else(|e| fail(format_args!("texture copy open: {e}")));
                (lease, list)
            })
            .1
    }
    pub(super) fn finish(self, host: &Host) -> windows::core::Result<Option<Small>> {
        let Some((lease, list)) = self.list else {
            return Ok(None);
        };
        let timeline = timeline().expect("texture created for the dedicated queue");
        // SAFETY: serialized by the host submission lock. The fresh destinations
        // were created COMMON and decay back to COMMON on this queue. The buffers,
        // textures and allocator stay live through the dependent graphics flight.
        unsafe {
            list.Close()?;
            lease.closed();
            crate::paging::execute(&timeline.queue, &[Some(list.cast()?)]);
            let value = timeline.last.fetch_add(1, Ordering::Relaxed) + 1;
            timeline.queue.Signal(&timeline.fence, value)?;
            host.queues[crate::queues::GRAPHICS].Wait(&timeline.fence, value)?;
            if value == 1 || value % 1024 == 0 {
                tracing::info!(
                    batches = value,
                    subresources = self.copies,
                    "dedicated texture copy and dependent graphics wait"
                );
            }
        }
        Ok(Some((lease, list)))
    }
}

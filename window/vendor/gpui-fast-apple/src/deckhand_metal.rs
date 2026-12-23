// DECKHAND: Metal device/queue handle export and post-commit completion hook for Wave 1
// zero-copy IOSurface frame rings (`dh_frames_serve_start`, `dh_frames_committed` in
// `src/native/frames_macos.m`).
#![cfg(any(target_os = "macos", target_os = "ios"))]

use std::ffi::c_void;
use std::sync::Arc;
#[cfg(debug_assertions)]
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
#[cfg(debug_assertions)]
use objc2_metal::MTLTexture;
use objc2_metal::{MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandQueue, MTLDevice};
use parking_lot::RwLock;

/// Raw Objective-C Metal handles (`id<MTLDevice>`, its `registryID`, and the shared
/// `id<MTLCommandQueue>`) retained for the life of the process.
///
/// The pointers match what `dh_frames_serve_start(void* mtl_device)` and
/// `dh_frames_committed(void* mtl_queue)` bridge as `(__bridge id<...>)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MetalHandles {
    pub device: *mut c_void,
    pub device_registry_id: u64,
    pub command_queue: *mut c_void,
}

// SAFETY: Apple's Metal `MTLDevice` and `MTLCommandQueue` are thread-safe by specification,
// and their Objective-C objects are retained inside `RETAINED_HANDLES`.
unsafe impl Send for MetalHandles {}
unsafe impl Sync for MetalHandles {}

struct RetainedHandles {
    _device: Retained<ProtocolObject<dyn MTLDevice>>,
    _command_queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    raw: MetalHandles,
}

// SAFETY: `MTLDevice` and `MTLCommandQueue` are thread-safe Objective-C objects.
unsafe impl Send for RetainedHandles {}
unsafe impl Sync for RetainedHandles {}

static RETAINED_HANDLES: RwLock<Option<RetainedHandles>> = RwLock::new(None);

/// Callback invoked strictly after GPUI calls `[commandBuffer commit]` on a Metal frame.
/// Receives the raw `id<MTLCommandQueue>` pointer (`void* mtl_queue`) for the committed frame.
pub type PostCommitHook = Arc<dyn Fn(*mut c_void) + Send + Sync>;

type HookList = Arc<[(u64, PostCommitHook)]>;

static NEXT_HOOK_ID: AtomicU64 = AtomicU64::new(1);
static HOOK_COUNT: AtomicUsize = AtomicUsize::new(0);
static POST_COMMIT_HOOKS: RwLock<Option<HookList>> = RwLock::new(None);

/// Guard returned by [`register_post_commit_hook`]; unregisters the hook on drop.
pub struct PostCommitGuard {
    id: u64,
}

impl Drop for PostCommitGuard {
    fn drop(&mut self) {
        unregister_post_commit_hook(self.id);
    }
}

pub(crate) fn register_handles(
    device: &Retained<ProtocolObject<dyn MTLDevice>>,
    command_queue: &Retained<ProtocolObject<dyn MTLCommandQueue>>,
) {
    let mut guard = RETAINED_HANDLES.write();
    if guard.is_some() {
        return;
    }
    let raw = MetalHandles {
        device: (std::ptr::from_ref::<ProtocolObject<dyn MTLDevice>>(&**device))
            .cast_mut()
            .cast::<c_void>(),
        device_registry_id: device.registryID(),
        command_queue: (std::ptr::from_ref::<ProtocolObject<dyn MTLCommandQueue>>(
            &**command_queue,
        ))
        .cast_mut()
        .cast::<c_void>(),
    };
    *guard = Some(RetainedHandles {
        _device: device.clone(),
        _command_queue: command_queue.clone(),
        raw,
    });
}

/// Returns the active GPUI Metal device and shared command queue handles once a renderer
/// has initialized.
pub fn metal_handles() -> Option<MetalHandles> {
    RETAINED_HANDLES.read().as_ref().map(|h| h.raw)
}

/// Installs `next` and hands back the list it replaces. The caller drops that one with the lock
/// released: a hook's closure may own another hook's [`PostCommitGuard`], whose drop locks again.
#[must_use]
fn replace_hooks(guard: &mut Option<HookList>, next: Vec<(u64, PostCommitHook)>) -> Option<HookList> {
    HOOK_COUNT.store(next.len(), Ordering::Release);
    let next = (!next.is_empty()).then(|| Arc::from(next));
    std::mem::replace(guard, next)
}

/// Registers a callback invoked immediately after every GPUI Metal frame `commit()`.
/// Dropping the returned [`PostCommitGuard`] unregisters the callback.
pub fn register_post_commit_hook(
    hook: impl Fn(*mut c_void) + Send + Sync + 'static,
) -> PostCommitGuard {
    let id = NEXT_HOOK_ID.fetch_add(1, Ordering::Relaxed);
    let hook: PostCommitHook = Arc::new(hook);
    let mut guard = POST_COMMIT_HOOKS.write();
    let mut next: Vec<(u64, PostCommitHook)> = guard
        .as_ref()
        .map(|list| list.iter().cloned().collect())
        .unwrap_or_default();
    next.push((id, hook));
    let old = replace_hooks(&mut guard, next);
    drop(guard);
    drop(old);
    PostCommitGuard { id }
}

fn unregister_post_commit_hook(id: u64) {
    let mut guard = POST_COMMIT_HOOKS.write();
    let Some(list) = guard.as_ref() else {
        return;
    };
    let next: Vec<(u64, PostCommitHook)> = list
        .iter()
        .filter(|(existing_id, _)| *existing_id != id)
        .cloned()
        .collect();
    let old = replace_hooks(&mut guard, next);
    drop(guard);
    drop(old);
}

/// Invoked by `MetalRenderer` strictly after `command_buffer.commit()`: a hook's own command
/// buffer on the queue then completes after this frame's.
#[inline]
pub(crate) fn notify_post_commit(
    command_queue: &ProtocolObject<dyn MTLCommandQueue>,
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
) {
    debug_assert!(
        command_buffer.status().0 >= MTLCommandBufferStatus::Committed.0,
        "notify_post_commit before the frame's commit(): {:?}",
        command_buffer.status()
    );
    // Fast path: 1 atomic load when no hook is installed (zero lock, zero allocation).
    if HOOK_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let hooks = {
        let guard = POST_COMMIT_HOOKS.read();
        guard.clone()
    };
    let Some(hooks) = hooks else {
        return;
    };
    let queue_ptr = std::ptr::from_ref::<ProtocolObject<dyn MTLCommandQueue>>(command_queue)
        .cast_mut()
        .cast::<c_void>();
    for (_, hook) in hooks.iter() {
        hook(queue_ptr);
    }
}

/// `IOSurfaceGetID` of the `IOSurface` behind the last BGRA8 fragment texture (0 = it had none).
#[cfg(debug_assertions)]
static BGRA_SURFACE_ID: AtomicU32 = AtomicU32::new(0);

/// Records what a BGRA8 surface's bound texture reads from. A copy of the pixels in a texture of
/// its own has no `IOSurface`. Debug builds only.
#[cfg(debug_assertions)]
pub(crate) fn note_bgra_surface_texture(texture: &ProtocolObject<dyn MTLTexture>) {
    let id = texture.iosurface().map_or(0, |surface| surface.id());
    BGRA_SURFACE_ID.store(id, Ordering::Relaxed);
}

/// The `IOSurfaceID` behind the BGRA8 texture last bound to the fragment shader since the last
/// call; 0 if none was bound or it had no `IOSurface`.
#[cfg(debug_assertions)]
pub fn take_bgra_surface_iosurface_id() -> u32 {
    BGRA_SURFACE_ID.swap(0, Ordering::Relaxed)
}

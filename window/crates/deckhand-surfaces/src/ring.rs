//! One tab's ring of three shared surfaces (docs/ENGINE-BRIDGE.md §2, src/frames.odin): which
//! generations are alive, which slot is on screen, and when a slot or a ring goes back.
//!
//! A slot is the producer's until its FRAME. Then it is this ring's:
//!
//! - *waiting*, until the next draw takes it. A newer frame before that sends it straight back: it
//!   was never drawn.
//! - *shown*, once a draw took it ([`FrameRing::present`]). The next one retires it: RELEASE goes
//!   out after the window's next commit, when the GPU is done with every frame before it.
//!
//! So at most two slots are held and one is always the producer's or on its way there.

use std::marker::PhantomData;
use std::rc::Rc;

use gpui_kit::App;

use crate::sys::{self, Acquired, PixelBuffer};

pub const SLOTS: usize = 3;
/// Generations the native side keeps per tab (PDF_RINGS).
const GENERATIONS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceError {
    /// No window has drawn yet: there is no Metal device to share.
    NoRenderer,
    /// The frame service is refused (the bootstrap name), or this platform has none.
    NoService,
    /// The tab has a ring already.
    InUse,
    /// Every channel is taken (64).
    NoRoom,
}

impl std::fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoRenderer => "no window has drawn yet",
            Self::NoService => "no frame service on this machine",
            Self::InUse => "the tab has a frame ring already",
            Self::NoRoom => "too many tabs with frame rings",
        })
    }
}

impl std::error::Error for SurfaceError {}

/// window.facts' frames_service and frames_device: where apps connect, and the GPU to render on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameService {
    pub name: String,
    pub device: u64,
}

/// Starts the service at its first call. It lives as long as the process.
pub fn frame_service(_: &App) -> Result<FrameService, SurfaceError> {
    if !sys::start().ok_or(SurfaceError::NoRenderer)? {
        return Err(SurfaceError::NoService);
    }
    let (name, device) = sys::service();
    Ok(FrameService { name, device })
}

/// A finished frame. `width` and `height`: its pixels, from the slot's top left (a local ring's
/// slots may be larger).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub generation: u32,
    pub slot: u32,
    pub seq: u64,
    pub tick: u64,
    pub width: u32,
    pub height: u32,
    /// device px per logical px it was made for
    pub scale: f32,
    recv_ms: f64,
}

impl Frame {
    fn same_slot(&self, other: &Frame) -> bool {
        (self.generation, self.slot) == (other.generation, other.slot)
    }
}

/// What [`FrameRing::poll`] found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Polled {
    /// The app's HELLO was accepted.
    pub connected: bool,
    /// A HELLO was refused: a wrong key, or a sender outside the app's process group.
    pub rejected: bool,
    /// The app's end of the channel died. Stays until the next HELLO.
    pub dead: bool,
    /// A send to the app timed out: nothing more is sent. Stays until the next HELLO.
    pub stalled: bool,
    /// A frame came: draw it ([`FrameRing::present`]) or give it back ([`FrameRing::discard`]).
    pub frame: bool,
}

struct Generation {
    id: u32,
    width: u32,
    height: u32,
    scale: f32,
    /// made at a slot's first draw and used for all of them
    buffers: [Option<PixelBuffer>; SLOTS],
    /// a dead app's: only the shown slot is left
    partial: bool,
}

/// A tab's ring. The UI thread's only.
pub struct FrameRing {
    tab_id: u64,
    local: bool,
    generations: Vec<Generation>,
    /// the one the producer renders into now; 0: none, or no app
    current: u32,
    /// the newest the app gave back (RING_DONE)
    done: u32,
    /// the newest it drew into: it is through with the older ones
    drawn: u32,
    shown: Option<Frame>,
    waiting: Option<Frame>,
    presented: u64,
    /// frames committed when a slot was last retired
    retired_at: Option<u64>,
    _ui_thread: PhantomData<Rc<()>>,
}

impl FrameRing {
    fn new(tab_id: u64, local: bool) -> Self {
        Self { tab_id, local, generations: Vec::new(), current: 0, done: 0, drawn: 0, shown: None, waiting: None, presented: 0, retired_at: None, _ui_thread: PhantomData }
    }

    /// A ring for another process: it connects over Mach with [`FrameRing::key_hex`].
    pub fn for_app(tab_id: u64, cx: &App) -> Result<Self, SurfaceError> {
        frame_service(cx)?;
        if sys::chan_key(tab_id).is_some() {
            return Err(SurfaceError::InUse);
        }
        if !sys::chan_open(tab_id) {
            return Err(SurfaceError::NoRoom);
        }
        Ok(Self::new(tab_id, false))
    }

    /// A ring this process draws into itself (CEF's paints): [`FrameRing::acquire`], then
    /// [`FrameRing::submit`], or the same calls in C (`dh_frames_local_*`, by tab id).
    pub fn local(tab_id: u64, _: &App) -> Result<Self, SurfaceError> {
        if sys::chan_key(tab_id).is_some() {
            return Err(SurfaceError::InUse);
        }
        match sys::local_open(tab_id) {
            None => Err(SurfaceError::NoRenderer),
            Some(false) => Err(if cfg!(target_os = "macos") { SurfaceError::NoRoom } else { SurfaceError::NoService }),
            Some(true) => Ok(Self::new(tab_id, true)),
        }
    }

    pub fn tab_id(&self) -> u64 {
        self.tab_id
    }

    // ---- the app ----

    /// The channel's key, for the app's hello reply only (window.tab_facts' frames_key). Never log it.
    pub fn key_hex(&self) -> String {
        sys::chan_key(self.tab_id).map(|key| key.iter().map(|b| format!("{b:02x}")).collect()).unwrap_or_default()
    }

    /// The process the frames come from: the leader of its own session and process group.
    pub fn set_process(&mut self, pid: i32) {
        sys::chan_set_proc(self.tab_id, pid);
    }

    /// The app is gone. Its last frame stays, everything else is freed.
    pub fn app_gone(&mut self) {
        sys::chan_stop(self.tab_id);
        self.current = 0;
        if self.waiting.is_some() {
            self.shown = self.waiting.take(); // no RELEASE: nobody is there to take it
        }
        if let Some(shown) = self.shown
            && let Some(g) = self.generations.iter_mut().find(|g| g.id == shown.generation)
        {
            for (slot, buffer) in g.buffers.iter_mut().enumerate() {
                if slot != shown.slot as usize {
                    *buffer = None;
                }
            }
            g.partial = true;
            sys::ring_free(self.tab_id, shown.generation, Some(shown.slot));
        }
        self.collect();
    }

    /// The channel for a new process, with a new key. The last one's frame stays until its first.
    pub fn restart(&mut self) -> bool {
        self.app_gone();
        sys::chan_open(self.tab_id)
    }

    // ---- rings ----

    /// A new ring of this size (device px); the producer moves to it at its next frame. False: no
    /// room until the app gives one back.
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) -> bool {
        if self.local && width > 0 && height > 0 {
            self.current = 0; // its producer is on this thread and is through with it: no RING_DONE
            self.collect();
        }
        let id = if width == 0 || height == 0 { 0 } else { sys::ring_new(self.tab_id, width, height, scale) };
        if id == 0 {
            return false;
        }
        self.generations.push(Generation { id, width, height, scale, buffers: [const { None }; SLOTS], partial: false });
        self.current = id;
        self.check();
        true
    }

    /// The current ring's size and scale.
    pub fn size(&self) -> Option<(u32, u32, f32)> {
        self.generation(self.current).map(|g| (g.width, g.height, g.scale))
    }

    /// The current ring's generation, 0: none.
    pub fn current(&self) -> u32 {
        self.current
    }

    /// The newest generation the app gave back.
    pub(crate) fn done(&self) -> u32 {
        self.done
    }

    fn generation(&self, id: u32) -> Option<&Generation> {
        self.generations.iter().find(|g| g.id == id)
    }

    /// Frees the generations nobody uses: not drawn here, and given back by the app (it said so, or
    /// it drew into a newer one) or left by one that died. A scene or a GPU frame that still has a
    /// surface keeps it alive by itself.
    fn collect(&mut self) {
        let (tab_id, current, given_back) = (self.tab_id, self.current, self.done.max(self.drawn.saturating_sub(1)));
        let held = [self.shown, self.waiting].map(|f| f.map_or(0, |f| f.generation));
        self.generations.retain(|g| {
            let free = !held.contains(&g.id) && g.id != current && (current == 0 || g.partial || g.id <= given_back);
            if free {
                sys::ring_free(tab_id, g.id, None);
            }
            !free
        });
        self.check();
    }

    // ---- frames ----

    /// Takes what arrived.
    pub fn poll(&mut self) -> Polled {
        let Some(p) = sys::poll(self.tab_id) else { return Polled::default() };
        self.done = self.done.max(p.done_gen);
        let mut polled =
            Polled { connected: p.flags & sys::CONNECTED != 0, rejected: p.flags & sys::REJECTED != 0, dead: p.flags & sys::DEAD != 0, stalled: p.flags & sys::STALLED != 0, frame: false };
        if p.has_frame != 0
            && p.generation == self.current
            && let Some(g) = self.generation(p.generation)
        {
            let size = |content: u32, slot: u32| if content == 0 { slot } else { content.min(slot) };
            let frame =
                Frame { generation: p.generation, slot: p.slot, seq: p.seq, tick: p.tick, width: size(p.content_w, g.width), height: size(p.content_h, g.height), scale: g.scale, recv_ms: p.recv_ms };
            // the app sent the waiting slot again: it is still held, not given back
            if self.waiting.is_some_and(|w| w.same_slot(&frame)) {
                self.waiting = None;
            }
            self.discard();
            self.waiting = Some(frame);
            self.drawn = frame.generation;
            polled.frame = true;
        }
        self.collect();
        polled
    }

    /// Gives the waiting frame back undrawn (a hidden tab's).
    pub fn discard(&mut self) {
        if let Some(w) = self.waiting.take()
            && !self.shown.is_some_and(|s| s.same_slot(&w))
        {
            sys::release_now(self.tab_id, w.generation, w.slot);
        }
    }

    /// The frame to draw now, for the window's paint: the waiting one becomes the shown one, and
    /// the slot it replaces goes back once the GPU is done with the frames that sampled it.
    pub fn present(&mut self) -> Option<(&PixelBuffer, Frame)> {
        if let Some(w) = self.waiting.take()
            && self.buffer(&w).is_some()
        {
            if let Some(old) = self.shown.replace(w)
                && !old.same_slot(&w)
            {
                sys::retire(self.tab_id, old.generation, old.slot);
                // Two retired and no commit between: the window draws scenes it does not show (it is
                // covered, or gets no drawable). Waiting for one would hold all three slots, and an
                // app without a slot sends nothing that would draw again. No scene yet to be
                // committed has either slot, so they need only the frames committed before.
                let commits = sys::commits();
                if self.retired_at.replace(commits) == Some(commits) {
                    sys::flush();
                }
            }
            sys::shown(self.tab_id, w.recv_ms);
            self.presented += 1;
            self.collect();
        }
        let shown = self.shown?;
        self.buffer(&shown).map(|b| (b, shown))
    }

    /// [`FrameRing::present`] for a tab no window draws: what it replaces goes back behind the
    /// frames committed so far.
    pub fn present_hidden(&mut self) {
        self.present();
        sys::flush();
    }

    /// The frame's surface as Core Video sees it, made once per slot.
    fn buffer(&mut self, frame: &Frame) -> Option<&PixelBuffer> {
        let tab_id = self.tab_id;
        let slot = self.generations.iter_mut().find(|g| g.id == frame.generation)?.buffers.get_mut(frame.slot as usize)?;
        if slot.is_none() {
            *slot = PixelBuffer::of_slot(tab_id, frame.generation, frame.slot);
        }
        slot.as_ref()
    }

    /// The newest frame held: the one on screen, or the one the next draw takes.
    pub fn newest(&self) -> Option<Frame> {
        self.waiting.or(self.shown)
    }

    /// Frames that were drawn.
    pub fn presented(&self) -> u64 {
        self.presented
    }

    /// `IOSurfaceGetID` of the shown slot's surface.
    pub fn surface_id(&self) -> Option<u32> {
        let shown = self.shown?;
        self.generation(shown.generation)?.buffers[shown.slot as usize].as_ref().map(PixelBuffer::surface_id)
    }

    /// BGRA rows of `[x, y, w, h]` (px) of the newest frame. The slot is held, so nothing writes it.
    pub fn read(&self, rect: [u32; 4]) -> Option<Vec<u8>> {
        let f = self.newest()?;
        let [x, y, w, h] = rect;
        let inside = w > 0 && h > 0 && x.checked_add(w)? <= f.width && y.checked_add(h)? <= f.height;
        if inside { sys::read(self.tab_id, f.generation, f.slot, rect) } else { None }
    }

    /// Milliseconds from each of the last frames' arrival to the end of the GPU frame that drew it.
    pub fn latency(&self) -> Vec<f64> {
        sys::latency(self.tab_id)
    }

    /// IOSurfaces the ring has alive.
    pub fn surface_count(&self) -> usize {
        sys::surface_count(self.tab_id)
    }

    // ---- a local ring's producer ----

    /// A slot to write a `width` x `height` px frame into, at its top left.
    pub fn acquire(&mut self, width: u32, height: u32) -> Acquired {
        // it may take the slot of a frame nobody drew; one this ring holds is not offered
        sys::local_acquire(self.tab_id, width, height)
    }

    /// The slot holds a finished frame (its GPU writes have completed).
    pub fn submit(&mut self, generation: u32, slot: u32, seq: u64, width: u32, height: u32) -> bool {
        sys::local_frame(self.tab_id, generation, slot, seq, width, height)
    }

    /// The slot was not written: it is free again.
    pub fn abandon(&mut self, generation: u32, slot: u32) {
        sys::local_unacquire(self.tab_id, generation, slot);
    }

    /// What must hold after every change.
    fn check(&self) {
        if cfg!(debug_assertions) {
            assert!(self.generations.len() <= GENERATIONS, "more generations than the native side keeps");
            assert!(self.generations.is_sorted_by(|a, b| a.id < b.id), "generations rise");
            assert!(self.current == 0 || self.generations.last().is_some_and(|g| g.id == self.current), "the current ring is the newest");
            for f in [self.shown, self.waiting].into_iter().flatten() {
                let g = self.generation(f.generation).expect("a held frame's ring is alive");
                assert!((f.slot as usize) < SLOTS && f.width <= g.width && f.height <= g.height);
                assert!(!g.partial || self.shown.is_some_and(|s| s.same_slot(&f)), "a dead app's ring has only its shown slot");
            }
        }
    }
}

impl Drop for FrameRing {
    fn drop(&mut self) {
        self.generations.clear();
        sys::chan_close(self.tab_id);
    }
}

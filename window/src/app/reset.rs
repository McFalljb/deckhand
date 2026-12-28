//! A protected reset takes effect offline. Only a fresh, fully shipped look can acknowledge
//! it; the local latch remains set until a future explicit host gesture chooses another look.

use deckhand_protocol::{
    command::desk::{LookChange, UiLookSet},
    number::Count,
    plugin::ELIGIBLE_REPLACEMENT_SLOTS,
    settings::{LayoutSource, PanelSource, ThemeSource, UiLook},
    which::Yes,
};

use super::*;

impl DeckhandApp {
    fn ui_look<'a>(&self, cx: &'a App) -> Option<&'a UiLook> {
        Some(self.shell.read(cx).views().settings.as_ref()?.ui_look.as_ref()?.get())
    }

    pub(super) fn look_epoch(&self, cx: &App) -> Option<Count> {
        Some(self.ui_look(cx)?.reset_epoch)
    }

    pub(super) fn reset_to_shipped(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, cx| shell.reset_to_shipped(window, cx));
        let next = self.look_epoch(cx).unwrap_or_default().plus(1);
        // Coalesce repeats while offline: one pending reset needs only one compare-and-set.
        let epoch = self.reset.map_or(next, |old| next.max(old.epoch.plus(u64::from(!old.pending))));
        self.reset = Some(ResetMarker { epoch, pending: true });
        self.reset_dirty = true;
        self.sync_reset(cx);
    }

    pub(super) fn sync_reset(&mut self, cx: &mut Context<Self>) {
        let Some(mut marker) = self.reset else { return };
        let mut ask = None;
        if marker.pending
            && self.is_live()
            && let Some(look) = self.ui_look(cx)
        {
            let epoch = look.reset_epoch;
            if epoch >= marker.epoch && shipped(look) {
                marker = ResetMarker { epoch, pending: false };
            } else if epoch.plus(1) >= marker.epoch && epoch != Count::MAX {
                marker.epoch = epoch.plus(1);
                if !self.reset_waits_for_room && !self.asked.values().any(|it| matches!(it.after, After::Reset(_))) {
                    ask = Some(epoch);
                }
            }
        }
        if self.reset != Some(marker) || self.reset_dirty {
            self.reset = Some(marker);
            let result = self.data_dir.as_deref().ok_or_else(|| std::io::Error::other("no data folder")).and_then(|data| marker.save(data));
            self.reset_dirty = result.is_err();
            if let Err(why) = result {
                self.toast(Tone::Danger, format!("Using the shipped UI, but the reset could not be saved: {why}"), cx);
            }
        }
        if let Some(reset_epoch) = ask {
            self.command(UiLookSet { reset_epoch, change: LookChange::EmergencyReset(Yes) }, After::Reset(reset_epoch), cx);
        }
    }
}

fn shipped(look: &UiLook) -> bool {
    matches!(look.theme, ThemeSource::Shipped(_))
        && matches!(look.layout, LayoutSource::Shipped(_))
        && ELIGIBLE_REPLACEMENT_SLOTS.iter().all(|slot| matches!(look.panels.get(&Line::cleaned(slot)), Some(PanelSource::Shipped(_))))
}

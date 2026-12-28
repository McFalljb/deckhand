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
use crate::protected::{LookPicker, Wants};

pub(super) type Selection = Box<(UiLook, deckhand_shell::LookOption)>;

impl DeckhandApp {
    fn ui_look<'a>(&self, cx: &'a App) -> Option<&'a UiLook> {
        Some(self.shell.read(cx).views().settings.as_ref()?.ui_look.as_ref()?.get())
    }

    pub(super) fn look_epoch(&self, cx: &App) -> Option<Count> {
        Some(self.ui_look(cx)?.reset_epoch)
    }

    pub(super) fn reset_to_shipped(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.acknowledged_look = None;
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

impl DeckhandApp {
    fn picker(&self, cx: &App) -> LookPicker {
        let shell = self.shell.read(cx);
        let recovery = shell.recovering();
        let current = self
            .ui_look(cx)
            .filter(|look| {
                let acknowledged = self.reset.is_some_and(|m| !m.pending && look.reset_epoch == m.epoch && shipped(look));
                // Two picks against the same reset epoch could both commit but neither match the resulting look.
                let picking = self.acknowledged_look.is_some() || self.asked.values().any(|it| matches!(it.after, After::Look(_)));
                self.is_live() && !self.reset_dirty && (!recovery || (acknowledged && !picking))
            })
            .cloned();
        let options = if current.is_some() { shell.look_options() } else { Vec::new() };
        let mut labels = vec!["Keep the current look".to_owned(), "Reset to shipped UI".to_owned()];
        labels.extend(options.iter().map(|o| o.label.clone()));
        LookPicker { current, recovery, options, rows: Wants::OneOf(labels) }
    }

    pub(crate) fn choose_ui(&mut self, cx: &mut Context<Self>) {
        self.in_window(cx, |this, window, cx| {
            let prompt = Prompt::Look(Box::new(this.picker(cx)));
            let _ = this.layer.update(cx, |layer, cx| layer.open(prompt, window, cx));
            this.follow_deciding(cx);
        });
    }

    pub(super) fn picked(&mut self, picker: &LookPicker, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let Choice::Item(index) = choice else { return };
        if index == 1 {
            return self.reset_to_shipped(window, cx);
        }
        let Some(option) = index.checked_sub(2).and_then(|i| picker.options.get(i)) else { return };
        let Some(mut expected) = picker.current.clone() else { return };
        let now = self.picker(cx);
        if now.current != picker.current || now.recovery != picker.recovery || !now.options.contains(option) {
            return self.toast(Tone::Warning, "That version or look changed. Choose again.", cx);
        }
        match &option.change {
            LookChange::Theme(theme) => expected.theme = theme.clone(),
            LookChange::Layout(layout) => expected.layout = layout.clone(),
            LookChange::Panel(p) => {
                expected.panels.insert(p.panel.clone(), p.source.clone());
            }
            LookChange::EmergencyReset(_) => return,
        }
        let command = UiLookSet { reset_epoch: expected.reset_epoch, change: option.change.clone() };
        let after = if picker.recovery { After::Look(Box::new((expected, option.clone()))) } else { After::Nothing };
        self.acknowledged_look = None;
        self.command(command, after, cx);
    }

    /// An outcome can precede Live on reconnect, and the replacement link must
    /// verify a theme or layout again. Retry only on Live or a complete bundle.
    pub(super) fn finish_look(&mut self, cx: &mut Context<Self>) {
        if self.acknowledged_look.is_none() {
            return;
        }
        self.in_window(cx, |this, window, cx| {
            if !this.is_live() {
                return;
            }
            let Some(pick) = this.acknowledged_look.take() else { return };
            let (expected, option) = &*pick;
            let Some(marker) = this.reset.filter(|m| !m.pending && m.epoch == expected.reset_epoch) else { return };
            let exact = !this.reset_dirty && this.ui_look(cx) == Some(expected);
            match this.shell.read(cx).acknowledges(option) {
                None if exact => {
                    this.acknowledged_look = Some(pick);
                    return;
                }
                Some(true) if exact => {}
                _ => return this.toast(Tone::Warning, "The look could not be verified. Recovery is still on.", cx),
            }
            let Some(data) = this.data_dir.as_deref() else { return };
            if let Err(error) = marker.release(data) {
                return this.toast(Tone::Danger, format!("Recovery is still on: {error}"), cx);
            }
            this.reset = None;
            this.shell.update(cx, |shell, cx| shell.leave_recovery(window, cx));
        });
    }
}

//! Notification timing. The gap within one pair is distinct from the
//! per-application Windows cooldown. Both use the same small numeric editor.
use super::{
    App, Rules, SharedString, Window, commit, control_button, current,
    editor::{input, typed},
};
use crate::ui::{
    components::{control_input, save_cancel_footer},
    theme::{self, Typography as _},
};
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, div, px,
};
use gpui_kit::component::{
    Icon, WindowExt as _, button::ButtonVariants as _, input::InputState, v_flex,
};
use openlogi_core::config::notification_haptics::DoubleGap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interval {
    Windows(u16),
    Pair(DoubleGap),
}

impl Interval {
    fn read(self, settings: &Rules) -> Self {
        match self {
            Self::Windows(_) => Self::Windows(settings.sources.windows_cooldown_secs),
            Self::Pair(_) => Self::Pair(settings.double_gap_ms),
        }
    }

    fn parse(self, text: &str) -> Result<Self, SharedString> {
        let value = text.parse::<u16>().ok();
        match self {
            Self::Windows(_) => value
                .map(Self::Windows)
                .ok_or_else(|| tr!("alerts.interval_error")),
            Self::Pair(_) => value
                .and_then(|ms| DoubleGap::try_new(ms).ok())
                .map(Self::Pair)
                .ok_or_else(|| tr!("alerts.gap_error")),
        }
    }

    fn apply(self, settings: &mut Rules) {
        match self {
            Self::Windows(seconds) => settings.sources.windows_cooldown_secs = seconds,
            Self::Pair(gap) => settings.double_gap_ms = gap,
        }
    }

    fn hint(self) -> SharedString {
        match self {
            Self::Windows(_) => tr!("alerts.interval_hint"),
            Self::Pair(_) => tr!("alerts.gap_hint"),
        }
    }

    fn button(self, id: &'static str, label: SharedString) -> super::Button {
        control_button(id)
            .debug_selector(move || id.into())
            .outline()
            .label(label)
            .tooltip(self.hint())
            .on_click(move |_, window, cx| self.open(window, cx))
    }

    fn open(self, window: &mut Window, cx: &mut App) {
        let original = self.read(&current(cx));
        let (title, value) = match original {
            Self::Windows(seconds) => (tr!("alerts.interval"), seconds.to_string()),
            Self::Pair(gap) => (tr!("alerts.gap"), gap.to_string()),
        };
        let value = input(&value, window, cx);
        let editor = cx.new(|_| IntervalForm {
            original,
            value,
            error: None,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            let form = editor.clone();
            dialog
                .w(px(460.))
                .title(title.clone())
                .child(editor.clone())
                .footer(save_cancel_footer())
                .on_ok(move |_, _, cx| {
                    form.update(cx, |form, cx| {
                        form.error = form.save(cx).err();
                        cx.notify();
                        form.error.is_none()
                    })
                })
        });
    }
}

pub(super) fn cooldown(seconds: u16) -> super::Button {
    let label = if seconds == 0 {
        tr!("alerts.no_interval")
    } else {
        tr!("alerts.interval_seconds", seconds = seconds)
    };
    Interval::Windows(seconds).button("notification-cooldown", label)
}

pub(in crate::features::haptics) fn gap_button(gap: DoubleGap) -> super::Button {
    Interval::Pair(gap)
        .button(
            "notification-double-gap",
            tr!("alerts.gap_value", ms = gap.into_inner()),
        )
        .ghost()
        .icon(Icon::empty().path(super::EDIT_ICON))
}

struct IntervalForm {
    original: Interval,
    value: Entity<InputState>,
    error: Option<SharedString>,
}

impl IntervalForm {
    fn save(&self, cx: &mut App) -> Result<(), SharedString> {
        let value = self.original.parse(&typed(&self.value, cx))?;
        if self.original.read(&current(cx)) != self.original {
            return Err(tr!("alerts.conflict"));
        }
        commit(cx, |s| value.apply(s));
        if value.read(&current(cx)) != value {
            return Err(tr!("alerts.conflict"));
        }
        Ok(())
    }
}

impl Render for IntervalForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        let mut form = v_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(self.original.hint()),
            )
            .child(
                div()
                    .debug_selector(|| "interval-value".into())
                    .child(control_input(&self.value)),
            );
        if let Some(error) = &self.error {
            form = form.child(
                div()
                    .debug_selector(|| "interval-error".into())
                    .text_caption()
                    .text_color(pal.text_danger)
                    .child(error.clone()),
            );
        }
        form
    }
}

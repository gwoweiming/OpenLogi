//! Notification patterns for the selected mouse. Each row edits one override
//! and previews it without writing the device's haptic configuration.
use super::HapticsPanel;
use crate::state::{AppState, DeviceKey};
use crate::ui::components::control_button;
use crate::ui::section::section_label;
use crate::ui::theme::{self, SelectableStyle as _, Typography as _};
use crate::windows::settings::{SettingsPage, open_at};
use gpui::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::FluentBuilder as _, rems,
};
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{Disableable as _, Selectable as _, button::ButtonGroup, h_flex, v_flex};
use openlogi_core::config::notification_haptics::{Alert, CodexSource, Feedback};
use std::time::Duration;

const ALERTS: [Alert; 6] = [
    Alert::CodexComplete,
    Alert::CodexInput,
    Alert::Browser,
    Alert::WecomDirect,
    Alert::WecomMention,
    Alert::WecomAll,
];
const MODES: [Feedback; 3] = [Feedback::Off, Feedback::Single, Feedback::Double];

fn label(alert: Alert) -> SharedString {
    match alert {
        Alert::CodexComplete => tr!("alerts.complete"),
        Alert::CodexInput => tr!("alerts.input"),
        Alert::Browser => tr!("alerts.browser"),
        Alert::WecomDirect => tr!("alerts.wecom_direct"),
        Alert::WecomMention => tr!("alerts.wecom_mention"),
        Alert::WecomAll => tr!("alerts.wecom_all"),
    }
}

fn mode_label(mode: Feedback) -> SharedString {
    match mode {
        Feedback::Off => tr!("alerts.off"),
        Feedback::Single => tr!("alerts.single"),
        Feedback::Double => tr!("alerts.double"),
    }
}

pub(super) struct Preview {
    key: DeviceKey,
    alert: Alert,
    sent: Option<bool>,
}

fn choose(key: &DeviceKey, alert: Alert, mode: Feedback, cx: &mut App) {
    AppState::apply(cx, |state| {
        state.commit_device_notification(key, alert, mode)
    });
}

impl HapticsPanel {
    fn preview(&mut self, key: DeviceKey, alert: Alert, cx: &mut Context<Self>) {
        if self.preview.as_ref().is_some_and(|p| p.sent.is_none()) {
            return;
        }
        let Some(rx) = AppState::try_read(cx).and_then(|s| s.preview_notification(&key, alert))
        else {
            return;
        };
        self.preview = Some(Preview {
            key,
            alert,
            sent: None,
        });
        cx.notify();
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            let ok = rx.await.unwrap_or(false);
            let _ = this.update(cx, |view, cx| {
                if let Some(preview) = &mut view.preview {
                    preview.sent = Some(ok);
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |view, cx| {
                view.preview = None;
                cx.notify();
            });
        }));
    }

    pub(super) fn notifications(
        &self,
        key: &DeviceKey,
        ready: bool,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let state = AppState::try_read(cx)?;
        let rules = state.device_notifications(key)?;
        let defaults = &state.app_settings().notification_haptics;
        let pal = theme::palette(cx);
        let busy = self.preview.as_ref().is_some_and(|p| p.sent.is_none());
        let preview = self.preview.as_ref().filter(|p| p.key == *key);
        let hint = if preview.is_some_and(|p| p.sent == Some(false)) {
            Some(tr!("alerts.test_failed"))
        } else if !ready {
            Some(tr!("alerts.preview_hint"))
        } else if !rules.windows {
            Some(tr!("alerts.system_off"))
        } else if rules.codex == CodexSource::Off {
            Some(tr!("alerts.codex_off"))
        } else {
            None
        };
        let mut body = heading(hint, pal);
        for alert in ALERTS {
            let current = rules.feedback(alert);
            let default = defaults.feedback(alert);
            let name = row_label(key, alert, current, default, pal);
            let choices = mode_choices(key, alert, current, cx);
            let action = match preview.filter(|p| p.alert == alert).map(|p| p.sent) {
                Some(None) => tr!("alerts.testing"),
                Some(Some(true)) => tr!("alerts.tested"),
                _ => tr!("alerts.test"),
            };
            let test = test_button(
                key,
                alert,
                action,
                !ready || busy || current == Feedback::Off,
                cx,
            );
            body = body.child(pattern_row(name, choices, test));
        }
        Some(body.into_any_element())
    }
}

fn mode_choices(key: &DeviceKey, alert: Alert, current: Feedback, cx: &App) -> ButtonGroup {
    ButtonGroup::new(format!("notify-choice-{alert:?}"))
        .outline()
        .children(MODES.into_iter().map(|mode| {
            let key = key.clone();
            control_button(format!("notify-{alert:?}-{mode:?}"))
                .debug_selector(move || format!("notify-{alert:?}-{mode:?}"))
                .label(mode_label(mode))
                .selected(current == mode)
                .selected_segment(current == mode, cx)
                .on_click(move |_, _, cx| choose(&key, alert, mode, cx))
        }))
}

fn heading(hint: Option<SharedString>, pal: theme::Palette) -> gpui::Div {
    v_flex()
        .debug_selector(|| "notification-patterns".into())
        .min_w_0()
        .flex_basis(rems(26.))
        .flex_grow(1.)
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .gap_2()
                .child(section_label(tr!("alerts.device_title"), pal))
                .child(
                    control_button("haptics-settings")
                        .ghost()
                        .label(tr!("alerts.manage"))
                        .on_click(|_, _, cx| open_at(SettingsPage::Notifications, cx)),
                ),
        )
        .when_some(hint, |panel, text| {
            panel.child(div().text_caption().text_color(pal.text_muted).child(text))
        })
}

fn row_label(
    key: &DeviceKey,
    alert: Alert,
    current: Feedback,
    default: Feedback,
    pal: theme::Palette,
) -> gpui::AnyElement {
    v_flex()
        .min_w_0()
        .child(
            div()
                .text_body()
                .text_color(pal.text_primary)
                .child(label(alert)),
        )
        .when(current != default, |title| {
            let key = key.clone();
            title.child(
                control_button(format!("notify-reset-{alert:?}"))
                    .debug_selector(move || format!("notify-reset-{alert:?}"))
                    .ghost()
                    .label(tr!("alerts.reset_mode", mode = mode_label(default)))
                    .on_click(move |_, _, cx| choose(&key, alert, default, cx)),
            )
        })
        .into_any_element()
}

fn test_button(
    key: &DeviceKey,
    alert: Alert,
    action: SharedString,
    disabled: bool,
    cx: &Context<HapticsPanel>,
) -> gpui::AnyElement {
    let key = key.clone();
    control_button(format!("notify-preview-{alert:?}"))
        .debug_selector(move || format!("notify-preview-{alert:?}"))
        .outline()
        .label(action)
        .disabled(disabled)
        .on_click(cx.listener(move |view, _, _, cx| view.preview(key.clone(), alert, cx)))
        .into_any_element()
}

fn pattern_row(name: gpui::AnyElement, choices: ButtonGroup, test: gpui::AnyElement) -> gpui::Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .justify_between()
        .gap_2()
        .child(name)
        .child(h_flex().gap_2().flex_shrink_0().child(choices).child(test))
}

//! Notification patterns for the selected mouse. Each row edits one override
//! and previews it without writing the device's haptic configuration.
use super::HapticsPanel;
use crate::state::{AppState, DeviceKey};
use crate::ui::components::{PanelCard, control_button};
use crate::ui::theme::{self, SelectableStyle as _, Typography as _};
use crate::windows::settings::{SettingsPage, open_at};
use gpui::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement, Rems, SharedString, Styled,
    div, prelude::FluentBuilder as _, px, rems,
};
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{
    Disableable as _, IconName, Selectable as _, button::ButtonGroup, h_flex, v_flex,
};
use openlogi_core::config::notification_haptics::{Alert, CodexSource, Feedback};
use std::time::Duration;

// Reserve the same action column throughout a preview, including while the
// text changes from Test to Testing and Sent. Scale with the app's type size.
const TEST_WIDTH: Rems = rems(5.75);
const MODE_MIN_WIDTH: Rems = rems(3.25);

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
        let hint = if !ready {
            Some(tr!("alerts.preview_hint"))
        } else if !rules.windows {
            Some(tr!("alerts.system_off"))
        } else if rules.codex == CodexSource::Off {
            Some(tr!("alerts.codex_off"))
        } else {
            None
        };
        let mut body = v_flex()
            .debug_selector(|| "notification-patterns".into())
            .w_full()
            .gap_3()
            .when_some(hint, |panel, text| {
                panel.child(div().text_caption().text_color(pal.text_muted).child(text))
            });
        for alert in ALERTS {
            // Keep the two Codex events and the three WeCom rules together.
            if matches!(alert, Alert::Browser | Alert::WecomDirect) {
                body = body.child(div().w_full().h(px(1.)).flex_shrink_0().bg(pal.border));
            }
            let current = rules.feedback(alert);
            let default = defaults.feedback(alert);
            let name = row_label(key, alert, current, default, pal);
            let choices = mode_choices(key, alert, current, cx);
            let test = test_button(
                key,
                alert,
                preview.filter(|p| p.alert == alert),
                !ready || busy || current == Feedback::Off,
                cx,
            );
            body = body.child(pattern_row(name, choices, test));
        }
        // A transient failure must not move any of the controls under the pointer.
        if preview.is_some_and(|p| p.sent == Some(false)) {
            body = body.child(
                div()
                    .text_caption()
                    .text_color(pal.text_danger)
                    .child(tr!("alerts.test_failed")),
            );
        }
        Some(notification_card(body).into_any_element())
    }
}

fn mode_choices(key: &DeviceKey, alert: Alert, current: Feedback, cx: &App) -> ButtonGroup {
    ButtonGroup::new(format!("notify-choice-{alert:?}"))
        .outline()
        .children(MODES.into_iter().map(|mode| {
            let key = key.clone();
            control_button(format!("notify-{alert:?}-{mode:?}"))
                .debug_selector(move || format!("notify-{alert:?}-{mode:?}"))
                .min_w(MODE_MIN_WIDTH)
                .label(mode_label(mode))
                .selected(current == mode)
                .selected_segment(current == mode, cx)
                .on_click(move |_, _, cx| choose(&key, alert, mode, cx))
        }))
}

fn notification_card(body: gpui::Div) -> PanelCard {
    let settings = control_button("haptics-settings")
        .ghost()
        .icon(IconName::Settings)
        .min_w(TEST_WIDTH)
        .label(tr!("alerts.manage"))
        .on_click(|_, _, cx| open_at(SettingsPage::Notifications, cx));
    PanelCard::new(
        tr!("alerts.device_title"),
        gpui_kit::component::Icon::empty().path("action-icons/bell.svg"),
        body,
    )
    .title_suffix(h_flex().flex_1().justify_end().child(settings))
}

fn row_label(
    key: &DeviceKey,
    alert: Alert,
    current: Feedback,
    default: Feedback,
    pal: theme::Palette,
) -> gpui::AnyElement {
    h_flex()
        .flex_basis(rems(11.))
        .flex_grow(1.)
        .min_w_0()
        .flex_wrap()
        .gap_2()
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
    preview: Option<&Preview>,
    disabled: bool,
    cx: &Context<HapticsPanel>,
) -> gpui::AnyElement {
    let key = key.clone();
    control_button(format!("notify-preview-{alert:?}"))
        .debug_selector(move || format!("notify-preview-{alert:?}"))
        .outline()
        .w(TEST_WIDTH)
        .map(|button| match preview.map(|p| p.sent) {
            Some(None) => button.label(tr!("alerts.testing")),
            Some(Some(true)) => button.icon(IconName::Check).label(tr!("alerts.tested")),
            _ => button.label(tr!("alerts.test")),
        })
        .disabled(disabled)
        .on_click(cx.listener(move |view, _, _, cx| view.preview(key.clone(), alert, cx)))
        .into_any_element()
}

fn pattern_row(name: gpui::AnyElement, choices: ButtonGroup, test: gpui::AnyElement) -> gpui::Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .child(name)
        .child(h_flex().gap_3().flex_shrink_0().child(choices).child(test))
}

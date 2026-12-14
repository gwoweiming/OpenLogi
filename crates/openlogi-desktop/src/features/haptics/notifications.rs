//! Notification patterns for the selected mouse. Each row edits one override
//! and previews it without writing the device's haptic configuration.
use super::HapticsPanel;
use crate::state::{AppState, DeviceKey};
use crate::ui::components::{PanelCard, control_button};
use crate::ui::theme::{self, SelectableStyle as _, Typography as _};
use crate::windows::settings::notifications::{
    MODES, add_button, mode_label, open_editor, rule_label,
};
use crate::windows::settings::{SettingsPage, open_at};
use gpui::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement, Rems, SharedString, Styled,
    div, prelude::FluentBuilder as _, px, rems,
};
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{
    Disableable as _, IconName, Selectable as _, button::ButtonGroup, h_flex, v_flex,
};
use openlogi_core::config::notification_haptics::{
    CODEX_COMPLETE, CODEX_INPUT, CodexSource, Feedback, NotificationRule,
};
use std::time::Duration;

// Reserve the same action column throughout a preview, including while the
// text changes from Test to Testing and Sent. Scale with the app's type size.
const TEST_WIDTH: Rems = rems(5.75);
const MODE_MIN_WIDTH: Rems = rems(3.25);

pub(super) struct Preview {
    key: DeviceKey,
    alert: String,
    sent: Option<bool>,
}

fn choose(key: &DeviceKey, alert: &str, mode: Feedback, cx: &mut App) {
    AppState::apply(cx, |state| {
        state.commit_device_notification(key, alert, mode)
    });
}

impl HapticsPanel {
    fn preview(&mut self, key: DeviceKey, alert: String, cx: &mut Context<Self>) {
        if self.preview.as_ref().is_some_and(|p| p.sent.is_none()) {
            return;
        }
        let Some(rx) = AppState::try_read(cx).and_then(|s| s.preview_notification(&key, &alert))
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
        let mut rows = vec![
            (CODEX_COMPLETE, tr!("alerts.complete"), None),
            (CODEX_INPUT, tr!("alerts.input"), None),
        ];
        rows.extend(
            rules
                .rules
                .iter()
                .map(|r| (r.id.as_str(), rule_label(r), Some(r))),
        );
        let mut previous = None;
        for (id, title, rule) in rows {
            let source = rule.map(|r| &r.app);
            if previous != source {
                body = body.child(div().w_full().h(px(1.)).flex_shrink_0().bg(pal.border));
            }
            previous = source;
            let current = rules.feedback(id);
            let default = defaults.feedback(id);
            let name = row_label(key, id, title, defaults.rule(id), (current, default), pal);
            let choices = mode_choices(key, id, current, cx);
            let test = test_button(
                key,
                id,
                preview.filter(|p| p.alert == id),
                !ready || busy || current == Feedback::Off,
                cx,
            );
            body = body.child(pattern_row(name, choices, test));
        }
        if rules.rules.is_empty() {
            body = body.child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("alerts.empty")),
            );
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

fn mode_choices(key: &DeviceKey, id: &str, current: Feedback, cx: &App) -> ButtonGroup {
    ButtonGroup::new(format!("notify-choice-{id}"))
        .outline()
        .children(MODES.into_iter().map(|mode| {
            let key = key.clone();
            let selector = format!("notify-{id}-{mode:?}");
            let id = id.to_owned();
            control_button(selector.clone())
                .debug_selector(move || selector)
                .min_w(MODE_MIN_WIDTH)
                .label(mode_label(mode))
                .selected(current == mode)
                .selected_segment(current == mode, cx)
                .on_click(move |_, _, cx| choose(&key, &id, mode, cx))
        }))
}

fn notification_card(body: gpui::Div) -> PanelCard {
    let settings = control_button("haptics-settings")
        .debug_selector(|| "haptics-settings".into())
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
    .title_suffix(
        h_flex()
            .flex_1()
            .gap_2()
            .justify_end()
            .child(add_button())
            .child(settings),
    )
}

fn row_label(
    key: &DeviceKey,
    id: &str,
    title: SharedString,
    rule: Option<&NotificationRule>,
    (current, default): (Feedback, Feedback),
    pal: theme::Palette,
) -> gpui::AnyElement {
    let mut name = h_flex().w_full().gap_1().child(
        div()
            .min_w_0()
            .truncate()
            .text_body()
            .text_color(pal.text_primary)
            .child(title),
    );
    if let Some(rule) = rule {
        let original = rule.clone();
        let selector = format!("notify-edit-{id}");
        name = name.child(
            control_button(selector.clone())
                .debug_selector(move || selector)
                .ghost()
                .icon(IconName::Ellipsis)
                .accessibility_label(tr!("alerts.edit_title"))
                .tooltip(tr!("alerts.edit_title"))
                .on_click(move |_, window, cx| open_editor(Some(&original), window, cx)),
        );
    }
    v_flex()
        .flex_basis(rems(11.))
        .flex_grow(1.)
        .min_w_0()
        .items_start()
        .child(name)
        .when(current != default, |title| {
            let key = key.clone();
            let selector = format!("notify-reset-{id}");
            let id = id.to_owned();
            title.child(
                control_button(selector.clone())
                    .debug_selector(move || selector)
                    .ghost()
                    .label(tr!("alerts.reset_mode", mode = mode_label(default)))
                    .on_click(move |_, _, cx| choose(&key, &id, default, cx)),
            )
        })
        .into_any_element()
}

fn test_button(
    key: &DeviceKey,
    id: &str,
    preview: Option<&Preview>,
    disabled: bool,
    cx: &Context<HapticsPanel>,
) -> gpui::AnyElement {
    let key = key.clone();
    let selector = format!("notify-preview-{id}");
    let id = id.to_owned();
    control_button(selector.clone())
        .debug_selector(move || selector)
        .outline()
        .w(TEST_WIDTH)
        .map(|button| match preview.map(|p| p.sent) {
            Some(None) => button.label(tr!("alerts.testing")),
            Some(Some(true)) => button.icon(IconName::Check).label(tr!("alerts.tested")),
            _ => button.label(tr!("alerts.test")),
        })
        .disabled(disabled)
        .on_click(cx.listener(move |view, _, _, cx| view.preview(key.clone(), id.clone(), cx)))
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

//! Notification patterns for the selected mouse. Each row edits one override
//! and previews it without writing the device's haptic configuration.
use super::HapticsPanel;
use super::rules::patterns;
use super::rules::{self, MODES, add_button, mode_label, open_editor, rule_label};
use crate::state::{AppState, DeviceKey};
use crate::ui::components::{PanelCard, control_button};
use crate::ui::theme::{self, SelectableStyle as _, Typography as _};
use gpui::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement, Rems, SharedString, Styled,
    div, prelude::FluentBuilder as _, px, rems,
};
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{
    Disableable as _, IconName, Selectable as _, button::ButtonGroup, h_flex, v_flex,
};
use openlogi_core::config::notification_haptics::{
    Feedback, NotificationHaptics, NotificationRule, PatternId,
};
use std::time::Duration;

// Reserve the same action column throughout a preview, including while the
// text changes from Test to Testing and Sent. Scale with the app's type size.
const TEST_WIDTH: Rems = rems(5.75);
const MODE_MIN_WIDTH: Rems = rems(3.25);

#[derive(Clone, PartialEq, Eq)]
enum PreviewTarget {
    Rule(String),
    Library(PatternId),
}

pub(super) struct Preview {
    key: DeviceKey,
    alert: PreviewTarget,
    sent: Option<bool>,
}

fn choose(key: &DeviceKey, alert: &str, mode: Feedback, cx: &mut App) {
    AppState::apply(cx, |state| {
        state.commit_device_notification(key, alert, mode)
    });
}

impl HapticsPanel {
    fn preview(&mut self, key: DeviceKey, alert: PreviewTarget, cx: &mut Context<Self>) {
        if self.preview.as_ref().is_some_and(|p| p.sent.is_none()) {
            return;
        }
        let Some(rx) = AppState::try_read(cx).and_then(|s| match &alert {
            PreviewTarget::Rule(id) => s.preview_notification(&key, id),
            PreviewTarget::Library(id) => {
                let pattern = openlogi_ipc::HapticPattern::resolve(
                    &s.app_settings().notification_haptics,
                    Feedback::Pattern(*id),
                )?;
                s.preview_pattern(&key, pattern)
            }
        }) else {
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
        let organizing = self.organizing.as_ref() == Some(key);
        let mut body =
            rule_list_header(defaults, organizing, ready, pal, self.patterns_visible, cx);
        if self.patterns_visible {
            body = body.child(patterns::list(
                key,
                defaults,
                state,
                |id| test_button(key, PreviewTarget::Library(id), preview, !ready || busy, cx),
                cx,
            ));
        }
        let mut previous = None;
        // Device preferences only override feedback. The ordered shared
        // rules are used for editing, even when the current channel is inactive.
        for (index, (rule, effective)) in defaults.rules.iter().zip(&rules.rules).enumerate() {
            if !organizing && !defaults.selected(rule) {
                continue;
            }
            let id = rule.id.as_str();
            let source = Some(&rule.app);
            if previous.is_some() && previous != source {
                body = body.child(div().w_full().h(px(1.)).flex_shrink_0().bg(pal.border));
            }
            previous = source;
            if organizing {
                body = body.child(rules::rule_item(rule, index, defaults, cx));
                continue;
            }
            let title = rule_label(rule, &rules.sources);
            let current = effective.feedback;
            let default = rule.feedback;
            let name = row_label(key, title, rule, (current, default), defaults, pal);
            let choices = mode_choices(key, id, current, defaults, cx);
            let test = test_button(
                key,
                PreviewTarget::Rule(id.to_owned()),
                preview,
                !ready || busy || !defaults.enabled(current),
                cx,
            );
            body = body.child(pattern_row(name, choices, test));
        }
        if previous.is_none() {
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
        Some(
            v_flex()
                .w_full()
                .gap_4()
                .flex_shrink_0()
                .child(notification_card(body, key, organizing, cx))
                .child(rules::sources_card(
                    defaults,
                    self.groups_visible,
                    cx.listener(|view, _, _, cx| {
                        view.groups_visible = !view.groups_visible;
                        cx.notify();
                    }),
                    cx,
                ))
                .into_any_element(),
        )
    }
}

fn rule_list_header(
    rules: &NotificationHaptics,
    organizing: bool,
    ready: bool,
    pal: theme::Palette,
    expanded: bool,
    cx: &Context<HapticsPanel>,
) -> gpui::Div {
    let hint = if organizing {
        tr!("alerts.order")
    } else if !ready {
        tr!("alerts.preview_hint")
    } else if !rules.windows {
        tr!("alerts.system_off")
    } else {
        tr!("alerts.shared")
    };
    v_flex()
        .debug_selector(|| "notification-patterns".into())
        .w_full()
        .gap_3()
        .child(
            h_flex()
                .gap_2()
                .w_full()
                .flex_wrap()
                .justify_end()
                .child(
                    div()
                        .flex_grow(1.)
                        .flex_basis(rems(12.))
                        .min_w_0()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(hint),
                )
                .child(rules::gap_button(rules.double_gap_ms))
                .child(patterns::button(
                    rules.patterns.len(),
                    expanded,
                    cx.listener(|view, _, _, cx| {
                        view.patterns_visible = !view.patterns_visible;
                        cx.notify();
                    }),
                )),
        )
}

fn mode_choices(
    key: &DeviceKey,
    id: &str,
    current: Feedback,
    defaults: &NotificationHaptics,
    cx: &App,
) -> gpui::AnyElement {
    if !defaults.patterns.is_empty() {
        let key = key.clone();
        let id = id.to_owned();
        return patterns::picker(
            format!("notify-pattern-{id}"),
            current,
            defaults,
            move |mode, cx| choose(&key, &id, mode, cx),
        );
    }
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
        .into_any_element()
}

fn notification_card(
    body: gpui::Div,
    key: &DeviceKey,
    organizing: bool,
    cx: &Context<HapticsPanel>,
) -> PanelCard {
    let key = key.clone();
    let settings = control_button("manage-notifications")
        .debug_selector(|| "manage-notifications".into())
        .ghost()
        .min_w(TEST_WIDTH)
        .label(if organizing {
            tr!("alerts.done")
        } else {
            tr!("alerts.manage")
        })
        .on_click(cx.listener(move |view, _, _, cx| {
            view.organizing = (!organizing).then(|| key.clone());
            cx.notify();
        }));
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
    title: SharedString,
    rule: &NotificationRule,
    (current, default): (Feedback, Feedback),
    settings: &NotificationHaptics,
    pal: theme::Palette,
) -> gpui::AnyElement {
    let id = rule.id.as_str();
    let original = rule.clone();
    let selector = format!("notify-edit-{id}");
    let name = h_flex()
        .w_full()
        .gap_1()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_body()
                .text_color(pal.text_primary)
                .child(title),
        )
        .child(
            control_button(selector.clone())
                .debug_selector(move || selector)
                .ghost()
                .icon(IconName::Ellipsis)
                .accessibility_label(tr!("alerts.edit_title"))
                .tooltip(tr!("alerts.edit_title"))
                .on_click(move |_, window, cx| open_editor(Some(&original), window, cx)),
        );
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
                    .label(tr!(
                        "alerts.reset_mode",
                        mode = patterns::label(default, settings)
                    ))
                    .on_click(move |_, _, cx| choose(&key, &id, default, cx)),
            )
        })
        .into_any_element()
}

fn test_button(
    key: &DeviceKey,
    id: PreviewTarget,
    preview: Option<&Preview>,
    disabled: bool,
    cx: &Context<HapticsPanel>,
) -> gpui::AnyElement {
    let key = key.clone();
    let selector = match &id {
        PreviewTarget::Rule(name) => format!("notify-preview-{name}"),
        PreviewTarget::Library(id) => format!("pattern-test-{id}"),
    };
    let preview = preview.filter(|p| p.alert == id);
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

fn pattern_row(
    name: gpui::AnyElement,
    choices: gpui::AnyElement,
    test: gpui::AnyElement,
) -> gpui::Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .child(name)
        .child(h_flex().gap_3().flex_shrink_0().child(choices).child(test))
}

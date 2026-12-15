//! Notification patterns for the selected mouse. Each row edits one override
//! and previews it without writing the device's haptic configuration.
use super::HapticsPanel;
use super::rules::patterns;
use super::rules::{self, add_button, open_editor, rule_label};
use crate::state::{AppState, DeviceKey};
use crate::ui::components::{PanelCard, control_button};
use crate::ui::theme::{self, Typography as _};
use gpui::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement, Rems, SharedString, Styled,
    div, prelude::FluentBuilder as _, rems,
};
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Disableable as _, IconName, h_flex, v_flex};
use openlogi_core::config::notification_haptics::{
    Feedback, NotificationHaptics, NotificationRule,
};
use std::time::Duration;

// Reserve the same action column throughout a preview, including while the
// text changes from Test to Testing and Sent. Scale with the app's type size.
const TEST_WIDTH: Rems = rems(5.75);

#[derive(Clone, PartialEq, Eq)]
enum PreviewTarget {
    Rule(String),
    Library(Feedback),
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
            PreviewTarget::Library(mode) => {
                let pattern = openlogi_ipc::HapticPattern::resolve(
                    &s.app_settings().notification_haptics,
                    *mode,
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
        let effective = state.device_notifications(key)?;
        let shared = &state.app_settings().notification_haptics;
        let page = self
            .notification_page
            .as_ref()
            .filter(|(owner, _)| owner == key)
            .map_or(Page::Events, |(_, page)| *page);
        let pal = theme::palette(cx);
        let busy = self.preview.as_ref().is_some_and(|p| p.sent.is_none());
        let preview = self.preview.as_ref().filter(|p| p.key == *key);
        let device = key.clone();
        let toolbar = TabBar::new("notification-pages")
            .underline()
            .w_full()
            .selected_index(page.index())
            .children(Page::TABS.map(|tab| {
                let (id, label) = tab.caption();
                Tab::new().debug_selector(move || id.into()).label(label)
            }))
            .on_click(cx.listener(move |view, index: &usize, _, cx| {
                if let Some(tab) = Page::TABS.get(*index) {
                    view.notification_page = Some((device.clone(), *tab));
                    cx.notify();
                }
            }));
        let navigate = |next: Page| {
            let key = key.clone();
            cx.listener(move |view, _: &gpui::ClickEvent, _, cx| {
                view.notification_page = Some((key.clone(), next));
                cx.notify();
            })
        };
        let toolbar = match page {
            Page::Events | Page::Rules => toolbar.suffix(add_button()),
            Page::Patterns => toolbar.suffix(patterns::new_button(key)),
            Page::Sources => toolbar.suffix(rules::add_source()),
            Page::Groups => toolbar.suffix(rules::add_group()),
        };
        let test =
            |target, disabled| test_button(key, target, preview, !ready || busy || disabled, cx);
        let content = match page {
            Page::Events => events(key, shared, &effective, ready, test, pal),
            Page::Rules => rules::ordered(shared, cx),
            Page::Patterns => patterns::list(
                key,
                shared,
                state,
                |mode| test(PreviewTarget::Library(mode), false),
                cx,
            ),
            Page::Sources => rules::sources(shared, navigate(Page::Groups), cx),
            Page::Groups => rules::application_groups(shared, navigate(Page::Sources), cx),
        };

        let failure = preview.is_some_and(|p| {
            p.sent == Some(false)
                && matches!(
                    (page, &p.alert),
                    (Page::Events, PreviewTarget::Rule(_))
                        | (Page::Patterns, PreviewTarget::Library(_))
                )
        });
        let body = v_flex()
            .debug_selector(|| "notification-patterns".into())
            .w_full()
            .min_w_0()
            .gap_3()
            .child(toolbar)
            .child(content)
            .when(failure, |body| {
                body.child(
                    div()
                        .text_caption()
                        .text_color(pal.text_danger)
                        .child(tr!("alerts.test_failed")),
                )
            });
        Some(PanelCard::new("", gpui_kit::component::Icon::empty(), body).into_any_element())
    }
}

/// The same navigation stays mounted while exactly one collection is visible.
/// Application groups have a back path to Sources and use the same tab.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Events,
    Rules,
    Patterns,
    Sources,
    Groups,
}

impl Page {
    const TABS: [Self; 4] = [Self::Events, Self::Rules, Self::Patterns, Self::Sources];
    fn index(self) -> usize {
        let tab = if self == Self::Groups {
            Self::Sources
        } else {
            self
        };
        Self::TABS
            .iter()
            .position(|t| *t == tab)
            .unwrap_or_default()
    }
    fn caption(self) -> (&'static str, SharedString) {
        match self {
            Self::Events => ("notification-events", tr!("alerts.responses")),
            Self::Rules => ("manage-notifications", tr!("alerts.manage")),
            Self::Patterns => ("pattern-library", tr!("alerts.pattern_library")),
            Self::Sources | Self::Groups => ("notification-inputs", tr!("alerts.senders")),
        }
    }
}

const SOURCE_WIDTH: Rems = rems(7.5);

fn events(
    key: &DeviceKey,
    shared: &NotificationHaptics,
    effective: &NotificationHaptics,
    ready: bool,
    test: impl Fn(PreviewTarget, bool) -> gpui::AnyElement,
    pal: theme::Palette,
) -> gpui::Div {
    let mut list = v_flex().w_full().gap_2();
    if !ready || !shared.windows {
        list = list.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(if ready {
                    tr!("alerts.system_off")
                } else {
                    tr!("alerts.preview_hint")
                }),
        );
    }
    let mut previous = None;
    // Keep the configured priority. Only consecutive events share a source cell.
    for (rule, active) in shared.rules.iter().zip(&effective.rules) {
        if !shared.selected(rule) {
            continue;
        }
        let first = previous != Some(&rule.app);
        if previous.is_none() {
            list = list.child(event_header(pal));
        } else if first {
            list = list.child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(pal.border)
                    .flex_shrink_0(),
            );
        }
        previous = Some(&rule.app);
        let name = row_label(key, rule, active.feedback, shared, first, pal);
        let response = patterns::row_picker(key, active, shared);
        let preview = test(
            PreviewTarget::Rule(rule.id.clone()),
            !shared.enabled(active.feedback),
        );
        list = list.child(pattern_row(name, response, preview));
    }
    if previous.is_none() {
        return list.child(
            div()
                .py_4()
                .text_body()
                .text_color(pal.text_muted)
                .child(tr!("alerts.empty")),
        );
    }
    list
}

fn event_header(pal: theme::Palette) -> gpui::Div {
    let caption = |title| {
        div()
            .text_caption()
            .min_w_0()
            .truncate()
            .text_color(pal.text_muted)
            .child(title)
    };
    h_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .min_w_0()
                .flex_1()
                .gap_1()
                .child(caption(tr!("alerts.origin")).w(SOURCE_WIDTH))
                .child(caption(tr!("alerts.event")).px_1().flex_1()),
        )
        .child(caption(tr!("alerts.device_response")).w(patterns::PICKER_WIDTH))
        .child(div().w(TEST_WIDTH))
}

fn row_label(
    key: &DeviceKey,
    rule: &NotificationRule,
    current: Feedback,
    settings: &NotificationHaptics,
    first: bool,
    pal: theme::Palette,
) -> gpui::AnyElement {
    let id = rule.id.as_str();
    let original = rule.clone();
    let selector = format!("notify-edit-{id}");
    let source = rules::app_name(&rule.app, &settings.sources);
    let title = rules::event_label(rule);
    let edit_label = format!(
        "{} · {}",
        tr!("alerts.edit_title"),
        rule_label(rule, &settings.sources)
    );
    h_flex()
        .flex_basis(rems(13.))
        .flex_grow(1.)
        .min_w_0()
        .gap_1()
        .child(
            div()
                .w(SOURCE_WIDTH)
                .flex_shrink_0()
                .truncate()
                .text_body()
                .text_color(pal.text_muted)
                .when(first, |cell| cell.child(source)),
        )
        .child(
            control_button(selector.clone())
                .debug_selector(move || selector)
                .ghost()
                .px_1()
                .flex_1()
                .min_w_0()
                .justify_start()
                .accessibility_label(edit_label.clone())
                .tooltip(edit_label)
                .child(div().w_full().truncate().text_body().child(title))
                .on_click(move |_, window, cx| open_editor(Some(&original), window, cx)),
        )
        .when(current != rule.feedback, |row| {
            let key = key.clone();
            let selector = format!("notify-reset-{id}");
            let id = id.to_owned();
            let default = rule.feedback;
            let reset = tr!(
                "alerts.reset_mode",
                mode = patterns::label(default, settings)
            );
            row.child(
                control_button(selector.clone())
                    .debug_selector(move || selector)
                    .ghost()
                    .icon(IconName::Undo)
                    .accessibility_label(reset.clone())
                    .tooltip(reset)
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
        PreviewTarget::Library(Feedback::Pattern(id)) => format!("pattern-test-{id}"),
        PreviewTarget::Library(mode) => format!("pattern-test-{mode:?}"),
    };
    let preview = preview.filter(|p| p.alert == id);
    control_button(selector.clone())
        .debug_selector(move || selector)
        .ghost()
        .w(TEST_WIDTH)
        .map(|button| match preview.map(|p| p.sent) {
            Some(None) => button.label(tr!("alerts.testing")),
            Some(Some(true)) => button.icon(IconName::Check).label(tr!("alerts.tested")),
            _ => button.icon(IconName::Play).label(tr!("alerts.test")),
        })
        .disabled(disabled)
        .on_click(cx.listener(move |view, _, _, cx| view.preview(key.clone(), id.clone(), cx)))
        .into_any_element()
}

fn pattern_row(
    name: gpui::AnyElement,
    response: gpui::AnyElement,
    test: gpui::AnyElement,
) -> gpui::Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .child(name)
        .child(h_flex().gap_2().flex_shrink_0().child(response).child(test))
}

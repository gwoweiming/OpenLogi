//! The shared Windows notification rule book. The device panel links to the
//! same Settings editor and owns only that mouse's pulse overrides.
mod editor;
mod sources;
#[cfg(test)]
mod tests;

use super::{
    App, AppState, Button, Icon, SettingField, SettingGroup, SettingItem, SettingPage, SharedString,
};
use crate::ui::components::control_button;
use crate::ui::theme::{self, Typography as _};
use gpui::{InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window, div};
use gpui_kit::component::{
    Disableable as _, IconName, WindowExt as _,
    button::{ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex, v_flex,
};
use openlogi_core::config::notification_haptics::{
    BROWSERS, CodexSource, Condition, Feedback, NotificationHaptics as Rules, NotificationRule,
    OUTLOOK, WECHAT, WECOM,
};

pub(crate) use editor::open_editor;

pub(crate) const MODES: [Feedback; 3] = [Feedback::Off, Feedback::Single, Feedback::Double];

pub(crate) fn mode_label(mode: Feedback) -> SharedString {
    match mode {
        Feedback::Off => tr!("alerts.off"),
        Feedback::Single => tr!("alerts.single"),
        Feedback::Double => tr!("alerts.double"),
    }
}

fn app_name(app: &str) -> SharedString {
    match app {
        BROWSERS => tr!("alerts.browser"),
        WECOM => tr!("alerts.wecom"),
        WECHAT => tr!("alerts.wechat"),
        OUTLOOK => "Outlook".into(),
        _ => app.to_owned().into(),
    }
}

fn condition_label(condition: Condition) -> SharedString {
    match condition {
        Condition::Any => tr!("alerts.any"),
        Condition::Direct => tr!("alerts.direct"),
        Condition::Mention => tr!("alerts.mention"),
        Condition::Everyone => tr!("alerts.everyone"),
        Condition::DirectOrMention => tr!("alerts.direct_mention"),
        Condition::Meeting => tr!("alerts.meeting"),
    }
}

pub(crate) fn rule_label(rule: &NotificationRule) -> SharedString {
    if !rule.label.is_empty() {
        return rule.label.clone().into();
    }
    let app = app_name(&rule.app);
    if rule.condition != Condition::Any {
        format!("{app} · {}", condition_label(rule.condition)).into()
    } else if !rule.include.is_empty() {
        format!("{app} · {}", rule.include).into()
    } else if !rule.exclude.is_empty() {
        format!(
            "{app} · {}",
            tr!("alerts.without", terms = rule.exclude.clone())
        )
        .into()
    } else {
        app
    }
}

fn summary(rule: &NotificationRule) -> SharedString {
    let mut parts = vec![mode_label(rule.feedback).to_string()];
    if !rule.label.is_empty() {
        parts.push(app_name(&rule.app).to_string());
    }
    if !rule.label.is_empty() || rule.condition == Condition::Any {
        parts.push(condition_label(rule.condition).to_string());
    }
    if !rule.include.is_empty() {
        parts.push(tr!("alerts.with", terms = rule.include.clone()).to_string());
    }
    if !rule.exclude.is_empty() {
        parts.push(tr!("alerts.without", terms = rule.exclude.clone()).to_string());
    }
    parts.join(" · ").into()
}

fn current(cx: &App) -> Rules {
    AppState::try_read(cx).map_or_default(|s| s.app_settings().notification_haptics.clone())
}

fn commit(cx: &mut App, edit: impl FnOnce(&mut Rules)) {
    AppState::apply(cx, move |state| state.commit_notification_haptics(edit));
}

fn move_rule(id: &str, offset: isize, cx: &mut App) {
    commit(cx, |settings| {
        let rules = &mut settings.rules;
        if let Some(i) = rules.iter().position(|r| r.id == id)
            && let Some(target) = i.checked_add_signed(offset).filter(|&j| j < rules.len())
        {
            rules.swap(i, target);
        }
    });
}

fn confirm_delete(rule: &NotificationRule, window: &mut Window, cx: &mut App) {
    let rule = rule.clone();
    window.open_alert_dialog(cx, move |alert, _, _| {
        let target = rule.clone();
        alert
            .title(tr!("alerts.delete_title", name = rule_label(&rule)))
            .description(tr!("alerts.delete_hint"))
            .button_props(
                DialogButtonProps::default()
                    .ok_text(tr!("alerts.delete"))
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok(move |_, _, cx| {
                commit(cx, |s| s.rules.retain(|r| r != &target));
                true
            })
    });
}

fn rule_item(rule: NotificationRule, index: usize, count: usize) -> SettingItem {
    SettingItem::render(move |_, _, cx| {
        let pal = theme::palette(cx);
        let up = rule.id.clone();
        let down = rule.id.clone();
        let edit = rule.clone();
        let remove = rule.clone();
        let id = &rule.id;
        h_flex()
            .w_full()
            .gap_2()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .truncate()
                            .text_body()
                            .text_color(pal.text_primary)
                            .child(rule_label(&rule)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(summary(&rule)),
                    ),
            )
            .child(
                control_button(format!("rule-up-{id}"))
                    .ghost()
                    .debug_selector({
                        let key = up.clone();
                        move || format!("rule-up-{key}")
                    })
                    .icon(IconName::ArrowUp)
                    .accessibility_label(tr!("alerts.up"))
                    .tooltip(tr!("alerts.up"))
                    .disabled(index == 0)
                    .on_click(move |_, _, cx| move_rule(&up, -1, cx)),
            )
            .child(
                control_button(format!("rule-down-{id}"))
                    .ghost()
                    .debug_selector({
                        let key = down.clone();
                        move || format!("rule-down-{key}")
                    })
                    .icon(IconName::ArrowDown)
                    .accessibility_label(tr!("alerts.down"))
                    .tooltip(tr!("alerts.down"))
                    .disabled(index + 1 == count)
                    .on_click(move |_, _, cx| move_rule(&down, 1, cx)),
            )
            .child(
                control_button(format!("rule-edit-{id}"))
                    .outline()
                    .debug_selector({
                        let key = edit.id.clone();
                        move || format!("rule-edit-{key}")
                    })
                    .label(tr!("alerts.edit"))
                    .on_click(move |_, window, cx| open_editor(Some(&edit), window, cx)),
            )
            .child(
                control_button(format!("rule-delete-{id}"))
                    .ghost()
                    .debug_selector({
                        let key = remove.id.clone();
                        move || format!("rule-delete-{key}")
                    })
                    .label(tr!("alerts.delete"))
                    .on_click(move |_, window, cx| confirm_delete(&remove, window, cx)),
            )
            .into_any_element()
    })
}

pub(crate) fn add_button() -> Button {
    control_button("add-notification-rule")
        .debug_selector(|| "add-notification-rule".into())
        .outline()
        .icon(IconName::Plus)
        .label(tr!("alerts.add"))
        .on_click(|_, window, cx| open_editor(None, window, cx))
}

fn applications(settings: Rules) -> SettingGroup {
    let count = settings.rules.len();
    let hint = if settings.windows {
        tr!("alerts.order")
    } else {
        tr!("alerts.system_off")
    };
    SettingGroup::new()
        .item(
            SettingItem::new(
                tr!("alerts.allowed", count = count),
                SettingField::render(|_, _, _| add_button()),
            )
            .description(hint),
        )
        .items(
            settings
                .rules
                .into_iter()
                .enumerate()
                .map(|(i, rule)| rule_item(rule, i, count)),
        )
}

fn codex_item() -> SettingItem {
    SettingItem::new(
        "Codex",
        SettingField::dropdown(
            vec![
                ("hooks".into(), tr!("alerts.hooks")),
                ("windows".into(), tr!("alerts.system")),
                ("off".into(), tr!("alerts.off")),
            ],
            |cx| {
                match current(cx).codex {
                    CodexSource::Hooks => "hooks",
                    CodexSource::Windows => "windows",
                    CodexSource::Off => "off",
                }
                .into()
            },
            |value, cx| {
                commit(cx, |r| {
                    r.codex = match value.as_ref() {
                        "hooks" => CodexSource::Hooks,
                        "windows" => CodexSource::Windows,
                        _ => CodexSource::Off,
                    };
                    if r.codex == CodexSource::Windows {
                        r.windows = true;
                    }
                });
            },
        ),
    )
    .description(tr!("alerts.codex_hint"))
}

pub(super) fn page(cx: &App) -> SettingPage {
    let source = SettingGroup::new()
        .item(codex_item())
        .item(
            SettingItem::new(
                tr!("alerts.listen"),
                SettingField::switch(
                    |cx| current(cx).windows,
                    |enabled, cx| commit(cx, |r| r.windows = enabled),
                ),
            )
            .description(tr!("alerts.privacy")),
        )
        .item(
            SettingItem::new(
                tr!("alerts.access"),
                SettingField::render(|_, _, _| {
                    Button::new("notification-privacy")
                        .debug_selector(|| "notification-privacy".into())
                        .outline()
                        .label(tr!("alerts.open_settings"))
                        .on_click(|_, _, cx| cx.open_url("ms-settings:privacy-notifications"))
                }),
            )
            .description(tr!("alerts.quiet")),
        );
    let source = source.item(
        SettingItem::new(
            tr!("alerts.pointer_path"),
            SettingField::render(|_, _, cx| {
                let count = AppState::try_read(cx).map_or(0, AppState::notification_override_count);
                tr!("alerts.override_count", count = count)
            }),
        )
        .description(tr!("alerts.pointer_hint")),
    );
    SettingPage::new(tr!("alerts.title"))
        .icon(Icon::empty().path("action-icons/bell.svg"))
        .resettable(false)
        .group(applications(current(cx)))
        .group(source)
}

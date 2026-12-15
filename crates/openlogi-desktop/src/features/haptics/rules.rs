//! Shared rule definitions and input sources on the device haptics tab.
//! The active device may override the feedback, but never the matching criteria.
mod channels;
mod editor;
mod groups;
mod interval;
pub(super) mod patterns;
mod sources;
#[cfg(test)]
mod tests;

use crate::state::AppState;
use crate::ui::components::{Toggle, control_button, toggle_row};
use crate::ui::theme::{self, Typography as _};
use gpui::{Anchor, App, SharedString, prelude::FluentBuilder as _, rems};
use gpui::{InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window, div};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    IconName, WindowExt as _,
    button::{ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex, v_flex,
};
use gpui_kit::component::{Selectable as _, button::Button};
use openlogi_core::config::notification_haptics::{
    Adapter, Channel, Feedback, HOOK_PREFIX, HookSource, Join, NotificationHaptics as Rules,
    NotificationRule, SourceBook, preset_title_key,
};

use super::EDIT_ICON;
pub(super) use editor::open_editor;

pub(super) fn mode_label(mode: Feedback) -> SharedString {
    match mode {
        Feedback::Off => tr!("alerts.off"),
        Feedback::Single => tr!("alerts.single"),
        Feedback::Double => tr!("alerts.double"),
        Feedback::Pattern(_) => tr!("alerts.pattern_missing"),
    }
}

fn translated(key: &str) -> SharedString {
    rust_i18n::t!(key).into_owned().into()
}

pub(super) fn app_name(app: &str, book: &SourceBook) -> SharedString {
    if let Some(id) = app.strip_prefix(HOOK_PREFIX) {
        let label = &book.profile(id).label;
        return if label.is_empty() {
            id.to_owned().into()
        } else {
            label.clone().into()
        };
    }
    if let Some(group) = book.groups.iter().find(|group| group.id == app) {
        if !group.label.is_empty() {
            return group.label.clone().into();
        }
        if !group.title_key.is_empty() {
            return translated(&group.title_key);
        }
    }
    app.to_owned().into()
}

fn preset_title(id: &str) -> SharedString {
    preset_title_key(id).map_or_else(|| id.to_owned().into(), translated)
}

pub(super) fn event_label(rule: &NotificationRule) -> SharedString {
    if !rule.label.is_empty() {
        return rule.label.clone().into();
    }
    if !rule.preset.is_empty() {
        return preset_title(&rule.preset);
    }
    let Some(first) = rule.filter.clauses.first() else {
        return tr!("alerts.any");
    };
    if first.op.needs_value() {
        first.value.clone().into()
    } else {
        first.field.clone().into()
    }
}

pub(super) fn rule_label(rule: &NotificationRule, book: &SourceBook) -> SharedString {
    if !rule.label.is_empty() {
        return rule.label.clone().into();
    }
    let app = app_name(&rule.app, book);
    if rule.preset.is_empty() && rule.filter.clauses.is_empty() {
        return app;
    }
    format!("{app} · {}", event_label(rule)).into()
}

fn condition_summary(rule: &NotificationRule) -> SharedString {
    let count = rule.filter.clauses.len();
    if count == 0 {
        tr!("alerts.any")
    } else if rule.filter.join == Join::All {
        tr!("alerts.match_all_count", count = count)
    } else {
        tr!("alerts.match_any_count", count = count)
    }
}

fn channel(rule: &NotificationRule, settings: &Rules) -> SharedString {
    if !settings.selected(rule) {
        tr!("alerts.channel_off")
    } else if rule.is_hook() {
        "Hook".into()
    } else if !settings.windows {
        tr!("alerts.channel_off")
    } else {
        "Windows".into()
    }
}

fn current(cx: &App) -> Rules {
    AppState::try_read(cx).map_or_default(|s| s.app_settings().notification_haptics.clone())
}

fn commit(cx: &mut App, edit: impl FnOnce(&mut Rules)) {
    AppState::apply(cx, move |state| state.commit_notification_haptics(edit));
}

fn move_rule(id: &str, offset: isize, cx: &mut App) {
    commit(cx, |settings| {
        if let Some(i) = settings.rules.iter().position(|r| r.id == id)
            && let Some(target) = i.checked_add_signed(offset)
            && target < settings.rules.len()
        {
            settings.rules.swap(i, target);
        }
    });
}

fn confirm_delete(rule: &NotificationRule, window: &mut Window, cx: &mut App) {
    let rule = rule.clone();
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let target = rule.clone();
        alert
            .title(tr!(
                "alerts.delete_title",
                name = rule_label(&rule, &current(cx).sources)
            ))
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

/// The header and each item share their grid so the data columns stay
/// aligned with translated labels, inactive routes and long pattern names.
fn rule_line(
    index: Option<usize>,
    cells: [SharedString; 4],
    actions: impl IntoElement,
    pal: theme::Palette,
) -> gpui::Div {
    let [name, channel, condition, feedback] = cells;
    let text = |value| {
        div()
            .min_w_0()
            .truncate()
            .text_caption()
            .text_color(pal.text_muted)
            .child(value)
    };
    h_flex()
        .w_full()
        .gap_2()
        .child(
            div()
                .w(rems(1.5))
                .flex_shrink_0()
                .text_right()
                .text_caption()
                .text_color(pal.text_muted)
                .child(index.map_or_else(|| "#".to_owned(), |i| (i + 1).to_string())),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(text(name).flex_1().when(index.is_some(), |cell| {
                    cell.text_body().text_color(pal.text_primary)
                }))
                .child(text(channel).w(gpui::relative(0.16)))
                .child(text(condition).w(gpui::relative(0.19)))
                .child(
                    text(feedback)
                        .w(gpui::relative(0.16))
                        .when(index.is_some(), |cell| cell.text_color(pal.text_primary)),
                ),
        )
        .child(
            h_flex()
                .gap_1()
                .w(rems(4.25))
                .flex_shrink_0()
                .justify_end()
                .child(actions),
        )
}

pub(super) fn ordered(settings: &Rules, cx: &App) -> gpui::Div {
    let pal = theme::palette(cx);
    let mut list = v_flex().w_full().gap_2();
    if settings.rules.is_empty() {
        return list.child(
            div()
                .text_body()
                .py_4()
                .text_color(pal.text_muted)
                .child(tr!("alerts.empty")),
        );
    }
    list = list.child(rule_line(
        None,
        [
            tr!("alerts.rule_name"),
            tr!("alerts.route"),
            tr!("alerts.condition"),
            tr!("alerts.pattern"),
        ],
        div(),
        pal,
    ));
    list.children(
        settings
            .rules
            .iter()
            .enumerate()
            .map(|(i, r)| rule_item(r, i, settings, cx)),
    )
    .child(
        div()
            .w_full()
            .border_t_1()
            .border_color(pal.border)
            .pt_2()
            .text_caption()
            .text_color(pal.text_muted)
            .child(tr!("alerts.order")),
    )
}

pub(super) fn rule_item(
    rule: &NotificationRule,
    index: usize,
    settings: &Rules,
    cx: &App,
) -> gpui::AnyElement {
    let count = settings.rules.len();
    let name = rule_label(rule, &settings.sources);
    let route = channel(rule, settings);
    let condition = condition_summary(rule);
    let mode = patterns::label(rule.feedback, settings);
    let scope = if rule.label.is_empty() {
        name.clone()
    } else {
        format!("{} · {name}", app_name(&rule.app, &settings.sources)).into()
    };
    let details = format!(
        "{scope} · {route} · {condition} · {}",
        tr!("alerts.default_pulse", mode = mode.clone())
    );
    let edit = rule.clone();
    let original = rule.clone();
    let id = &rule.id;
    let edit_id = format!("rule-edit-{id}");
    let menu_id = format!("rule-more-{id}");
    let label = tr!("alerts.more", name = name.clone());
    let actions = h_flex()
        .gap_1()
        .child(
            control_button(edit_id.clone())
                .ghost()
                .debug_selector(move || edit_id)
                .icon(gpui_kit::component::Icon::empty().path(EDIT_ICON))
                .tooltip(format!("{} · {details}", tr!("alerts.edit_title")))
                .accessibility_label(format!("{} · {details}", tr!("alerts.edit_title")))
                .on_click(move |_, window, cx| open_editor(Some(&edit), window, cx)),
        )
        .child(
            control_button(menu_id.clone())
                .ghost()
                .debug_selector(move || menu_id)
                .icon(IconName::Ellipsis)
                .tooltip(label.clone())
                .accessibility_label(label)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let up = original.id.clone();
                    let down = up.clone();
                    let remove = original.clone();
                    menu.item(
                        PopupMenuItem::new(tr!("alerts.up"))
                            .icon(IconName::ArrowUp)
                            .disabled(index == 0)
                            .on_click(move |_, _, cx| move_rule(&up, -1, cx)),
                    )
                    .item(
                        PopupMenuItem::new(tr!("alerts.down"))
                            .icon(IconName::ArrowDown)
                            .disabled(index + 1 == count)
                            .on_click(move |_, _, cx| move_rule(&down, 1, cx)),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(tr!("alerts.delete"))
                            .icon(IconName::Delete)
                            .on_click(move |_, window, cx| {
                                let rule = remove.clone();
                                window
                                    .defer(cx, move |window, cx| confirm_delete(&rule, window, cx));
                            }),
                    )
                }),
        );
    rule_line(
        Some(index),
        [name, route, condition, mode],
        actions,
        theme::palette(cx),
    )
    .debug_selector(|| format!("rule-row-{id}"))
    .into_any_element()
}

pub(super) fn add_button() -> Button {
    control_button("add-notification-rule")
        .debug_selector(|| "add-notification-rule".into())
        .outline()
        .icon(IconName::Plus)
        .label(tr!("alerts.add"))
        .on_click(|_, window, cx| open_editor(None, window, cx))
}

fn form_row(label: SharedString, id: &'static str, value: impl IntoElement) -> gpui::AnyElement {
    h_flex()
        .w_full()
        .gap_2()
        .child(div().text_body().w(rems(8.)).flex_shrink_0().child(label))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .debug_selector(move || id.into())
                .child(value),
        )
        .into_any_element()
}

pub(super) use channels::add_button as add_source;
pub(super) use groups::add_button as add_group;

pub(super) fn application_groups(
    settings: &Rules,
    back: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui::Div {
    v_flex()
        .w_full()
        .gap_3()
        .child(
            h_flex()
                .gap_2()
                .child(
                    control_button("windows-groups-back")
                        .debug_selector(|| "windows-groups-back".into())
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .label(tr!("alerts.senders"))
                        .on_click(back),
                )
                .child(div().text_subheading().child(tr!("alerts.windows_groups"))),
        )
        .child(groups::list(settings, cx))
}

pub(super) fn sources(
    settings: &Rules,
    on_groups: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui::Div {
    let pal = theme::palette(cx);
    let caption = |text| div().text_caption().text_color(pal.text_muted).child(text);
    v_flex()
        .debug_selector(|| "notification-sources".into())
        .w_full()
        .gap_3()
        .child(toggle_row(
            "notification-windows",
            pal,
            tr!("alerts.listen"),
            tr!("alerts.privacy"),
            Toggle::new("listen-windows")
                .selected(settings.windows)
                .on_change(|enabled, _, cx| commit(cx, |s| s.windows = *enabled)),
        ))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    v_flex()
                        .flex_grow(1.)
                        .flex_basis(rems(12.))
                        .min_w_0()
                        .gap_1()
                        .child(div().text_body().child(tr!("alerts.interval")))
                        .child(caption(tr!("alerts.quiet"))),
                )
                .child(interval::cooldown(settings.sources.windows_cooldown_secs))
                .child(
                    control_button("notification-privacy")
                        .debug_selector(|| "notification-privacy".into())
                        .ghost()
                        .label(tr!("alerts.access"))
                        .on_click(|_, _, cx| cx.open_url("ms-settings:privacy-notifications")),
                )
                .child(
                    control_button("windows-groups")
                        .debug_selector(|| "windows-groups".into())
                        .outline()
                        .label(tr!("alerts.windows_groups"))
                        .child(IconName::ChevronRight)
                        .on_click(on_groups),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .border_t_1()
                .border_color(pal.border)
                .pt_3()
                .child(div().text_subheading().child("Hook"))
                .child(caption(tr!("alerts.sender_hint"))),
        )
        .children(channels::rows(settings, cx))
}

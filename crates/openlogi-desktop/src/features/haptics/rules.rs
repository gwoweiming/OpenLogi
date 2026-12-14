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
use crate::ui::components::{PanelCard, Toggle, control_button, toggle_row};
use crate::ui::theme::{self, Typography as _};
use gpui::{App, SharedString, rems};
use gpui::{InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window, div};
use gpui_kit::component::{
    Disableable as _, IconName, WindowExt as _,
    button::{ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex, v_flex,
};
use gpui_kit::component::{Icon, Selectable as _, button::Button};
use openlogi_core::config::notification_haptics::{
    Adapter, Channel, Feedback, HOOK_PREFIX, HookSource, Join, NotificationHaptics as Rules,
    NotificationRule, SourceBook, preset_title_key,
};

pub(super) use editor::open_editor;
pub(super) use interval::gap_button;

pub(super) const MODES: [Feedback; 3] = [Feedback::Off, Feedback::Single, Feedback::Double];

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

fn app_name(app: &str, book: &SourceBook) -> SharedString {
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

pub(super) fn rule_label(rule: &NotificationRule, book: &SourceBook) -> SharedString {
    if !rule.label.is_empty() {
        return rule.label.clone().into();
    }
    let app = app_name(&rule.app, book);
    if !rule.preset.is_empty() {
        let title = preset_title(&rule.preset);
        return format!("{app} · {title}").into();
    }
    let Some(first) = rule.filter.clauses.first() else {
        return app;
    };
    let key = if first.op.needs_value() {
        &first.value
    } else {
        &first.field
    };
    format!("{app} · {key}").into()
}

fn summary(rule: &NotificationRule, settings: &Rules) -> SharedString {
    let book = &settings.sources;
    let mut parts = Vec::new();
    if !book.selected(rule) {
        parts.push(tr!("alerts.channel_off").to_string());
    }
    parts.push(
        tr!(
            "alerts.default_pulse",
            mode = patterns::label(rule.feedback, settings)
        )
        .to_string(),
    );
    if !rule.label.is_empty() {
        parts.push(app_name(&rule.app, book).to_string());
    }
    parts.push(if rule.is_hook() {
        "Hook".to_owned()
    } else {
        tr!("alerts.system").to_string()
    });
    let count = rule.filter.clauses.len();
    parts.push(
        if count == 0 {
            tr!("alerts.any")
        } else if rule.filter.join == Join::All {
            tr!("alerts.match_all_count", count = count)
        } else {
            tr!("alerts.match_any_count", count = count)
        }
        .to_string(),
    );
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

pub(super) fn rule_item(
    rule: &NotificationRule,
    index: usize,
    settings: &Rules,
    cx: &App,
) -> gpui::AnyElement {
    let count = settings.rules.len();
    let name = rule_label(rule, &settings.sources);
    let description = summary(rule, settings);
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
                        .child(name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(description.clone()),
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

pub(super) fn sources_card(
    settings: &Rules,
    expanded: bool,
    on_groups: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> PanelCard {
    let pal = theme::palette(cx);
    let caption = |text| div().text_caption().text_color(pal.text_muted).child(text);
    let body = v_flex()
        .debug_selector(|| "notification-sources".into())
        .w_full()
        .gap_3()
        .child(caption(tr!("alerts.sender_hint")))
        .children(channels::rows(settings, cx))
        .child(
            div()
                .w_full()
                .h(gpui::px(1.))
                .flex_shrink_0()
                .bg(pal.border),
        )
        .children(expanded.then(|| groups::list(settings, cx)))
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
                .gap_3()
                .justify_between()
                .flex_wrap()
                .child(
                    v_flex()
                        .flex_grow(1.)
                        .flex_basis(rems(11.))
                        .min_w_0()
                        .gap_1()
                        .child(div().text_body().child(tr!("alerts.interval")))
                        .child(caption(tr!("alerts.quiet"))),
                )
                .child(interval::cooldown(settings.sources.windows_cooldown_secs))
                .child(
                    control_button("notification-privacy")
                        .debug_selector(|| "notification-privacy".into())
                        .outline()
                        .label(tr!("alerts.access"))
                        .on_click(|_, _, cx| cx.open_url("ms-settings:privacy-notifications")),
                ),
        );
    PanelCard::new(tr!("alerts.senders"), Icon::new(IconName::Settings), body).title_suffix(
        h_flex()
            .flex_1()
            .justify_end()
            .gap_2()
            .child(
                control_button("windows-groups")
                    .debug_selector(|| "windows-groups".into())
                    .outline()
                    .label(tr!("alerts.windows_groups"))
                    .icon(if expanded {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .on_click(on_groups),
            )
            .child(channels::add_button()),
    )
}

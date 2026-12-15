//! One response picker and pattern library for Hook and Windows events.
mod editor;

use super::{
    App, AppState, Feedback, NotificationRule, Rules, SharedString, Window, commit, current,
    mode_label, translated,
};
use crate::state::DeviceKey;
use crate::ui::components::control_button;
use crate::ui::theme::{self, Typography as _};
use gpui::{
    Anchor, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px, rems,
};
use gpui_kit::component::{
    Disableable as _, IconName, WindowExt as _,
    button::{ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use openlogi_core::config::notification_haptics::{EffectId, SavedPattern, waveform_title_key};

fn effect_label(effect: EffectId) -> SharedString {
    waveform_title_key(effect).map_or_else(
        || tr!("alerts.wave_unknown", id = effect.into_inner()),
        translated,
    )
}

pub(in crate::features::haptics) fn label(mode: Feedback, settings: &Rules) -> SharedString {
    if let Feedback::Pattern(id) = mode
        && let Some(pattern) = settings.pattern(id)
    {
        return pattern.name.clone().into();
    }
    mode_label(mode)
}

pub(in crate::features::haptics) const PICKER_WIDTH: gpui::Rems = rems(11.75);
const BUILT_INS: [Feedback; 2] = [Feedback::Single, Feedback::Double];

/// Rule defaults and per-mouse overrides share a menu, even before the first custom pattern.
pub(super) fn picker(
    id: String,
    selected: Feedback,
    settings: &Rules,
    target: Option<(&DeviceKey, &NotificationRule)>,
    choose: impl Fn(Feedback, &mut App) + Clone + 'static,
) -> gpui::AnyElement {
    let name = label(selected, settings);
    let hint = if let Some((_, rule)) = target {
        tr!(
            "alerts.pattern_for_rule",
            rule = super::rule_label(rule, &settings.sources),
            mode = name.clone()
        )
    } else {
        tr!("alerts.pattern_default", mode = name.clone())
    };
    let target = target.map(|(key, rule)| (key.clone(), rule.clone()));
    control_button(id.clone())
        .debug_selector(move || id)
        .outline()
        .w(PICKER_WIDTH)
        .accessibility_label(hint.clone())
        .tooltip(hint)
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(IconName::ChevronDown)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
            let latest = current(cx);
            let entry = |mode| {
                let choose = choose.clone();
                PopupMenuItem::new(label(mode, &latest))
                    .checked(selected == mode)
                    .on_click(move |_, _, cx| choose(mode, cx))
            };
            let mut menu = menu
                .min_w(px(188.))
                .max_w(px(360.))
                .max_h(px(340.))
                .scrollable(true)
                .item(entry(Feedback::Off))
                .separator()
                .label(tr!("alerts.pattern_builtin"));
            for mode in BUILT_INS {
                menu = menu.item(entry(mode));
            }
            if !latest.patterns.is_empty() {
                menu = menu.separator().label(tr!("alerts.pattern_mine"));
                for pattern in &latest.patterns {
                    menu = menu.item(entry(Feedback::Pattern(pattern.id)));
                }
            }
            if let Some((key, rule)) = &target {
                menu = menu.separator().item(new_for_rule(key, rule));
            }
            menu
        })
        .into_any_element()
}

fn new_for_rule(key: &DeviceKey, rule: &NotificationRule) -> PopupMenuItem {
    let key = key.clone();
    let rule = rule.clone();
    PopupMenuItem::new(tr!("alerts.pattern_new"))
        .icon(IconName::Plus)
        .on_click(move |_, window, cx| {
            // Restore focus to the menu trigger before opening a dialog.
            let device = key.clone();
            let original = rule.clone();
            window.defer(cx, move |window, cx| {
                editor::open(
                    device,
                    editor::Target::ForRule(Box::new(original)),
                    window,
                    cx,
                );
            });
        })
}

pub(in crate::features::haptics) fn row_picker(
    key: &DeviceKey,
    rule: &NotificationRule,
    settings: &Rules,
) -> gpui::AnyElement {
    let device = key.clone();
    let id = rule.id.clone();
    picker(
        format!("notify-pattern-{id}"),
        rule.feedback,
        settings,
        Some((key, rule)),
        move |mode, cx| {
            AppState::apply(cx, |state| {
                state.commit_device_notification(&device, &id, mode)
            });
        },
    )
}

fn describe(pattern: &SavedPattern) -> String {
    use std::fmt::Write as _;
    let mut value = effect_label(pattern.sequence.first).to_string();
    for next in &pattern.sequence.then {
        let _ = write!(
            value,
            "  ·  {} {}  ·  {}",
            next.after_ms,
            tr!("alerts.pattern_ms"),
            effect_label(next.effect)
        );
    }
    value
}

fn confirm_delete(target: SavedPattern, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let pattern = target.clone();
        alert
            .title(tr!("alerts.delete_title", name = target.name.clone()))
            .description(tr!("alerts.pattern_remove"))
            .button_props(
                DialogButtonProps::default()
                    .ok_text(tr!("alerts.delete"))
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok(move |_, _, cx| {
                // Re-check references (including offline mice) at confirmation time.
                if AppState::try_read(cx)
                    .is_some_and(|s| s.notification_pattern_usage(pattern.id) == (0, 0))
                {
                    commit(cx, |s| s.patterns.retain(|p| p != &pattern));
                }
                true
            })
    });
}

pub(in crate::features::haptics) fn new_button(key: &DeviceKey) -> super::Button {
    let device = key.clone();
    control_button("pattern-new")
        .debug_selector(|| "pattern-new".into())
        .outline()
        .icon(IconName::Plus)
        .label(tr!("alerts.pattern_new"))
        .on_click(move |_, window, cx| {
            editor::open(device.clone(), editor::Target::Library(None), window, cx);
        })
}

// One mark per effect, with a small minimum gap for very quick pairs.
// The drawing encodes timing, never a claim about the strength of a waveform.
fn rhythm(gaps: impl IntoIterator<Item = u16>, cx: &App) -> gpui::Div {
    let pal = theme::palette(cx);
    let mark = || {
        div()
            .w_1()
            .h_4()
            .flex_shrink_0()
            .rounded_full()
            .bg(pal.text_primary)
    };
    let mut strip = h_flex()
        .w(rems(6.5))
        .h_7()
        .px_2()
        .rounded(pal.control_radius)
        .bg(pal.control)
        .flex_shrink_0()
        .child(mark());
    for ms in gaps {
        strip = strip
            .child(div().w(rems(0.2 + f32::from(ms) / 320.0)).flex_shrink_0())
            .child(mark());
    }
    strip
}

fn pattern_row(
    identity: impl IntoElement,
    test: gpui::AnyElement,
    actions: impl IntoElement,
) -> gpui::Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .py_1()
        .child(
            h_flex()
                .flex_basis(rems(16.))
                .flex_grow(1.)
                .min_w_0()
                .gap_2()
                .child(identity),
        )
        .child(
            h_flex()
                .gap_2()
                .flex_shrink_0()
                .child(test)
                .child(h_flex().gap_1().w(rems(8.)).justify_end().child(actions)),
        )
}

fn builtin_row(
    key: &DeviceKey,
    mode: Feedback,
    settings: &Rules,
    test: gpui::AnyElement,
    cx: &App,
) -> gpui::Div {
    let key = key.clone();
    let title = label(mode, settings);
    let source = tr!("alerts.pattern_copy_hint", name = title.clone());
    let pair = mode == Feedback::Double;
    let identity = h_flex()
        .w_full()
        .gap_2()
        .flex_wrap()
        .child(rhythm(
            pair.then(|| settings.double_gap_ms.into_inner()),
            cx,
        ))
        .child(div().text_body().child(title))
        .children(pair.then(|| super::interval::gap_button(settings.double_gap_ms)));
    let copy = control_button(format!("pattern-template-{mode:?}"))
        .debug_selector(move || format!("pattern-template-{mode:?}"))
        .ghost()
        .label(tr!("alerts.pattern_copy"))
        .accessibility_label(source.clone())
        .tooltip(source)
        .on_click(move |_, window, cx| {
            editor::open(key.clone(), editor::Target::Template(mode), window, cx);
        });
    pattern_row(identity, test, copy)
}

pub(in crate::features::haptics) fn list(
    key: &DeviceKey,
    settings: &Rules,
    state: &AppState,
    test: impl Fn(Feedback) -> gpui::AnyElement,
    cx: &App,
) -> gpui::Div {
    let pal = theme::palette(cx);
    let caption = |text| div().text_caption().text_color(pal.text_muted).child(text);
    let mut list = v_flex()
        .w_full()
        .gap_2()
        .child(caption(tr!("alerts.pattern_builtin")))
        .children(
            BUILT_INS
                .into_iter()
                .map(|mode| builtin_row(key, mode, settings, test(mode), cx)),
        )
        .child(
            div()
                .border_t_1()
                .border_color(pal.border)
                .pt_3()
                .child(caption(tr!("alerts.pattern_mine"))),
        );
    if settings.patterns.is_empty() {
        return list.child(div().pb_2().child(caption(tr!("alerts.pattern_empty"))));
    }
    list =
        list.children(settings.patterns.iter().map(|pattern| {
            saved_row(key, state, pattern, test(Feedback::Pattern(pattern.id)), cx)
        }));
    list.child(caption(tr!("alerts.pattern_library_hint")))
}

fn saved_row(
    key: &DeviceKey,
    state: &AppState,
    pattern: &SavedPattern,
    test: gpui::AnyElement,
    cx: &App,
) -> gpui::Div {
    let pal = theme::palette(cx);
    let (rules, devices) = state.notification_pattern_usage(pattern.id);
    let used = rules + devices > 0;
    let refs = if used {
        tr!("alerts.pattern_linked", rules = rules, devices = devices)
    } else {
        tr!("alerts.pattern_free")
    };
    let saved = pattern.clone();
    let remove = saved.clone();
    let key = key.clone();
    let id = pattern.id;
    let sequence = describe(pattern);
    let summary = format!("{} · {sequence} · {refs}", pattern.name);
    let identity = h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(rhythm(
            pattern
                .sequence
                .then
                .iter()
                .map(|p| p.after_ms.into_inner()),
            cx,
        ))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_baseline()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_body()
                                .child(pattern.name.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_caption()
                                .text_color(pal.text_muted)
                                .child(refs),
                        ),
                )
                .child(
                    div()
                        .truncate()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(sequence),
                ),
        );
    let actions = h_flex()
        .gap_1()
        .child(
            control_button(format!("pattern-edit-{id}"))
                .debug_selector(move || format!("pattern-edit-{id}"))
                .ghost()
                .label(tr!("alerts.edit"))
                .tooltip(summary)
                .accessibility_label(format!("{} · {}", tr!("alerts.edit"), pattern.name))
                .on_click(move |_, window, cx| {
                    editor::open(
                        key.clone(),
                        editor::Target::Library(Some(saved.clone())),
                        window,
                        cx,
                    );
                }),
        )
        .child(
            control_button(format!("pattern-delete-{id}"))
                .debug_selector(move || format!("pattern-delete-{id}"))
                .ghost()
                .icon(IconName::Delete)
                .accessibility_label(format!("{} · {}", tr!("alerts.delete"), pattern.name))
                .disabled(used)
                .tooltip(if used {
                    tr!("alerts.pattern_used")
                } else {
                    tr!("alerts.pattern_remove")
                })
                .on_click(move |_, window, cx| confirm_delete(remove.clone(), window, cx)),
        );
    pattern_row(identity, test, actions)
}

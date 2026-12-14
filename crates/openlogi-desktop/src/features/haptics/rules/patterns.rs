//! One shared library for Hook and Windows rules. The compact picker is
//! only needed once there is a saved pattern. Built-in choices remain
//! one click away in an uncustomized installation.
mod editor;

use super::{
    App, AppState, Feedback, MODES, Rules, SharedString, Window, commit, current, mode_label,
    translated,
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

/// Long user-defined names never resize adjacent preview buttons.
pub(in crate::features::haptics) fn picker(
    id: String,
    selected: Feedback,
    settings: &Rules,
    choose: impl Fn(Feedback, &mut App) + Clone + 'static,
) -> gpui::AnyElement {
    let name = label(selected, settings);
    control_button(id.clone())
        .debug_selector(move || id)
        .outline()
        .w(rems(10.25))
        .tooltip(name.clone())
        .accessibility_label(name.clone())
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(IconName::ChevronDown)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, cx| {
            let latest = current(cx);
            let entry = |mode| {
                let choose = choose.clone();
                PopupMenuItem::new(label(mode, &latest))
                    .checked(selected == mode)
                    .on_click(move |_, _, cx| choose(mode, cx))
            };
            menu = menu.max_h(px(320.)).scrollable(true);
            for mode in MODES {
                menu = menu.item(entry(mode));
            }
            menu = menu.separator().label(tr!("alerts.pattern_fold"));
            for pattern in &latest.patterns {
                menu = menu.item(entry(Feedback::Pattern(pattern.id)));
            }
            menu
        })
        .into_any_element()
}

pub(in crate::features::haptics) fn button(
    count: usize,
    expanded: bool,
    toggle: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> super::Button {
    control_button("pattern-library")
        .debug_selector(|| "pattern-library".into())
        .outline()
        .label(if count == 0 {
            tr!("alerts.pattern_fold")
        } else {
            tr!("alerts.pattern_library", count = count)
        })
        .icon(if expanded {
            IconName::ChevronUp
        } else {
            IconName::ChevronDown
        })
        .on_click(toggle)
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

pub(in crate::features::haptics) fn list(
    key: &DeviceKey,
    settings: &Rules,
    state: &AppState,
    test: impl Fn(openlogi_core::config::notification_haptics::PatternId) -> gpui::AnyElement,
    cx: &App,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let caption = |text| div().text_caption().text_color(pal.text_muted).child(text);
    let key_for_new = key.clone();
    v_flex()
        .w_full()
        .gap_3()
        .pb_3()
        .border_b_1()
        .border_color(pal.border)
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(caption(tr!("alerts.pattern_library_hint"))),
                )
                .child(
                    control_button("pattern-new")
                        .debug_selector(|| "pattern-new".into())
                        .outline()
                        .icon(IconName::Plus)
                        .label(tr!("alerts.pattern_new"))
                        .on_click(move |_, window, cx| {
                            editor::open(key_for_new.clone(), None, window, cx);
                        }),
                ),
        )
        .children(settings.patterns.iter().map(|pattern| {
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
            h_flex()
                .w_full()
                .gap_2()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_body()
                                        .child(pattern.name.clone()),
                                )
                                .child(caption(refs)),
                        )
                        .child(
                            div()
                                .text_caption()
                                .truncate()
                                .text_color(pal.text_muted)
                                .child(sequence),
                        ),
                )
                .child(test(id))
                .child(
                    control_button(format!("pattern-edit-{id}"))
                        .debug_selector(move || format!("pattern-edit-{id}"))
                        .outline()
                        .label(tr!("alerts.edit"))
                        .on_click(move |_, window, cx| {
                            editor::open(key.clone(), Some(saved.clone()), window, cx);
                        }),
                )
                .child(
                    control_button(format!("pattern-delete-{id}"))
                        .debug_selector(move || format!("pattern-delete-{id}"))
                        .ghost()
                        .label(tr!("alerts.delete"))
                        .disabled(used)
                        .tooltip(if used {
                            tr!("alerts.pattern_used")
                        } else {
                            tr!("alerts.pattern_remove")
                        })
                        .on_click(move |_, window, cx| confirm_delete(remove.clone(), window, cx)),
                )
        }))
}

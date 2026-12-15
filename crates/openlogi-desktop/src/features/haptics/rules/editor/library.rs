//! Applying a template changes only the draft. Deleting or saving a template
//! never rewrites any of the rules that were previously made from it.
use super::{
    App, Context, Draft, Filter, Issue, Panel, RuleForm, RuleProblem, SavedFilter, Window, commit,
    current, hint, hook_app, preset_title, presets, typed,
};
use crate::ui::components::{Toggle, control_button, control_input, localize_placeholder};
use crate::ui::theme::Typography as _;
use gpui::{InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div};
use gpui_kit::component::{
    Selectable as _, WindowExt as _,
    button::{ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex, v_flex,
};

fn confirm_removal(item: SavedFilter, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let target = item.clone();
        alert
            .title(tr!("alerts.delete_title", name = item.name.clone()))
            .description(tr!("alerts.delete_preset"))
            .button_props(
                DialogButtonProps::default()
                    .ok_text(tr!("alerts.delete"))
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok(move |_, _, cx| {
                commit(cx, |s| s.saved_filters.retain(|it| it != &target));
                true
            })
    });
}

impl RuleForm {
    fn apply_filter(
        &mut self,
        filter: &Filter,
        preset: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form_focus(window, cx);
        let draft = Draft::copy(
            filter,
            preset,
            self.hook.then_some(&self.profile),
            window,
            cx,
        );
        *self.draft_mut() = draft;
        self.change(Panel::Conditions, cx);
    }

    fn event_path(&self, cx: &App) -> Option<&str> {
        let path = &self.profile.event_field;
        (self.hook
            && !path.is_empty()
            && self
                .draft()
                .value(cx)
                .clauses
                .iter()
                .any(|c| c.field == *path))
        .then_some(path.as_str())
    }

    fn save_filter(&self, cx: &mut App) -> Result<(), Issue> {
        let name = typed(&self.preset_name, cx);
        if name.is_empty() {
            return Err(Issue::EmptyName);
        }
        let filter = self.draft().value(cx);
        if filter.clauses.is_empty() {
            return Err(Issue::Invalid(RuleProblem::Terms));
        }
        if let Some(e) = filter.clauses.iter().find_map(|c| c.problem(self.hook)) {
            return Err(Issue::Invalid(e));
        }
        if current(cx)
            .saved_filters
            .iter()
            .any(|it| it.hook == self.hook && it.name.to_lowercase() == name.to_lowercase())
        {
            return Err(Issue::Taken);
        }
        let item = SavedFilter {
            name,
            hook: self.hook,
            event_field: self
                .event_path(cx)
                .filter(|_| self.adapt_event)
                .unwrap_or_default()
                .to_owned(),
            filter,
        };
        commit(cx, |s| s.saved_filters.push(item.clone()));
        if current(cx).saved_filters.contains(&item) {
            Ok(())
        } else {
            Err(Issue::Conflict)
        }
    }

    pub(super) fn store_panel(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        localize_placeholder(&self.preset_name, tr!("alerts.preset_name"), window, cx);
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .debug_selector(|| "preset-name".into())
                            .flex_1()
                            .min_w_0()
                            .child(control_input(&self.preset_name)),
                    )
                    .child(
                        control_button("preset-save")
                            .debug_selector(|| "preset-save".into())
                            .outline()
                            .label(tr!("alerts.save_filter"))
                            .on_click(cx.listener(|form, _, window, cx| {
                                if let Err(error) = form.save_filter(cx) {
                                    form.issue = Some(error);
                                    cx.notify();
                                } else {
                                    form.form_focus(window, cx);
                                    form.preset_name
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                    form.change(Panel::Presets, cx);
                                }
                            })),
                    ),
            )
            .children(self.event_path(cx).map(|path| {
                div().debug_selector(|| "preset-event-path".into()).child(
                    Toggle::new("preset-adapt")
                        .label(tr!("alerts.bind_event", field = path.to_owned()))
                        .selected(self.adapt_event)
                        .on_change(cx.listener(|form, selected, _, cx| {
                            form.adapt_event = *selected;
                            cx.notify();
                        })),
                )
            }))
            .child(hint(tr!("alerts.store_hint"), cx))
            .into_any_element()
    }

    pub(super) fn presets_panel(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let app = if self.hook {
            hook_app(&typed(&self.hook_id, cx)).unwrap_or_default()
        } else {
            self.windows_id(cx)
        };
        let specific = self.hook && !app.is_empty() && presets().iter().any(|p| p.app == app);
        let templates = presets().iter().filter(|item| {
            if self.hook {
                if specific {
                    item.app == app
                } else {
                    item.app == openlogi_core::config::notification_haptics::HOOK_TEMPLATE
                }
            } else {
                item.app.is_empty() || item.app == app
            }
        });
        let grid = div()
            .grid()
            .grid_cols(3)
            .gap_1()
            .w_full()
            .children(templates.map(|item| {
                let name = preset_title(&item.id);
                control_button(format!("preset-{}", item.id))
                    .debug_selector(move || format!("preset-{}", item.id))
                    .outline()
                    .min_w_0()
                    .w_full()
                    .accessibility_label(name.clone())
                    .tooltip(name.clone())
                    .child(div().min_w_0().truncate().child(name))
                    .on_click(cx.listener(move |form, _, window, cx| {
                        let snapshot = item.instantiate(form.hook.then_some(&form.profile));
                        form.apply_filter(&snapshot, &item.id, window, cx);
                    }))
            }));
        let mut library = v_flex().w_full().gap_1().child(grid);
        let saved = current(cx)
            .saved_filters
            .into_iter()
            .filter(|it| it.hook == self.hook);
        for (index, item) in saved.enumerate() {
            if index == 0 {
                library =
                    library.child(div().mt_1().text_caption().child(tr!("alerts.my_filters")));
            }
            let remove = item.clone();
            library = library.child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        control_button(format!("saved-{index}"))
                            .debug_selector(move || format!("saved-{index}"))
                            .outline()
                            .justify_start()
                            .min_w_0()
                            .flex_1()
                            .accessibility_label(item.name.clone())
                            .tooltip(item.name.clone())
                            .child(div().min_w_0().truncate().child(item.name.clone()))
                            .on_click(cx.listener(move |form, _, window, cx| {
                                let snapshot = item.instantiate(form.hook.then_some(&form.profile));
                                form.apply_filter(&snapshot, "", window, cx);
                                if typed(&form.label, cx).is_empty() {
                                    form.label.update(cx, |s, cx| {
                                        s.set_value(item.name.clone(), window, cx);
                                    });
                                }
                            })),
                    )
                    .child(
                        control_button(format!("delete-saved-{index}"))
                            .debug_selector(move || format!("delete-saved-{index}"))
                            .ghost()
                            .label(tr!("alerts.delete"))
                            .on_click(move |_, window, cx| {
                                confirm_removal(remove.clone(), window, cx);
                            }),
                    ),
            );
        }
        library
            .child(hint(tr!("alerts.copy_hint"), cx))
            .into_any_element()
    }
}

//! Draft fields are local inputs, not live application preferences.
use super::{
    App, Clause, Context, Entity, Filter, InputEvent, InputState, Join, Operator, Panel, RuleForm,
    SharedString, WINDOWS_FIELDS, Window, hint, input, typed,
};
use crate::ui::components::{control_button, control_input, localize_placeholder};
use crate::ui::theme::{SelectableStyle as _, Typography as _};
use gpui::{
    AppContext as _, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px,
};
use gpui_kit::component::{
    IconName, Selectable as _,
    button::{ButtonGroup, ButtonVariants as _},
    h_flex,
    input::{Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};

use super::{Adapter, HookSource};

fn label(field: &str, hook: Option<&HookSource>) -> SharedString {
    if let Some(profile) = hook
        && !field.is_empty()
    {
        return match profile.field_labels.get(field) {
            Some(key) if key.starts_with("alerts.") => super::super::translated(key),
            Some(name) if !name.trim().is_empty() => name.clone().into(),
            _ => field.to_owned().into(),
        };
    }
    match field {
        "text" => tr!("alerts.field_text"),
        "title" => tr!("alerts.field_title"),
        "body" => tr!("alerts.field_body"),
        "app_name" => tr!("alerts.field_name"),
        "app_id" => tr!("alerts.field_id"),
        "" => tr!("alerts.custom"),
        other => other.to_owned().into(),
    }
}

const OPERATORS: &[Operator] = &[
    Operator::Contains,
    Operator::Excludes,
    Operator::Equals,
    Operator::NotEquals,
    Operator::StartsWith,
    Operator::EndsWith,
    Operator::Token,
    Operator::NotToken,
    Operator::Regex,
    Operator::NotRegex,
    Operator::Exists,
    Operator::Missing,
];

fn op_label(op: Operator) -> SharedString {
    match op {
        Operator::Contains => tr!("alerts.include"),
        Operator::Excludes => tr!("alerts.exclude"),
        Operator::Equals => tr!("alerts.equals"),
        Operator::NotEquals => tr!("alerts.not_equals"),
        Operator::StartsWith => tr!("alerts.starts"),
        Operator::EndsWith => tr!("alerts.ends"),
        Operator::Token => tr!("alerts.token"),
        Operator::NotToken => tr!("alerts.not_token"),
        Operator::Regex => tr!("alerts.regex"),
        Operator::NotRegex => tr!("alerts.not_regex"),
        Operator::Exists => tr!("alerts.exists"),
        Operator::Missing => tr!("alerts.missing"),
    }
}

fn watch(entity: &Entity<InputState>, cx: &mut Context<RuleForm>) {
    cx.subscribe(entity, |form, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            form.issue = None;
            cx.notify();
        }
    })
    .detach();
}

struct Row {
    // The empty suggestion selects a user-defined JSON path.
    field: String,
    path: Entity<InputState>,
    op: Operator,
    value: Entity<InputState>,
    lines: Option<Entity<TextareaState>>,
}

impl Row {
    fn new(
        clause: &Clause,
        profile: Option<&HookSource>,
        window: &mut Window,
        cx: &mut Context<RuleForm>,
    ) -> Self {
        let custom = profile
            .is_some_and(|p| clause.field != p.event_field && !p.fields.contains(&clause.field));
        let path = input(if custom { &clause.field } else { "" }, window, cx);
        let value = input(&clause.value, window, cx);
        watch(&path, cx);
        watch(&value, cx);
        Self {
            field: if custom {
                String::new()
            } else {
                clause.field.clone()
            },
            path,
            op: clause.op,
            value,
            lines: None,
        }
    }

    fn operand(&self, cx: &App) -> String {
        if let Some(area) = &self.lines {
            let text = area.read(cx).value();
            if matches!(self.op, Operator::Regex | Operator::NotRegex) {
                return text.to_string();
            }
            return text
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(",");
        }
        if matches!(self.op, Operator::Regex | Operator::NotRegex) {
            self.value.read(cx).value().to_string()
        } else {
            typed(&self.value, cx)
        }
    }

    fn clause(&self, cx: &App) -> Clause {
        Clause {
            field: if self.field.is_empty() {
                typed(&self.path, cx)
            } else {
                self.field.clone()
            },
            op: self.op,
            value: if self.op.needs_value() {
                self.operand(cx)
            } else {
                String::new()
            },
        }
    }

    fn toggle_lines(&mut self, window: &mut Window, cx: &mut Context<RuleForm>) {
        let text = self.operand(cx);
        if self.lines.take().is_some() {
            self.value.update(cx, |s, cx| {
                s.set_value(text, window, cx);
            });
        } else {
            let lines = if matches!(self.op, Operator::Regex | Operator::NotRegex) {
                text
            } else {
                openlogi_core::config::notification_haptics::terms(&text)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let area = cx.new(|cx| {
                let mut state = TextareaState::new(window, cx).rows(4);
                state.set_value(lines, window, cx);
                state
            });
            cx.subscribe(&area, |form, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    form.issue = None;
                    cx.notify();
                }
            })
            .detach();
            area.update(cx, |s, cx| s.focus(window, cx));
            self.lines = Some(area);
        }
    }
}

#[derive(Default)]
pub(super) struct Draft {
    join: Join,
    rows: Vec<Row>,
    pub(super) preset: String,
}

impl Draft {
    pub(super) fn copy(
        filter: &Filter,
        preset: &str,
        profile: Option<&HookSource>,
        window: &mut Window,
        cx: &mut Context<RuleForm>,
    ) -> Self {
        Self {
            join: filter.join,
            rows: filter
                .clauses
                .iter()
                .map(|c| Row::new(c, profile, window, cx))
                .collect(),
            preset: preset.to_owned(),
        }
    }

    pub(super) fn value(&self, cx: &App) -> Filter {
        Filter {
            join: self.join,
            clauses: self.rows.iter().map(|row| row.clause(cx)).collect(),
        }
    }
}

impl RuleForm {
    fn add_clause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let clause = if self.hook {
            Clause::new(&self.profile.event_field, Operator::Equals, "")
        } else {
            Clause::new("text", Operator::Contains, "")
        };
        let row = Row::new(&clause, self.hook.then_some(&self.profile), window, cx);
        row.value.update(cx, |state, cx| state.focus(window, cx));
        self.draft_mut().rows.push(row);
        self.change(Panel::Conditions, cx);
    }

    fn join_switch(&self, cx: &Context<Self>) -> gpui::AnyElement {
        ButtonGroup::new("rule-join")
            .outline()
            .children([Join::All, Join::Any].into_iter().map(|join| {
                let active = self.draft().join == join;
                control_button(format!("join-{join:?}"))
                    .debug_selector(move || format!("join-{join:?}"))
                    .label(if join == Join::All {
                        tr!("alerts.join_all")
                    } else {
                        tr!("alerts.join_any")
                    })
                    .selected(active)
                    .selected_segment(active, cx)
                    .on_click(cx.listener(move |form, _, _, cx| {
                        form.draft_mut().join = join;
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    fn conditions_header(&self, cx: &Context<Self>) -> gpui::AnyElement {
        h_flex()
            .w_full()
            .gap_2()
            .child(self.join_switch(cx))
            .child(div().flex_1())
            .child(
                control_button("rule-add-clause")
                    .debug_selector(|| "rule-add-clause".into())
                    .outline()
                    .icon(IconName::Plus)
                    .label(tr!("alerts.add_clause"))
                    .on_click(cx.listener(|form, _, window, cx| form.add_clause(window, cx))),
            )
            .into_any_element()
    }

    fn choices(&self, cx: &App) -> Vec<String> {
        if self.hook {
            let mut fields = self.profile.suggestions(self.preview.sample(cx).as_ref());
            fields.push(String::new());
            fields
        } else {
            WINDOWS_FIELDS.iter().map(|s| (*s).to_owned()).collect()
        }
    }

    fn select_field(
        &mut self,
        index: usize,
        field: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sampled = self.hook
            && !field.is_empty()
            && field != self.profile.event_field
            && !self.profile.fields.contains(&field);
        let Some(row) = self.draft_mut().rows.get_mut(index) else {
            return;
        };
        if sampled {
            row.field.clear();
            row.path.update(cx, |s, cx| s.set_value(field, window, cx));
        } else {
            row.field = field;
        }
        if row.field.is_empty() {
            row.path.update(cx, |s, cx| s.focus(window, cx));
        } else {
            self.form_focus(window, cx);
        }
        self.change(Panel::Conditions, cx);
    }

    fn select_operator(
        &mut self,
        index: usize,
        op: Operator,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.draft_mut().rows.get_mut(index) else {
            return;
        };
        row.op = op;
        if op.needs_value() {
            row.value.update(cx, |s, cx| s.focus(window, cx));
        } else {
            self.form_focus(window, cx);
        }
        self.change(Panel::Conditions, cx);
    }

    fn selector_choices(
        form: &gpui::WeakEntity<Self>,
        index: usize,
        is_field: bool,
        mut menu: gpui_kit::component::menu::PopupMenu,
        cx: &App,
    ) -> gpui_kit::component::menu::PopupMenu {
        let Some(view) = form.upgrade() else {
            return menu;
        };
        let state = view.read(cx);
        let Some(row) = state.draft().rows.get(index) else {
            return menu;
        };
        menu = menu
            .max_h(px(310.))
            .min_w(px(158.))
            .max_w(px(375.))
            .scrollable(true);
        if is_field {
            for field in state.choices(cx) {
                let target = form.clone();
                let name = label(&field, state.hook.then_some(&state.profile));
                let checked = if row.field.is_empty() {
                    typed(&row.path, cx) == field
                } else {
                    row.field == field
                };
                menu = menu.item(PopupMenuItem::new(name).checked(checked).on_click(
                    move |_, window, cx| {
                        let target = target.clone();
                        let field = field.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = target.update(cx, |form, cx| {
                                form.select_field(index, field, window, cx);
                            });
                        });
                    },
                ));
            }
        } else {
            for &op in OPERATORS {
                let target = form.clone();
                menu = menu.item(
                    PopupMenuItem::new(op_label(op))
                        .checked(row.op == op)
                        .on_click(move |_, window, cx| {
                            let target = target.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = target.update(cx, |form, cx| {
                                    form.select_operator(index, op, window, cx);
                                });
                            });
                        }),
                );
            }
        }
        menu
    }

    fn selector(&self, index: usize, is_field: bool, cx: &Context<Self>) -> gpui::AnyElement {
        let row = &self.draft().rows[index];
        let (name, title) = if is_field {
            (
                "field",
                label(&row.field, self.hook.then_some(&self.profile)),
            )
        } else {
            ("op", op_label(row.op))
        };
        let tooltip = if is_field && row.field.is_empty() {
            tr!("alerts.json_path")
        } else if is_field && self.hook {
            SharedString::from(row.field.clone())
        } else {
            title.clone()
        };
        let form = cx.weak_entity();
        let custom = is_field && row.field.is_empty();
        let button = control_button(format!("clause-{name}-{index}"))
            .debug_selector(move || format!("clause-{name}-{index}"))
            .outline()
            .flex_shrink_0()
            .accessibility_label(title.clone())
            .tooltip(tooltip);
        let button = if custom {
            button.icon(IconName::ChevronDown)
        } else {
            button
                .w(px(if is_field { 148. } else { 130. }))
                .justify_between()
                .child(div().flex_1().min_w_0().truncate().child(title))
                .child(IconName::ChevronDown)
        };
        let picker = button.dropdown_menu(move |menu, _, cx| {
            Self::selector_choices(&form, index, is_field, menu, cx)
        });
        if custom {
            h_flex()
                .w(px(148.))
                .flex_shrink_0()
                .gap_1()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .debug_selector(move || format!("clause-path-{index}"))
                        .child(control_input(&row.path)),
                )
                .child(picker)
                .into_any_element()
        } else {
            picker.into_any_element()
        }
    }

    fn operand(
        row: &Row,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if !row.op.needs_value() {
            return div().flex_1().into_any_element();
        }
        let regex = matches!(row.op, Operator::Regex | Operator::NotRegex);
        let placeholder = if regex {
            tr!("alerts.regex_hint")
        } else {
            tr!("alerts.terms_hint")
        };
        localize_placeholder(&row.value, placeholder, window, cx);
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .debug_selector(move || format!("clause-value-{index}"))
                    .child(control_input(&row.value)),
            )
            .child(
                control_button(format!("edit-values-{index}"))
                    .debug_selector(move || format!("edit-values-{index}"))
                    .ghost()
                    .icon(IconName::Ellipsis)
                    .accessibility_label(tr!("alerts.expand"))
                    .tooltip(tr!("alerts.expand"))
                    .on_click(cx.listener(move |form, _, window, cx| {
                        form.draft_mut().rows[index].toggle_lines(window, cx);
                        form.change(Panel::Values(index), cx);
                    })),
            )
            .into_any_element()
    }

    pub(super) fn finish_values(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Panel::Values(index) = self.panel
            && let Some(row) = self.draft_mut().rows.get_mut(index)
            && row.lines.is_some()
        {
            row.toggle_lines(window, cx);
        }
    }

    pub(super) fn edit_values(&self, index: usize, cx: &Context<Self>) -> gpui::AnyElement {
        let row = &self.draft().rows[index];
        let field = if row.field.is_empty() {
            typed(&row.path, cx).into()
        } else {
            label(&row.field, self.hook.then_some(&self.profile))
        };
        let hint_text = if matches!(row.op, Operator::Regex | Operator::NotRegex) {
            tr!("alerts.regex_hint")
        } else {
            tr!("alerts.lines")
        };
        v_flex()
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_body()
                            .child(format!("{field} · {}", op_label(row.op))),
                    )
                    .child(
                        control_button("values-done")
                            .debug_selector(|| "values-done".into())
                            .ghost()
                            .icon(IconName::ArrowLeft)
                            .label(tr!("alerts.collapse"))
                            .on_click(cx.listener(|form, _, window, cx| {
                                form.show(Panel::Conditions, window, cx);
                            })),
                    ),
            )
            .children(row.lines.as_ref().map(|area| {
                div()
                    .w_full()
                    .debug_selector(move || format!("clause-lines-{index}"))
                    .child(Textarea::new(area).h(px(108.)))
            }))
            .child(hint(hint_text, cx))
            .into_any_element()
    }

    fn condition_row(
        &self,
        index: usize,
        row: &Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if row.field.is_empty() {
            localize_placeholder(&row.path, tr!("alerts.path_hint"), window, cx);
        }
        let line = h_flex()
            .w_full()
            .gap_2()
            .child(self.selector(index, true, cx))
            .child(self.selector(index, false, cx))
            .child(Self::operand(row, index, window, cx))
            .child(
                control_button(format!("remove-{index}"))
                    .debug_selector(move || format!("remove-{index}"))
                    .ghost()
                    .icon(IconName::Close)
                    .accessibility_label(tr!("alerts.remove"))
                    .tooltip(tr!("alerts.remove"))
                    .on_click(cx.listener(move |form, _, window, cx| {
                        form.form_focus(window, cx);
                        form.draft_mut().rows.remove(index);
                        form.change(Panel::Conditions, cx);
                    })),
            );
        line.into_any_element()
    }

    pub(super) fn conditions(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let draft = self.draft();
        let mut section = v_flex()
            .debug_selector(|| "rule-filter".into())
            .w_full()
            .gap_2()
            .child(self.conditions_header(cx));
        for (index, row) in draft.rows.iter().enumerate() {
            section = section.child(self.condition_row(index, row, window, cx));
        }
        let help = if draft.rows.is_empty() {
            if self.hook && !self.profile.require_filter {
                tr!("alerts.any_event")
            } else if self.hook {
                tr!("alerts.empty_hook")
            } else {
                tr!("alerts.all_hint")
            }
        } else if draft
            .rows
            .iter()
            .any(|row| matches!(row.op, Operator::Token | Operator::NotToken))
        {
            tr!("alerts.marker_hint")
        } else if self.hook && self.profile.adapter == Adapter::Json {
            tr!("alerts.json_hint")
        } else if self.hook {
            tr!("alerts.hook_hint")
        } else {
            tr!("alerts.filter_hint")
        };
        section.child(hint(help, cx)).into_any_element()
    }
}

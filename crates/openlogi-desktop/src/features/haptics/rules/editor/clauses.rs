//! Draft fields are local inputs, not live application preferences.
use super::{
    App, Clause, Context, Entity, Filter, InputEvent, InputState, Join, Operator, Panel, RuleForm,
    SharedString, WINDOWS_FIELDS, Window, hint, input, typed,
};
use crate::ui::components::{control_button, control_input, localize_placeholder};
use crate::ui::theme::{self, SelectableStyle as _, Typography as _};
use gpui::{
    AppContext as _, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px,
};
use gpui_kit::component::{
    IconName, Selectable as _,
    button::{ButtonGroup, ButtonVariants as _},
    h_flex,
    input::{Textarea, TextareaState},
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
    expanded: Option<Entity<TextareaState>>,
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
            expanded: None,
        }
    }

    fn operand(&self, cx: &App) -> String {
        if let Some(area) = &self.expanded {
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

    fn expand(&mut self, window: &mut Window, cx: &mut Context<RuleForm>) {
        let text = self.operand(cx);
        if self.expanded.take().is_some() {
            self.value.update(cx, |s, cx| {
                s.set_value(text, window, cx);
                s.focus(window, cx);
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
            self.expanded = Some(area);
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
        self.change(Panel::None, cx);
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
            .child(div().text_body().child(tr!("alerts.condition")))
            .child(self.join_switch(cx))
            .child(div().flex_1())
            .child(self.panel_button("rule-presets", tr!("alerts.apply"), Panel::Presets, cx))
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

    fn fields_panel(&self, index: usize, cx: &Context<Self>) -> gpui::AnyElement {
        let mut fields = if self.hook {
            self.profile.suggestions(self.preview.sample(cx).as_ref())
        } else {
            WINDOWS_FIELDS.iter().map(|s| (*s).to_owned()).collect()
        };
        if self.hook {
            fields.push(String::new());
        }
        div()
            .grid()
            .grid_cols(3)
            .w_full()
            .gap_1()
            .children(fields.into_iter().enumerate().map(|(position, field)| {
                let active = self.draft().rows[index].field == field;
                let id = if field.is_empty() {
                    "custom".to_owned()
                } else {
                    field.clone()
                };
                control_button(format!("field-{index}-{position}"))
                    .debug_selector(move || format!("field-{id}"))
                    .w_full()
                    .min_w_0()
                    .outline()
                    .accessibility_label(label(&field, self.hook.then_some(&self.profile)))
                    .tooltip(if field.is_empty() {
                        tr!("alerts.path_hint")
                    } else {
                        field.clone().into()
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(label(&field, self.hook.then_some(&self.profile))),
                    )
                    .selected(active)
                    .selected_segment(active, cx)
                    .on_click(cx.listener(move |form, _, window, cx| {
                        let sampled = form.hook
                            && !field.is_empty()
                            && field != form.profile.event_field
                            && !form.profile.fields.contains(&field);
                        let row = &mut form.draft_mut().rows[index];
                        if sampled {
                            row.field.clear();
                            row.path
                                .update(cx, |s, cx| s.set_value(field.clone(), window, cx));
                        } else {
                            row.field.clone_from(&field);
                        }
                        if field.is_empty() {
                            row.path.update(cx, |s, cx| s.focus(window, cx));
                        } else {
                            form.form_focus(window, cx);
                        }
                        form.change(Panel::None, cx);
                    }))
            }))
            .into_any_element()
    }

    fn operators_panel(&self, index: usize, cx: &Context<Self>) -> gpui::AnyElement {
        div()
            .grid()
            .grid_cols(4)
            .w_full()
            .gap_1()
            .children(OPERATORS.iter().copied().map(|op| {
                let active = self.draft().rows[index].op == op;
                control_button(format!("operator-{op:?}"))
                    .debug_selector(move || format!("operator-{op:?}"))
                    .w_full()
                    .min_w_0()
                    .outline()
                    .accessibility_label(op_label(op))
                    .tooltip(op_label(op))
                    .child(div().min_w_0().truncate().child(op_label(op)))
                    .selected(active)
                    .selected_segment(active, cx)
                    .on_click(cx.listener(move |form, _, window, cx| {
                        form.form_focus(window, cx);
                        let row = &mut form.draft_mut().rows[index];
                        if row.expanded.is_some() {
                            row.expand(window, cx);
                        }
                        row.op = op;
                        if op.needs_value() {
                            row.value.update(cx, |s, cx| s.focus(window, cx));
                        } else {
                            form.form_focus(window, cx);
                        }
                        form.change(Panel::None, cx);
                    }))
            }))
            .into_any_element()
    }

    fn selector(&self, index: usize, is_field: bool, cx: &Context<Self>) -> gpui::AnyElement {
        let row = &self.draft().rows[index];
        let (name, panel, title) = if is_field {
            (
                "field",
                Panel::Field(index),
                label(&row.field, self.hook.then_some(&self.profile)),
            )
        } else {
            ("op", Panel::Operator(index), op_label(row.op))
        };
        let active = self.panel == panel;
        let tooltip = if is_field && self.hook && !row.field.is_empty() {
            SharedString::from(row.field.clone())
        } else {
            title.clone()
        };
        control_button(format!("clause-{name}-{index}"))
            .debug_selector(move || format!("clause-{name}-{index}"))
            .outline()
            .w(px(if is_field { 148. } else { 130. }))
            .flex_shrink_0()
            .justify_between()
            .icon(IconName::ChevronDown)
            .accessibility_label(title.clone())
            .tooltip(tooltip)
            .child(div().min_w_0().truncate().child(title))
            .selected(active)
            .selected_segment(active, cx)
            .on_click(cx.listener(move |form, _, window, cx| form.toggle(panel, window, cx)))
            .into_any_element()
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
        let mut cell = h_flex().flex_1().min_w_0().gap_1();
        if row.expanded.is_some() {
            cell = cell.child(div().flex_1().min_w_0().child(hint(
                if regex {
                    tr!("alerts.regex")
                } else {
                    tr!("alerts.lines")
                },
                cx,
            )));
        } else {
            cell = cell.child(
                div()
                    .min_w_0()
                    .flex_1()
                    .debug_selector(move || format!("clause-value-{index}"))
                    .child(control_input(&row.value)),
            );
        }
        let edit = if row.expanded.is_some() {
            tr!("alerts.collapse")
        } else {
            tr!("alerts.expand")
        };
        cell.child(
            control_button(format!("expand-{index}"))
                .debug_selector(move || format!("expand-{index}"))
                .ghost()
                .accessibility_label(edit.clone())
                .tooltip(edit.clone())
                .label(if row.expanded.is_some() {
                    edit
                } else {
                    SharedString::from("…")
                })
                .on_click(cx.listener(move |form, _, window, cx| {
                    form.draft_mut().rows[index].expand(window, cx);
                    form.change(Panel::None, cx);
                })),
        )
        .into_any_element()
    }

    fn condition_row(
        &self,
        index: usize,
        row: &Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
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
                        form.change(Panel::None, cx);
                    })),
            );
        let mut content = v_flex().w_full().gap_1().child(line);
        if self.panel == Panel::Field(index) {
            content = content.child(self.fields_panel(index, cx));
        }
        if self.panel == Panel::Operator(index) {
            content = content.child(self.operators_panel(index, cx));
        }
        if row.field.is_empty() {
            localize_placeholder(&row.path, tr!("alerts.path_hint"), window, cx);
            content = content.child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().text_caption().child(tr!("alerts.json_path")))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(move || format!("clause-path-{index}"))
                            .child(control_input(&row.path)),
                    ),
            );
        }
        if let Some(area) = &row.expanded {
            content = content.child(
                div()
                    .w_full()
                    .debug_selector(move || format!("clause-lines-{index}"))
                    .child(Textarea::new(area).h(px(108.))),
            );
        }
        content.into_any_element()
    }

    pub(super) fn conditions(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let pal = theme::palette(cx);
        let draft = self.draft();
        let mut section = v_flex()
            .debug_selector(|| "rule-filter".into())
            .w_full()
            .gap_2()
            .border_t_1()
            .border_b_1()
            .border_color(pal.border)
            .py_3()
            .child(self.conditions_header(cx));
        if self.panel == Panel::Presets {
            section = section.child(self.presets_panel(cx));
        }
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

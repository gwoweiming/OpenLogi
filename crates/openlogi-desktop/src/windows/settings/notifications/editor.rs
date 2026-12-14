//! One shared rule editor, opened from either Settings or the mouse panel.
//! Only Save touches the live configuration.
use super::{
    App, AppState, Condition, Feedback, MODES, NotificationRule, SharedString, Window, commit,
    condition_label, current, mode_label,
    sources::{self, Source},
};
use crate::ui::components::{
    control_button, control_input, localize_placeholder, save_cancel_footer,
};
use crate::ui::theme::{self, SelectableStyle as _, Typography as _};
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Task, div, px, rems,
};
use gpui_kit::component::{
    IconName, Selectable as _, WindowExt as _,
    button::{ButtonGroup, ButtonVariants as _},
    h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use openlogi_core::config::notification_haptics::RuleProblem;

pub(crate) fn open_editor(original: Option<&NotificationRule>, window: &mut Window, cx: &mut App) {
    let editing = original.is_some();
    let editor = cx.new(|cx| RuleForm::new(original.cloned(), window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        let form = editor.clone();
        dialog
            .w(px(550.))
            .title(if editing {
                tr!("alerts.edit_title")
            } else {
                tr!("alerts.add")
            })
            .child(editor.clone())
            .footer(save_cancel_footer())
            .on_ok(move |_, window, cx| form.update(cx, |form, cx| form.save(window, cx)))
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Selected,
    Choosing,
    Manual,
}

const FILTERS: [Condition; 6] = [
    Condition::Any,
    Condition::Direct,
    Condition::Mention,
    Condition::Everyone,
    Condition::DirectOrMention,
    Condition::Meeting,
];

fn input(value: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx);
        state.set_value(value.to_owned(), window, cx);
        state
    })
}

fn typed(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().replace('\0', "").trim().to_owned()
}

#[derive(Clone, Copy)]
enum Issue {
    Invalid(RuleProblem),
    Duplicate,
    Conflict,
}

impl Issue {
    fn message(self) -> SharedString {
        match self {
            Self::Invalid(RuleProblem::Empty) => tr!("alerts.required"),
            Self::Invalid(RuleProblem::Reserved) => tr!("alerts.reserved"),
            Self::Invalid(RuleProblem::Terms) => tr!("alerts.bad_terms"),
            Self::Duplicate => tr!("alerts.duplicate"),
            Self::Conflict => tr!("alerts.conflict"),
        }
    }
}

struct RuleForm {
    original: Option<NotificationRule>,
    entry: Entry,
    apps: Vec<Source>,
    selected: String,
    query: Entity<InputState>,
    _search: Subscription,
    app: Entity<InputState>,
    label: Entity<InputState>,
    condition: Condition,
    include: Entity<InputState>,
    exclude: Entity<InputState>,
    feedback: Feedback,
    issue: Option<Issue>,
    _load: Task<()>,
}

impl RuleForm {
    fn new(
        original: Option<NotificationRule>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = original
            .clone()
            .unwrap_or_else(|| NotificationRule::new("", "", Feedback::Single));
        let apps = sources::choices(&draft.app, Vec::new());
        let query = input("", window, cx);
        let search = cx.subscribe(&query, |form, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                form.issue = None;
                cx.notify();
            }
        });
        let load = cx.spawn(async move |editor, cx| {
            let items = cx
                .background_executor()
                .spawn(async { sources::registered() })
                .await;
            let _ = editor.update(cx, |form, cx| {
                form.apps = sources::choices(&form.selected, items);
                cx.notify();
            });
        });
        Self {
            original,
            entry: Entry::Selected,
            apps,
            selected: draft.app.clone(),
            query,
            _search: search,
            app: input(&draft.app, window, cx),
            label: input(&draft.label, window, cx),
            condition: draft.condition,
            include: input(&draft.include, window, cx),
            exclude: input(&draft.exclude, window, cx),
            feedback: draft.feedback,
            issue: None,
            _load: load,
        }
    }

    fn value(&self, cx: &App) -> NotificationRule {
        NotificationRule {
            id: self.original.as_ref().map_or_default(|r| r.id.clone()),
            app: if self.entry == Entry::Manual {
                typed(&self.app, cx)
            } else {
                self.selected.clone()
            },
            label: typed(&self.label, cx),
            condition: self.condition,
            include: typed(&self.include, cx),
            exclude: typed(&self.exclude, cx),
            feedback: self.feedback,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.entry == Entry::Choosing {
            let text = typed(&self.query, cx);
            let mut matching = self.apps.iter().filter(|s| s.matches(&text));
            if let Some(first) = matching.next()
                && matching.next().is_none()
            {
                self.pick(first.id.clone(), window, cx);
            } else {
                self.issue = Some(Issue::Invalid(RuleProblem::Empty));
                cx.notify();
            }
            return false;
        }
        self.issue = self.try_save(cx).err();
        cx.notify();
        self.issue.is_none()
    }

    fn try_save(&self, cx: &mut App) -> Result<(), Issue> {
        let mut draft = self.value(cx);
        if let Some(issue) = draft.problem() {
            return Err(Issue::Invalid(issue));
        }
        let settings = current(cx);
        if settings.rules.iter().any(|r| {
            r.id != draft.id
                && r.app.eq_ignore_ascii_case(&draft.app)
                && r.condition == draft.condition
                && r.include.to_lowercase() == draft.include.to_lowercase()
                && r.exclude.to_lowercase() == draft.exclude.to_lowercase()
        }) {
            return Err(Issue::Duplicate);
        }
        if let Some(original) = &self.original {
            if settings.rule(&original.id) != Some(original) {
                return Err(Issue::Conflict);
            }
        } else {
            let mut index = 1;
            while settings.rule(&format!("rule_{index}")).is_some() {
                index += 1;
            }
            draft.id = format!("rule_{index}");
        }
        commit(cx, |settings| {
            if let Some(saved) = settings.rules.iter_mut().find(|r| r.id == draft.id) {
                saved.clone_from(&draft);
            } else if draft.needs_text() {
                // Put a specific rule before any existing catch-all.
                settings.rules.insert(0, draft.clone());
            } else {
                // An exact app such as Chrome must precede an existing
                // all-browser fallback, even without a text filter.
                let before = settings
                    .rules
                    .iter()
                    .position(|rule| {
                        !rule.needs_text()
                            && openlogi_core::config::notification_haptics::matches_app(
                                &rule.app, &draft.app, &draft.app,
                            )
                    })
                    .unwrap_or(settings.rules.len());
                settings.rules.insert(before, draft.clone());
            }
        });
        if AppState::try_read(cx).is_some_and(|state| {
            state.app_settings().notification_haptics.rule(&draft.id) == Some(&draft)
        }) {
            Ok(())
        } else {
            Err(Issue::Conflict)
        }
    }

    fn pick(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        // The search field disappears after selection. Move focus inside
        // the dialog so Save and Cancel still reach its action handlers.
        self.label.update(cx, |state, cx| state.focus(window, cx));
        self.app
            .update(cx, |input, cx| input.set_value(id.clone(), window, cx));
        self.selected = id;
        self.entry = Entry::Selected;
        self.issue = None;
        cx.notify();
    }

    fn chooser(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let query = typed(&self.query, cx);
        let pal = theme::palette(cx);
        let mut list = v_flex().w_full().max_h(px(5. * theme::CONTROL_H));
        let mut found = false;
        for item in self.apps.iter().filter(|s| s.matches(&query)) {
            found = true;
            let id = item.id.clone();
            list = list.child(
                control_button(format!("choice-{id}"))
                    .debug_selector(|| format!("source-{}", item.id))
                    .w_full()
                    .flex_shrink_0()
                    .justify_start()
                    .ghost()
                    .accessibility_label(item.title())
                    .tooltip(id.clone())
                    .child(div().w_full().min_w_0().truncate().child(item.title()))
                    .on_click(
                        cx.listener(move |form, _, window, cx| form.pick(id.clone(), window, cx)),
                    ),
            );
        }
        if !found {
            list = list.child(
                div()
                    .p_2()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("alerts.no_source")),
            );
        }
        div()
            .flex_shrink_0()
            .w_full()
            .border_1()
            .border_color(pal.border)
            .rounded_md()
            .child(list.overflow_y_scrollbar())
            .into_any_element()
    }

    fn source_field(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let field = match self.entry {
            Entry::Manual => control_input(&self.app).into_any_element(),
            Entry::Choosing => control_input(&self.query).into_any_element(),
            Entry::Selected => {
                let title = self
                    .apps
                    .iter()
                    .find(|a| a.id == self.selected)
                    .map_or_else(|| tr!("alerts.pick"), Source::title);
                control_button("rule-choose")
                    .outline()
                    .w_full()
                    .justify_between()
                    .accessibility_label(title.clone())
                    .child(div().min_w_0().truncate().child(title))
                    .icon(IconName::ChevronDown)
                    .on_click(cx.listener(|form, _, window, cx| form.start_search(window, cx)))
                    .into_any_element()
            }
        };
        let row = h_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(theme::CONTROL_H))
                    .debug_selector(|| "rule-app".into())
                    .child(field),
            )
            .child(
                control_button("rule-manual")
                    .debug_selector(|| "rule-manual".into())
                    .ghost()
                    .label(if self.entry == Entry::Manual {
                        tr!("alerts.from_list")
                    } else {
                        tr!("alerts.manual")
                    })
                    .on_click(cx.listener(|form, _, window, cx| {
                        if form.entry == Entry::Manual {
                            form.start_search(window, cx);
                        } else {
                            form.entry = Entry::Manual;
                            form.issue = None;
                            form.app.update(cx, |input, cx| input.focus(window, cx));
                            cx.notify();
                        }
                    })),
            );
        let mut field = v_flex().w_full().gap_1().child(row);
        if self.entry == Entry::Choosing {
            field = field.child(self.chooser(cx));
        }
        field.into_any_element()
    }

    fn start_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.entry = Entry::Choosing;
        self.issue = None;
        self.query.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn conditions(&self, cx: &Context<Self>) -> gpui::AnyElement {
        div()
            .grid()
            .grid_cols(3)
            .w_full()
            .gap_1()
            .children(FILTERS.into_iter().map(|condition| {
                control_button(format!("rule-type-{condition:?}"))
                    .debug_selector(move || format!("rule-type-{condition:?}"))
                    .outline()
                    .w_full()
                    .min_w_0()
                    .accessibility_label(condition_label(condition))
                    .tooltip(condition_label(condition))
                    .child(div().min_w_0().truncate().child(condition_label(condition)))
                    .selected(self.condition == condition)
                    .selected_segment(self.condition == condition, cx)
                    .on_click(cx.listener(move |form, _, _, cx| {
                        form.condition = condition;
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    fn modes(&self, cx: &Context<Self>) -> gpui::AnyElement {
        ButtonGroup::new("rule-default")
            .outline()
            .children(MODES.into_iter().map(|mode| {
                control_button(format!("rule-mode-{mode:?}"))
                    .debug_selector(move || format!("rule-mode-{mode:?}"))
                    .min_w(rems(3.25))
                    .label(mode_label(mode))
                    .selected(self.feedback == mode)
                    .selected_segment(self.feedback == mode, cx)
                    .on_click(cx.listener(move |form, _, _, cx| {
                        form.feedback = mode;
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }
}

fn field(title: SharedString, id: &'static str, control: impl IntoElement) -> gpui::AnyElement {
    h_flex()
        .w_full()
        .gap_3()
        .child(div().w(rems(6.)).flex_shrink_0().text_body().child(title))
        .child(
            div()
                .debug_selector(|| id.into())
                .min_w_0()
                .flex_1()
                .child(control),
        )
        .into_any_element()
}

impl Render for RuleForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        localize_placeholder(&self.query, tr!("alerts.search"), window, cx);
        localize_placeholder(&self.app, tr!("alerts.app_hint"), window, cx);
        localize_placeholder(&self.label, tr!("alerts.name_hint"), window, cx);
        localize_placeholder(&self.include, tr!("alerts.include_hint"), window, cx);
        localize_placeholder(&self.exclude, tr!("alerts.exclude_hint"), window, cx);
        let pal = theme::palette(cx);
        let info = if current(cx).windows {
            tr!("alerts.shared")
        } else {
            tr!("alerts.system_off")
        };
        let mut body = v_flex()
            .w_full()
            .gap_3()
            .debug_selector(|| "notification-rule-editor".into())
            .child(div().text_caption().text_color(pal.text_muted).child(info))
            .child(field(
                tr!("alerts.app"),
                "rule-source",
                self.source_field(cx),
            ))
            .child(field(
                tr!("alerts.name"),
                "rule-name",
                control_input(&self.label),
            ))
            .child(field(
                tr!("alerts.condition"),
                "rule-filter",
                self.conditions(cx),
            ))
            .child(field(
                tr!("alerts.include"),
                "rule-include",
                control_input(&self.include),
            ))
            .child(field(
                tr!("alerts.exclude"),
                "rule-exclude",
                control_input(&self.exclude),
            ))
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("alerts.filter_hint")),
            )
            .child(field(
                tr!("alerts.pattern"),
                "rule-feedback",
                self.modes(cx),
            ));
        if let Some(issue) = self.issue {
            body = body.child(
                div()
                    .debug_selector(|| "rule-error".into())
                    .text_caption()
                    .text_color(pal.text_danger)
                    .child(issue.message()),
            );
        }
        body
    }
}

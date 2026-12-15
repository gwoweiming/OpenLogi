//! One rule editor for both channels in the haptics tab.
//! Rule edits stay in the dialog. Presets are independent snapshots.
mod clauses;
mod library;
mod preview;
mod registration;
use super::{
    Adapter, App, AppState, Feedback, HookSource, NotificationRule, SharedString, SourceBook,
    Window, commit, current, preset_title,
    sources::{self, Source},
};
use crate::ui::components::{
    control_button, control_input, localize_placeholder, save_cancel_footer,
};
use crate::ui::theme::{self, SelectableStyle as _, Typography as _};
use clauses::Draft;
use gpui::rems;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Task, div, px,
};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    IconName, Selectable as _, WindowExt as _,
    button::{ButtonGroup, ButtonVariants as _},
    h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use openlogi_core::config::notification_haptics::{
    Clause, Fields, Filter, HOOK_PREFIX, Join, Operator, RuleProblem, SavedFilter, WINDOWS_FIELDS,
    hook_app, presets,
};
use preview::Preview;

pub(in crate::features::haptics) fn open_editor(
    original: Option<&NotificationRule>,
    window: &mut Window,
    cx: &mut App,
) {
    let editing = original.is_some();
    let editor = cx.new(|cx| RuleForm::new(original.cloned(), window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        let form = editor.clone();
        dialog
            .w(px(680.))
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

pub(super) fn input(value: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx);
        state.set_value(value.to_owned(), window, cx);
        state
    })
}

pub(super) fn typed(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().replace('\0', "").trim().to_owned()
}

#[derive(Clone, Copy)]
enum Issue {
    Invalid(RuleProblem),
    Duplicate,
    EmptyName,
    Taken,
    Conflict,
}

impl Issue {
    fn message(self) -> SharedString {
        match self {
            Self::Invalid(RuleProblem::Empty) => tr!("alerts.required"),
            Self::Invalid(RuleProblem::Reserved) => tr!("alerts.reserved"),
            Self::Invalid(RuleProblem::Terms) => tr!("alerts.bad_terms"),
            Self::EmptyName => tr!("alerts.empty_name"),
            Self::Taken => tr!("alerts.taken"),
            Self::Invalid(RuleProblem::EmptyHook) => tr!("alerts.empty_hook"),
            Self::Invalid(RuleProblem::Source) => tr!("alerts.bad_source"),
            Self::Invalid(RuleProblem::Field) => tr!("alerts.bad_field"),
            Self::Invalid(RuleProblem::Regex) => tr!("alerts.bad_regex"),
            Self::Duplicate => tr!("alerts.duplicate"),
            Self::Conflict => tr!("alerts.conflict"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Conditions,
    Values(usize),
    Presets,
    SavePreset,
    Sample,
    Hooks,
}

fn hint(message: SharedString, cx: &App) -> gpui::AnyElement {
    div()
        .text_caption()
        .text_color(theme::palette(cx).text_muted)
        .child(message)
        .into_any_element()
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
    hook: bool,
    hook_id: Entity<InputState>,
    book: SourceBook,
    profile: HookSource,
    previous: std::collections::BTreeMap<Adapter, Draft>,
    windows_draft: Draft,
    hook_draft: Draft,
    panel: Panel,
    preview: Preview,
    preset_name: Entity<InputState>,
    adapt_event: bool,
    registrations: Vec<String>,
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
        let hook = draft.is_hook();
        let hook_id = input(
            draft.app.strip_prefix(HOOK_PREFIX).unwrap_or_default(),
            window,
            cx,
        );
        let book = current(cx).sources;
        let profile = book.hook(&draft.app).unwrap_or(&book.generic).clone();
        cx.subscribe_in(
            &hook_id,
            window,
            |form, source, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    if matches!(form.panel, Panel::Values(_)) {
                        form.finish_values(window, cx);
                        form.panel = Panel::Conditions;
                    }
                    form.change_source(&typed(source, cx));
                    if form.panel == Panel::Hooks {
                        form.refresh_registration(cx);
                    }
                    form.issue = None;
                    cx.notify();
                }
            },
        )
        .detach();
        let local = Draft::copy(
            &draft.filter,
            &draft.preset,
            hook.then_some(&profile),
            window,
            cx,
        );
        let (hook_draft, windows_draft) = if hook {
            (local, Draft::default())
        } else {
            (Draft::default(), local)
        };
        let selected = if hook {
            String::new()
        } else {
            draft.app.clone()
        };
        let apps = sources::choices(&book, &selected, Vec::new());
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
                form.apps = sources::choices(&form.book, &form.selected, items);
                cx.notify();
            });
        });
        Self {
            original,
            entry: Entry::Selected,
            apps,
            app: input(&selected, window, cx),
            selected,
            query,
            _search: search,
            label: input(&draft.label, window, cx),
            hook,
            hook_id,
            windows_draft,
            book,
            profile,
            previous: std::collections::BTreeMap::new(),
            hook_draft,
            panel: Panel::Conditions,
            preview: Preview::new(window, cx),
            preset_name: input("", window, cx),
            adapt_event: true,
            registrations: Vec::new(),
            feedback: draft.feedback,
            issue: None,
            _load: load,
        }
    }

    fn change_source(&mut self, id: &str) {
        let source = self.book.profile(&id.trim().to_lowercase());
        if source.adapter != self.profile.adapter {
            self.previous
                .insert(self.profile.adapter, std::mem::take(&mut self.hook_draft));
            self.hook_draft = self.previous.remove(&source.adapter).unwrap_or_default();
            if self.panel != Panel::Hooks {
                self.panel = Panel::Conditions;
            }
        }
        self.profile.clone_from(source);
    }

    fn draft(&self) -> &Draft {
        if self.hook {
            &self.hook_draft
        } else {
            &self.windows_draft
        }
    }

    fn draft_mut(&mut self) -> &mut Draft {
        if self.hook {
            &mut self.hook_draft
        } else {
            &mut self.windows_draft
        }
    }

    fn windows_id(&self, cx: &App) -> String {
        if self.entry == Entry::Manual {
            typed(&self.app, cx)
        } else {
            self.selected.clone()
        }
    }

    fn form_focus(&self, window: &mut Window, cx: &mut App) {
        self.label.update(cx, |s, cx| s.focus(window, cx));
    }

    fn change(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.panel = panel;
        self.issue = None;
        cx.notify();
    }

    fn value(&self, cx: &App) -> NotificationRule {
        NotificationRule {
            id: self.original.as_ref().map_or_default(|r| r.id.clone()),
            app: if self.hook {
                hook_app(&typed(&self.hook_id, cx)).unwrap_or_else(|| HOOK_PREFIX.to_owned())
            } else {
                self.windows_id(cx)
            },
            label: typed(&self.label, cx),
            preset: self.draft().preset.clone(),
            filter: self.draft().value(cx),
            feedback: self.feedback,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.hook && self.entry == Entry::Choosing {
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
        if !self.hook && draft.is_hook() {
            return Err(Issue::Invalid(RuleProblem::Reserved));
        }
        let settings = current(cx);
        if settings.sources != self.book
            || (matches!(draft.feedback, Feedback::Pattern(_)) && !settings.enabled(draft.feedback))
        {
            return Err(Issue::Conflict);
        }
        if let Some(issue) = draft.problem(&settings.sources) {
            return Err(Issue::Invalid(issue));
        }
        if settings.rules.iter().any(|r| {
            r.id != draft.id && r.app.eq_ignore_ascii_case(&draft.app) && r.filter == draft.filter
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
            } else if !draft.filter.clauses.is_empty() {
                // Put a specific rule before any existing catch-all.
                settings.rules.insert(0, draft.clone());
            } else {
                // An exact app such as Chrome must precede an existing
                // all-browser fallback, even without a text filter.
                let before = settings
                    .rules
                    .iter()
                    .position(|rule| {
                        rule.filter.clauses.is_empty()
                            && settings
                                .sources
                                .matches_app(&rule.app, &draft.app, &draft.app)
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
        row.into_any_element()
    }

    fn start_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_values(window, cx);
        self.panel = Panel::Conditions;
        self.entry = Entry::Choosing;
        self.issue = None;
        self.query.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn modes(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let settings = current(cx);
        let view = cx.weak_entity();
        super::patterns::picker(
            "rule-pattern".into(),
            self.feedback,
            &settings,
            None,
            move |mode, cx| {
                let _ = view.update(cx, |form, cx| {
                    form.feedback = mode;
                    form.issue = None;
                    cx.notify();
                });
            },
        )
    }
    fn sources_row(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let switch =
            ButtonGroup::new("rule-channel")
                .outline()
                .children([false, true].into_iter().map(|hook| {
                    let id = if hook {
                        "channel-hook"
                    } else {
                        "channel-windows"
                    };
                    control_button(id)
                        .debug_selector(move || id.into())
                        .label(if hook {
                            SharedString::from("Hook")
                        } else {
                            tr!("alerts.system")
                        })
                        .selected(self.hook == hook)
                        .selected_segment(self.hook == hook, cx)
                        .on_click(cx.listener(move |form, _, window, cx| {
                            if hook != form.hook {
                                form.show(Panel::Conditions, window, cx);
                                form.hook = hook;
                                if form.entry == Entry::Choosing {
                                    form.entry = Entry::Selected;
                                }
                                if hook && typed(&form.hook_id, cx).is_empty() {
                                    form.hook_id.update(cx, |s, cx| s.focus(window, cx));
                                }
                            }
                        }))
                }));
        let picker = if self.hook {
            self.hook_status(cx)
        } else {
            self.source_field(cx)
        };
        h_flex()
            .w_full()
            .items_start()
            .gap_3()
            .child(switch)
            .child(div().flex_1().min_w_0().child(picker))
            .into_any_element()
    }

    fn identity(&self, cx: &Context<Self>) -> gpui::AnyElement {
        h_flex()
            .w_full()
            .gap_2()
            .child(div().text_body().child(tr!("alerts.name")))
            .child(
                div()
                    .debug_selector(|| "rule-name".into())
                    .flex_1()
                    .min_w_0()
                    .child(control_input(&self.label)),
            )
            .child(div().ml_2().text_body().child(tr!("alerts.pattern")))
            .child(self.modes(cx))
            .into_any_element()
    }

    fn show(&mut self, next: Panel, window: &mut Window, cx: &mut Context<Self>) {
        // Move focus before replacing the visible inputs. The draft stays in this entity.
        self.form_focus(window, cx);
        self.finish_values(window, cx);
        self.change(next, cx);
        match next {
            Panel::Sample => self.preview.focus(self.hook, window, cx),
            Panel::Hooks => self.refresh_registration(cx),
            Panel::SavePreset => self.preset_name.update(cx, |s, cx| s.focus(window, cx)),
            _ => {}
        }
    }

    fn sections(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let mut sections = vec![
            (
                Panel::Conditions,
                "rule-conditions",
                tr!("alerts.condition"),
            ),
            (Panel::Presets, "rule-presets", tr!("alerts.apply")),
            (Panel::Sample, "rule-sample", tr!("alerts.try")),
        ];
        if self.hook {
            sections.push((Panel::Hooks, "hook-help", tr!("alerts.hook_setup")));
        }
        let active = match self.panel {
            Panel::Values(_) => Panel::Conditions,
            Panel::SavePreset => Panel::Presets,
            other => other,
        };
        let index = sections
            .iter()
            .position(|s| s.0 == active)
            .unwrap_or_default();
        let tabs = sections
            .iter()
            .map(|(_, id, label)| {
                let id = *id;
                Tab::new()
                    .debug_selector(move || id.into())
                    .label(label.clone())
            })
            .collect::<Vec<_>>();
        let bar = TabBar::new("rule-pages")
            .underline()
            .w_full()
            .selected_index(index)
            .children(tabs)
            .on_click(cx.listener(move |form, index: &usize, window, cx| {
                if let Some((page, _, _)) = sections.get(*index) {
                    form.show(*page, window, cx);
                }
            }));
        if self.panel == Panel::Presets {
            return bar
                .suffix(
                    control_button("rule-store")
                        .debug_selector(|| "rule-store".into())
                        .ghost()
                        .label(tr!("alerts.store"))
                        .on_click(cx.listener(|form, _, window, cx| {
                            form.show(Panel::SavePreset, window, cx);
                        })),
                )
                .into_any_element();
        }
        bar.into_any_element()
    }

    fn workspace(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let body = v_flex().w_full().min_w_0().gap_3().min_h(rems(15.5));
        if !self.hook && self.entry == Entry::Choosing {
            return body.child(self.chooser(cx)).child(
                h_flex().child(
                    control_button("source-cancel")
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .label(tr!("alerts.collapse"))
                        .debug_selector(|| "source-cancel".into())
                        .on_click(cx.listener(|form, _, window, cx| {
                            form.entry = Entry::Selected;
                            form.show(Panel::Conditions, window, cx);
                        })),
                ),
            );
        }
        let panel = match self.panel {
            Panel::Conditions => self.conditions(window, cx),
            Panel::Values(index) => self.edit_values(index, cx),
            Panel::Presets => self.presets_panel(cx),
            Panel::SavePreset => self.store_panel(window, cx),
            Panel::Sample => self.test_panel(window, cx),
            Panel::Hooks => self.hook_help(cx),
        };
        body.child(self.sections(cx)).child(panel)
    }
}

impl Render for RuleForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        localize_placeholder(&self.hook_id, tr!("alerts.hook_id"), window, cx);
        localize_placeholder(&self.query, tr!("alerts.search"), window, cx);
        localize_placeholder(&self.app, tr!("alerts.app_hint"), window, cx);
        let name = if self.draft().preset.is_empty() {
            tr!("alerts.name_hint")
        } else {
            preset_title(&self.draft().preset)
        };
        localize_placeholder(&self.label, name, window, cx);
        let pal = theme::palette(cx);
        let preferences = current(cx);
        let info = if !preferences.selected(&self.value(cx))
            && (!self.hook || hook_app(&typed(&self.hook_id, cx)).is_some())
        {
            tr!("alerts.inactive")
        } else if !self.hook && !preferences.windows {
            tr!("alerts.system_off")
        } else {
            tr!("alerts.shared")
        };
        let mut body = v_flex()
            .w_full()
            .gap_3()
            .debug_selector(|| "notification-rule-editor".into())
            .child(self.sources_row(cx))
            .child(self.identity(cx))
            .child(self.workspace(window, cx));
        if let Some(issue) = self.issue {
            body = body.child(
                div()
                    .debug_selector(|| "rule-error".into())
                    .text_caption()
                    .text_color(pal.text_danger)
                    .child(issue.message()),
            );
        } else {
            body = body.child(hint(info, cx));
        }
        body
    }
}

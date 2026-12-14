//! Local, stateless condition checks. No agent or device participates and no
//! samples are persisted. Only this simulator accepts a simulated reviewer.
use super::Adapter;
use super::{
    App, Context, Entity, Fields, InputEvent, InputState, RuleForm, Window, hint, input, typed,
};
use super::{Panel, hook_app};
use crate::ui::components::{control_input, localize_placeholder};
use crate::ui::theme::{self, Typography as _};
use crate::ui::{components::control_button, theme::SelectableStyle as _};
use gpui::{
    AppContext as _, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px,
};
use gpui_kit::component::Selectable as _;
use gpui_kit::component::{
    h_flex,
    input::{Textarea, TextareaState},
    v_flex,
};
use serde_json::Value;

pub(super) struct Preview {
    pub(super) open: bool,
    title: Entity<InputState>,
    body: Entity<InputState>,
    id: Entity<InputState>,
    name: Entity<InputState>,
    json: Entity<TextareaState>,
}

impl Preview {
    pub(super) fn sample(&self, cx: &App) -> Option<Value> {
        if !self.open {
            return None;
        }
        let text = self.json.read(cx).value();
        serde_json::from_str(&text).ok()
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<RuleForm>) -> Self {
        let field = |cx: &mut Context<RuleForm>, window: &mut Window| {
            let e = input("", window, cx);
            cx.subscribe(&e, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            e
        };
        let json = cx.new(|cx| TextareaState::new(window, cx).rows(3));
        cx.subscribe(&json, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            open: false,
            title: field(cx, window),
            body: field(cx, window),
            id: field(cx, window),
            name: field(cx, window),
            json,
        }
    }
}

fn pair(
    a: &Entity<InputState>,
    b: &Entity<InputState>,
    ids: [&'static str; 2],
) -> gpui::AnyElement {
    h_flex()
        .gap_2()
        .w_full()
        .children([a, b].into_iter().zip(ids).map(|(field, id)| {
            div()
                .flex_1()
                .min_w_0()
                .debug_selector(move || id.into())
                .child(control_input(field))
        }))
        .into_any_element()
}

enum ResultLabel {
    Empty,
    Malformed,
    Invalid,
    Match,
    Miss,
}

impl RuleForm {
    pub(super) fn sample_button(&self, cx: &Context<Self>) -> gpui::AnyElement {
        control_button("rule-sample")
            .debug_selector(|| "rule-sample".into())
            .outline()
            .label(tr!("alerts.try"))
            .selected(self.preview.open)
            .selected_segment(self.preview.open, cx)
            .on_click(cx.listener(|form, _, window, cx| {
                form.preview.open = !form.preview.open;
                if !form.preview.open {
                    form.form_focus(window, cx);
                } else if form.hook {
                    form.preview.json.update(cx, |s, cx| s.focus(window, cx));
                } else {
                    form.preview.title.update(cx, |s, cx| s.focus(window, cx));
                }
                form.change(Panel::None, cx);
            }))
            .into_any_element()
    }

    fn sample_result(&self, cx: &App) -> ResultLabel {
        let preview = &self.preview;
        let filter = self.draft().value(cx);
        if (self.hook && self.profile.require_filter && filter.clauses.is_empty())
            || filter
                .clauses
                .iter()
                .any(|c| c.problem(self.hook).is_some())
        {
            return ResultLabel::Invalid;
        }
        let matches = if self.hook {
            let json = preview.json.read(cx).value();
            if json.trim().is_empty() {
                return ResultLabel::Empty;
            }
            let Ok(event) = serde_json::from_str::<Value>(&json) else {
                return ResultLabel::Malformed;
            };
            if hook_app(&typed(&self.hook_id, cx)).is_none() {
                return ResultLabel::Invalid;
            }
            let simulated = || event["$reviewer"].as_str();
            let Some(fields) = self.profile.fields(&event, &simulated) else {
                return ResultLabel::Malformed;
            };
            self.profile.matches(&filter, fields)
        } else {
            let title = typed(&preview.title, cx);
            let body = typed(&preview.body, cx);
            let id = typed(&preview.id, cx);
            let name = typed(&preview.name, cx);
            if title.is_empty() && body.is_empty() && name.is_empty() && id.is_empty() {
                return ResultLabel::Empty;
            }
            filter.matches(Fields::Windows {
                id: &id,
                name: &name,
                text: &format!("{title}\n{body}"),
            })
        };
        if matches {
            ResultLabel::Match
        } else {
            ResultLabel::Miss
        }
    }

    pub(super) fn test_panel(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let pal = theme::palette(cx);
        let (id, message, color) = match self.sample_result(cx) {
            ResultLabel::Empty => ("sample-empty", tr!("alerts.wait_sample"), pal.text_muted),
            ResultLabel::Malformed => (
                "sample-malformed",
                if self.profile.require_event {
                    tr!("alerts.bad_json", field = self.profile.event_field.clone())
                } else {
                    tr!("alerts.expect_json")
                },
                pal.text_danger,
            ),
            ResultLabel::Invalid => (
                "sample-invalid",
                tr!("alerts.invalid_filter"),
                pal.text_danger,
            ),
            ResultLabel::Match => ("sample-match", tr!("alerts.hit"), pal.text_primary),
            ResultLabel::Miss => ("sample-miss", tr!("alerts.miss"), pal.text_muted),
        };
        let fields = &self.preview;
        let mut panel = v_flex().w_full().gap_1().child(
            h_flex()
                .w_full()
                .gap_3()
                .child(
                    div()
                        .debug_selector(move || id.into())
                        .text_body()
                        .text_color(color)
                        .child(message),
                )
                .child(hint(tr!("alerts.dry"), cx)),
        );
        if self.hook {
            panel = panel
                .child(
                    div()
                        .debug_selector(|| "sample-json".into())
                        .w_full()
                        .child(Textarea::new(&fields.json).h(px(84.))),
                )
                .child(hint(
                    if self.profile.adapter == Adapter::Codex {
                        tr!("alerts.simulate_hook")
                    } else {
                        tr!(
                            "alerts.simulate_json",
                            field = self.profile.event_field.clone()
                        )
                    },
                    cx,
                ));
        } else {
            localize_placeholder(&fields.title, tr!("alerts.sample_title"), window, cx);
            localize_placeholder(&fields.body, tr!("alerts.sample_body"), window, cx);
            panel = panel.child(pair(
                &fields.title,
                &fields.body,
                ["sample-title", "sample-body"],
            ));
            if self
                .draft()
                .value(cx)
                .clauses
                .iter()
                .any(|c| matches!(c.field.as_str(), "app_name" | "app_id"))
            {
                localize_placeholder(&fields.name, tr!("alerts.field_name"), window, cx);
                localize_placeholder(&fields.id, tr!("alerts.field_id"), window, cx);
                panel = panel.child(pair(&fields.name, &fields.id, ["sample-name", "sample-id"]));
            }
        }
        panel.into_any_element()
    }
}

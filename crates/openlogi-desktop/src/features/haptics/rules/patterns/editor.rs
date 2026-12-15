//! A disposable draft. Only Save edits settings. Try sends just the effects,
//! through the same guarded playback path as a matched notification.
use super::super::editor::{input, typed};
use super::{
    App, AppState, DeviceKey, EffectId, NotificationRule, SavedPattern, SharedString, Window,
    commit, current, effect_label,
};
use crate::ui::components::{
    control_button, control_input, localize_placeholder, save_cancel_footer,
};
use crate::ui::theme::{self, Typography as _};
use gpui::{
    Anchor, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Task, div, px, rems,
};
use gpui_kit::component::{
    Disableable as _, IconName, WindowExt as _,
    button::ButtonVariants as _,
    h_flex,
    input::{InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use openlogi_core::config::notification_haptics::{DoubleGap, NextPulse, PulseSequence};
use openlogi_ipc::HapticPattern;
use std::time::Duration;

pub(super) enum Target {
    Library(Option<SavedPattern>),
    Template(super::Feedback),
    ForRule(Box<NotificationRule>),
}

pub(super) fn open(key: DeviceKey, target: Target, window: &mut Window, cx: &mut App) {
    let editing = matches!(&target, Target::Library(Some(_)));
    let editor = cx.new(|cx| PatternForm::new(key, target, window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        let draft = editor.clone();
        dialog
            .w(px(595.))
            .title(if editing {
                tr!("alerts.pattern_edit")
            } else {
                tr!("alerts.pattern_new")
            })
            .child(editor.clone())
            .footer(save_cancel_footer())
            .on_ok(move |_, _, cx| {
                draft.update(cx, |draft, cx| {
                    draft.error = draft.save(cx).err();
                    cx.notify();
                    draft.error.is_none()
                })
            })
    });
}

struct Step {
    effect: EffectId,
    // Always keep one input per step, including the first. Removing the
    // first step promotes its successor without carrying over a leading delay.
    gap: Entity<InputState>,
}

enum Effects {
    Reading,
    Ready(u32),
    Unavailable,
}

struct PatternForm {
    key: DeviceKey,
    target: Target,
    name: Entity<InputState>,
    steps: Vec<Step>,
    effects: Effects,
    error: Option<SharedString>,
    load: Option<Task<()>>,
    testing: bool,
    sent: bool,
    preview: Option<Task<()>>,
}

impl PatternForm {
    fn field(value: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let field = input(value, window, cx);
        cx.subscribe(&field, |form, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                form.changed(cx);
            }
        })
        .detach();
        field
    }

    fn new(key: DeviceKey, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let original = match &target {
            Target::Library(pattern) => pattern.as_ref(),
            Target::ForRule(_) | Target::Template(_) => None,
        };
        let name = Self::field(original.map_or("", |p| p.name.as_str()), window, cx);
        let steps = original
            .into_iter()
            .flat_map(|p| p.sequence.steps())
            .map(|(ms, effect)| Step {
                effect,
                gap: Self::field(&ms.to_string(), window, cx),
            })
            .collect();
        let mut form = Self {
            key,
            target,
            name,
            steps,
            effects: Effects::Reading,
            error: None,
            load: None,
            testing: false,
            sent: false,
            preview: None,
        };
        form.read(cx);
        form
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.sent = false;
        cx.notify();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.changed(cx);
        let Some(rx) = AppState::try_read(cx).and_then(|s| s.effect_mask(&self.key)) else {
            self.effects = Effects::Unavailable;
            return;
        };
        self.effects = Effects::Reading;
        self.load = Some(cx.spawn(async move |this, cx| {
            let mask = rx.await.ok().flatten().filter(|mask| *mask != 0);
            let _ = this.update(cx, |form, cx| {
                form.effects = mask.map_or(Effects::Unavailable, Effects::Ready);
                cx.notify();
            });
        }));
    }

    fn add(&mut self, mask: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.steps.len() >= PulseSequence::MAX_STEPS {
            return;
        }
        let effect = self
            .steps
            .last()
            .map(|s| s.effect)
            .filter(|id| id.supported(mask))
            .or_else(|| EffectId::preferred(mask));
        let Some(effect) = effect else {
            return;
        };
        let ms = current(cx).double_gap_ms;
        self.steps.push(Step {
            effect,
            gap: Self::field(&ms.to_string(), window, cx),
        });
        self.changed(cx);
    }

    fn sequence(&self, cx: &App) -> Result<PulseSequence, SharedString> {
        let Effects::Ready(mask) = self.effects else {
            return Err(tr!("alerts.pattern_unavailable"));
        };
        let Some((first, others)) = self.steps.split_first() else {
            return Err(tr!("alerts.pattern_unavailable"));
        };
        let mut then = Vec::with_capacity(others.len());
        for step in others {
            let after_ms = typed(&step.gap, cx)
                .parse::<u16>()
                .ok()
                .and_then(|ms| DoubleGap::try_new(ms).ok())
                .ok_or_else(|| tr!("alerts.gap_error"))?;
            then.push(NextPulse {
                after_ms,
                effect: step.effect,
            });
        }
        let sequence = PulseSequence {
            first: first.effect,
            then,
        };
        if !sequence.is_valid() {
            return Err(tr!("alerts.pattern_over", ms = PulseSequence::MAX_PAUSE_MS));
        }
        if !sequence.playable(mask) {
            return Err(tr!("alerts.pattern_incompatible"));
        }
        Ok(sequence)
    }

    fn save(&self, cx: &mut App) -> Result<(), SharedString> {
        let name = typed(&self.name, cx);
        if name.is_empty() {
            return Err(tr!("alerts.pattern_named"));
        }
        let sequence = self.sequence(cx)?;
        let latest = current(cx);
        let id = if let Target::Library(Some(old)) = &self.target {
            if latest.pattern(old.id) != Some(old) {
                return Err(tr!("alerts.conflict"));
            }
            old.id
        } else {
            AppState::try_read(cx)
                .and_then(AppState::next_notification_pattern_id)
                .ok_or_else(|| tr!("alerts.conflict"))?
        };
        if latest
            .patterns
            .iter()
            .any(|p| p.id != id && p.name.trim().to_lowercase() == name.to_lowercase())
        {
            return Err(tr!("alerts.pattern_unique"));
        }
        let saved = SavedPattern { id, name, sequence };
        match &self.target {
            Target::ForRule(rule) => AppState::apply(cx, |state| {
                state.create_pattern_for_notification(&self.key, rule, saved.clone())
            }),
            Target::Library(_) | Target::Template(_) => commit(cx, |settings| {
                if let Some(existing) = settings.patterns.iter_mut().find(|p| p.id == id) {
                    existing.clone_from(&saved);
                } else {
                    settings.patterns.push(saved.clone());
                }
            }),
        }
        if current(cx).pattern(id) != Some(&saved) {
            return Err(tr!("alerts.conflict"));
        }
        Ok(())
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        self.changed(cx);
        let sequence = match self.sequence(cx) {
            Ok(steps) => steps,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let Some(rx) = AppState::try_read(cx)
            .and_then(|s| s.preview_pattern(&self.key, HapticPattern::Custom(sequence.clone())))
        else {
            self.error = Some(tr!("alerts.pattern_cancel_test"));
            return;
        };
        self.testing = true;
        self.preview = Some(cx.spawn(async move |this, cx| {
            let ok = rx.await.unwrap_or(false);
            let _ = this.update(cx, |form, cx| {
                form.testing = false;
                if form.sequence(cx).as_ref() == Ok(&sequence) {
                    form.sent = ok;
                    if !ok {
                        form.error = Some(tr!("alerts.test_failed"));
                    }
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |form, cx| {
                form.sent = false;
                cx.notify();
            });
        }));
    }

    fn step(&self, index: usize, step: &Step, mask: u32, cx: &Context<Self>) -> gpui::AnyElement {
        let current = step.effect;
        let effect = effect_label(current);
        let label = if current.supported(mask) {
            effect
        } else {
            tr!("alerts.pattern_unsupported", effect = effect)
        };
        let view = cx.weak_entity();
        let picker = control_button(format!("pattern-effect-{index}"))
            .debug_selector(move || format!("pattern-effect-{index}"))
            .outline()
            .w_full()
            .accessibility_label(label.clone())
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(IconName::ChevronDown)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                menu = menu.max_h(px(290.)).scrollable(true);
                for effect in EffectId::available(mask) {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(effect_label(effect))
                            .checked(effect == current)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |form, cx| {
                                    if let Some(row) = form.steps.get_mut(index) {
                                        row.effect = effect;
                                        form.changed(cx);
                                    }
                                });
                            }),
                    );
                }
                menu
            });
        let wait = if index == 0 {
            div()
                .text_body()
                .child(tr!("alerts.pattern_now"))
                .into_any_element()
        } else {
            h_flex()
                .gap_1()
                .child(div().text_body().child(tr!("alerts.pattern_wait")))
                .child(
                    div()
                        .w(rems(4.25))
                        .debug_selector(move || format!("pattern-gap-{index}"))
                        .child(control_input(&step.gap)),
                )
                .child(div().text_body().child(tr!("alerts.pattern_ms")))
                .into_any_element()
        };
        h_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .w(rems(4.))
                    .text_body()
                    .child(tr!("alerts.pattern_step", index = index + 1)),
            )
            .child(div().w(rems(10.)).child(wait))
            .child(div().flex_1().min_w_0().child(picker))
            .child(
                control_button(format!("pattern-remove-{index}"))
                    .debug_selector(move || format!("pattern-remove-{index}"))
                    .ghost()
                    .icon(IconName::Close)
                    .accessibility_label(tr!("alerts.pattern_delete_step"))
                    .tooltip(tr!("alerts.pattern_delete_step"))
                    .disabled(self.steps.len() == 1)
                    .on_click(cx.listener(move |form, _, _, cx| {
                        if form.steps.len() > 1 && index < form.steps.len() {
                            form.steps.remove(index);
                            form.changed(cx);
                        }
                    })),
            )
            .into_any_element()
    }

    fn actions(&self, mask: u32, cx: &Context<Self>) -> gpui::Div {
        let pal = theme::palette(cx);
        let caption = |text| div().text_caption().text_color(pal.text_muted).child(text);
        let sequence = self.sequence(cx);
        let invalid = sequence.is_err();
        let totals = match sequence {
            Ok(sequence) => {
                let ms: u32 = sequence.steps().map(|(ms, _)| u32::from(ms)).sum();
                caption(tr!(
                    "alerts.pattern_totals",
                    steps = self.steps.len(),
                    ms = ms
                ))
            }
            Err(issue) => div()
                .text_caption()
                .text_color(pal.text_danger)
                .child(issue),
        };
        h_flex()
            .w_full()
            .gap_3()
            .child(
                control_button("pattern-add")
                    .debug_selector(|| "pattern-add".into())
                    .outline()
                    .icon(IconName::Plus)
                    .label(tr!("alerts.pattern_add"))
                    .disabled(self.steps.len() >= PulseSequence::MAX_STEPS)
                    .on_click(cx.listener(move |form, _, window, cx| {
                        form.add(mask, window, cx);
                    })),
            )
            .child(div().flex_1().min_w_0().child(totals))
            .child(
                control_button("pattern-preview")
                    .debug_selector(|| "pattern-preview".into())
                    .outline()
                    .w(rems(5.75))
                    .disabled(self.testing || invalid)
                    .label(if self.testing {
                        tr!("alerts.pattern_progress")
                    } else if self.sent {
                        tr!("alerts.tested")
                    } else {
                        tr!("alerts.pattern_try")
                    })
                    .on_click(cx.listener(|form, _, _, cx| form.test(cx))),
            )
    }
}

impl Render for PatternForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        localize_placeholder(&self.name, tr!("alerts.pattern_placeholder"), window, cx);
        let pal = theme::palette(cx);
        let caption = |text| div().text_caption().text_color(pal.text_muted).child(text);
        let mut body = v_flex()
            .debug_selector(|| "pattern-editor".into())
            .w_full()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .child(div().text_body().child(tr!("alerts.pattern_name")))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(|| "pattern-name".into())
                            .child(control_input(&self.name)),
                    ),
            )
            .child(caption(tr!(
                "alerts.pattern_limit",
                steps = PulseSequence::MAX_STEPS,
                ms = PulseSequence::MAX_PAUSE_MS
            )));
        if let Target::ForRule(rule) = &self.target {
            let title = super::super::rule_label(rule, &current(cx).sources);
            body = body.child(
                div()
                    .debug_selector(|| "pattern-rule-hint".into())
                    .child(caption(tr!("alerts.pattern_attach", rule = title))),
            );
        }
        match self.effects {
            Effects::Reading => body = body.child(caption(tr!("alerts.pattern_load"))),
            Effects::Unavailable => {
                body = body.child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .child(caption(tr!("alerts.pattern_unavailable")))
                        .child(
                            control_button("pattern-retry")
                                .debug_selector(|| "pattern-retry".into())
                                .label(tr!("alerts.pattern_retry"))
                                .outline()
                                .on_click(cx.listener(|form, _, _, cx| form.read(cx))),
                        ),
                );
            }
            Effects::Ready(mask) => {
                if self.steps.is_empty() {
                    let count = match self.target {
                        Target::Template(mode) => HapticPattern::resolve(&current(cx), mode)
                            .map_or(1, |pattern| pattern.count()),
                        _ => 1,
                    };
                    for _ in 0..count {
                        self.add(mask, window, cx);
                    }
                }
                body = body.children(
                    self.steps
                        .iter()
                        .enumerate()
                        .map(|(i, step)| self.step(i, step, mask, cx)),
                );
                body = body.child(self.actions(mask, cx));
            }
        }
        if let Some(error) = &self.error
            && self.sequence(cx).as_ref().err() != Some(error)
        {
            body = body.child(
                div()
                    .debug_selector(|| "pattern-error".into())
                    .text_caption()
                    .text_color(pal.text_danger)
                    .child(error.clone()),
            );
        }
        body
    }
}

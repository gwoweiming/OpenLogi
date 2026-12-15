//! Shared sender settings. Rules refer to a stable source ID, never a UI row.
use super::{
    App, Channel, HookSource, Rules, SharedString, Window, app_name, commit, control_button,
    current,
    editor::{input, typed},
    form_row,
};
use crate::ui::{
    components::{Toggle, control_input, localize_placeholder, save_cancel_footer},
    theme::{self, SelectableStyle as _, Typography as _},
};
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, div, px, rems,
};
use gpui_kit::component::{
    Disableable as _, Selectable as _, WindowExt as _,
    button::{ButtonGroup, ButtonVariants as _},
    h_flex,
    input::InputState,
    v_flex,
};
use openlogi_core::config::notification_haptics::{HOOK_PREFIX, SourceBook, hook_app, terms};

pub(in crate::features::haptics) fn add_button() -> super::Button {
    control_button("add-hook-source")
        .debug_selector(|| "add-hook-source".into())
        .outline()
        .icon(gpui_kit::component::IconName::Plus)
        .label(tr!("alerts.add_sender"))
        .on_click(|_, window, cx| open(None, window, cx))
}

pub(super) fn rows<'a>(
    settings: &'a Rules,
    cx: &'a App,
) -> impl Iterator<Item = gpui::AnyElement> + 'a {
    settings
        .hook_ids()
        .into_iter()
        .map(|id| item(id, settings, cx))
}

fn channel_name(mode: Channel) -> SharedString {
    match mode {
        Channel::Hooks => "Hook".into(),
        Channel::Windows => "Windows".into(),
        Channel::Off => tr!("alerts.off"),
    }
}

fn select(id: &str, channel: Channel, cx: &mut App) {
    commit(cx, |s| {
        let mut source = s.sources.profile(id).clone();
        if channel == Channel::Windows && source.windows_app.is_empty() {
            return;
        }
        source.channel = channel;
        s.sources.hooks.insert(id.to_owned(), source);
    });
}

fn unused(settings: &Rules, id: &str) -> bool {
    !SourceBook::bundled().hooks.contains_key(id)
        && !settings
            .rules
            .iter()
            .any(|r| r.app.strip_prefix(HOOK_PREFIX) == Some(id))
}

fn confirm_remove(id: &str, window: &mut Window, cx: &mut App) {
    use gpui_kit::component::{button::ButtonVariant, dialog::DialogButtonProps};
    let id = id.to_owned();
    let original = current(cx).sources.hooks.get(&id).cloned();
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let key = id.clone();
        let profile = original.clone();
        dialog
            .title(tr!("alerts.delete_title", name = id.clone()))
            .description(tr!("alerts.remove_source"))
            .button_props(
                DialogButtonProps::default()
                    .ok_text(tr!("alerts.delete"))
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok(move |_, _, cx| {
                commit(cx, |s| {
                    if unused(s, &key) && s.sources.hooks.get(&key) == profile.as_ref() {
                        s.sources.hooks.remove(&key);
                    }
                });
                true
            })
    });
}

fn item(id: &str, settings: &Rules, cx: &App) -> gpui::AnyElement {
    let book = &settings.sources;
    let source = book.profile(id);
    let title = app_name(&format!("{HOOK_PREFIX}{id}"), book);
    let paired = !source.windows_app.is_empty();
    let note = if paired {
        let linked = app_name(&source.windows_app, book);
        if title.eq_ignore_ascii_case(id) {
            linked.to_string()
        } else {
            format!("{id} · {linked}")
        }
    } else if source.label.is_empty() {
        tr!("alerts.unpaired").to_string()
    } else {
        id.to_owned()
    };
    let choices = ButtonGroup::new(format!("route-{id}")).outline().children(
        [Channel::Hooks, Channel::Windows, Channel::Off]
            .into_iter()
            .map(|mode| {
                let selected = mode == source.channel;
                let key = id.to_owned();
                let debug = format!("route-{id}-{mode:?}");
                let disabled = mode == Channel::Windows && !paired;
                control_button(debug.clone())
                    .debug_selector(move || debug.clone())
                    .selected(selected)
                    .selected_segment(selected, cx)
                    .disabled(disabled)
                    .tooltip(if disabled {
                        tr!("alerts.pair_first")
                    } else {
                        channel_name(mode)
                    })
                    .label(channel_name(mode))
                    .on_click(move |_, _, cx| select(&key, mode, cx))
            }),
    );
    let key = id.to_owned();
    let debug = format!("edit-hook-{id}");
    let remove = unused(settings, id).then(|| {
        let key = id.to_owned();
        let selector = format!("delete-hook-{id}");
        control_button(selector.clone())
            .debug_selector(move || selector.clone())
            .ghost()
            .label(tr!("alerts.delete"))
            .on_click(move |_, window, cx| confirm_remove(&key, window, cx))
    });
    h_flex()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .w_full()
        .child(
            v_flex()
                .gap_1()
                .flex_basis(rems(10.))
                .flex_grow(1.)
                .min_w_0()
                .child(div().text_body().truncate().child(title))
                .child(
                    div()
                        .text_caption()
                        .text_color(theme::palette(cx).text_muted)
                        .truncate()
                        .child(note),
                ),
        )
        .child(choices)
        .child(
            control_button(debug.clone())
                .debug_selector(move || debug.clone())
                .outline()
                .label(tr!("alerts.source_setup"))
                .on_click(move |_, window, cx| open(Some(&key), window, cx)),
        )
        .children(remove)
        .into_any_element()
}

fn open(id: Option<&str>, window: &mut Window, cx: &mut App) {
    let editor = cx.new(|cx| SourceForm::new(id, window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        let form = editor.clone();
        dialog
            .w(px(600.))
            .title(tr!("alerts.source_setup"))
            .child(editor.clone())
            .footer(save_cancel_footer())
            .on_ok(move |_, _, cx| {
                form.update(cx, |form, cx| {
                    form.error = form.save(cx).err();
                    cx.notify();
                    form.error.is_none()
                })
            })
    });
}

struct SourceForm {
    original: Option<(String, HookSource)>,
    id: Entity<InputState>,
    label: Entity<InputState>,
    windows_app: Entity<InputState>,
    event: Entity<InputState>,
    fields: Entity<InputState>,
    require_event: bool,
    require_filter: bool,
    error: Option<SharedString>,
}

impl SourceForm {
    fn new(id: Option<&str>, window: &mut Window, cx: &mut App) -> Self {
        let settings = current(cx);
        let source = settings.sources.profile(id.unwrap_or_default());
        Self {
            original: id.map(|id| (id.to_owned(), source.clone())),
            id: input(id.unwrap_or_default(), window, cx),
            label: input(&source.label, window, cx),
            windows_app: input(&source.windows_app, window, cx),
            event: input(&source.event_field, window, cx),
            fields: input(&source.fields.join(", "), window, cx),
            require_event: source.require_event,
            require_filter: source.require_filter,
            error: None,
        }
    }

    fn save(&self, cx: &mut App) -> Result<(), SharedString> {
        let current = current(cx);
        let key = hook_app(&typed(&self.id, cx)).ok_or_else(|| tr!("alerts.bad_source"))?;
        let id = key.trim_start_matches(HOOK_PREFIX);
        if let Some((old, previous)) = &self.original {
            if old != id || current.sources.profile(id) != previous {
                return Err(tr!("alerts.conflict"));
            }
        } else if current.hook_ids().contains(id) {
            return Err(tr!("alerts.used_id"));
        }
        let mut data = current.sources.profile(id).clone();
        data.label = typed(&self.label, cx);
        data.windows_app = typed(&self.windows_app, cx);
        data.event_field = typed(&self.event, cx);
        data.fields = terms(&typed(&self.fields, cx)).map(str::to_owned).collect();
        data.require_filter = self.require_filter;
        data.require_event = self.require_event;
        if !current.sources.valid_profile(id, &data) {
            return Err(tr!("alerts.invalid_source"));
        }
        if data.windows_app.is_empty() && data.channel == Channel::Windows {
            data.channel = Channel::Hooks;
        }
        commit(cx, |settings| {
            settings.sources.hooks.insert(id.to_owned(), data.clone());
        });
        if super::current(cx).sources.hooks.get(id) == Some(&data) {
            Ok(())
        } else {
            Err(tr!("alerts.conflict"))
        }
    }
}

impl Render for SourceForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        localize_placeholder(&self.id, tr!("alerts.hook_id"), window, cx);
        localize_placeholder(&self.label, tr!("alerts.sender_label"), window, cx);
        localize_placeholder(&self.windows_app, tr!("alerts.link_hint"), window, cx);
        localize_placeholder(&self.event, tr!("alerts.event_hint"), window, cx);
        localize_placeholder(&self.fields, tr!("alerts.path_hint"), window, cx);
        let id = if let Some((id, _)) = &self.original {
            div().text_body().child(id.clone()).into_any_element()
        } else {
            control_input(&self.id).into_any_element()
        };
        let pal = theme::palette(cx);
        let mut body = v_flex()
            .w_full()
            .gap_3()
            .child(form_row(tr!("alerts.source_id"), "sender-id", id))
            .child(form_row(
                tr!("alerts.display_name"),
                "sender-label",
                control_input(&self.label),
            ))
            .child(form_row(
                tr!("alerts.event_key"),
                "sender-event",
                control_input(&self.event),
            ))
            .child(form_row(
                tr!("alerts.fields"),
                "sender-fields",
                control_input(&self.fields),
            ))
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("alerts.fields_hint")),
            )
            .child(form_row(
                tr!("alerts.link"),
                "sender-windows",
                control_input(&self.windows_app),
            ))
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("alerts.link_help")),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(
                        Toggle::new("sender-require-event")
                            .label(tr!("alerts.require_event"))
                            .selected(self.require_event)
                            .on_change(cx.listener(|form, checked, _, cx| {
                                form.require_event = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Toggle::new("sender-require-filter")
                            .label(tr!("alerts.require_filter"))
                            .selected(self.require_filter)
                            .on_change(cx.listener(|form, checked, _, cx| {
                                form.require_filter = *checked;
                                cx.notify();
                            })),
                    ),
            );
        if let Some(message) = self.error.clone() {
            body = body.child(
                div()
                    .text_caption()
                    .text_color(pal.text_danger)
                    .debug_selector(|| "sender-error".into())
                    .child(message),
            );
        }
        body
    }
}

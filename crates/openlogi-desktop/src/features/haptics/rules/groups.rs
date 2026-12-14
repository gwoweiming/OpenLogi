//! Windows application groups are editable identity lists. Only metadata
//! participates here, before any message text is requested.
use super::{
    App, Rules, SharedString, Window, app_name, commit, control_button, current,
    editor::{input, typed},
    form_row,
};
use crate::ui::{
    components::{control_input, localize_placeholder, save_cancel_footer},
    theme::{self, Typography as _},
};
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, div, px,
};
use gpui_kit::component::{
    Disableable as _, IconName, WindowExt as _,
    button::{ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex,
    input::{InputState, Textarea, TextareaState},
    v_flex,
};
use openlogi_core::config::notification_haptics::{AppGroup, source_id};

fn in_use(settings: &Rules, id: &str) -> bool {
    settings
        .rules
        .iter()
        .any(|r| r.app.eq_ignore_ascii_case(id))
        || settings
            .sources
            .hooks
            .values()
            .any(|s| s.windows_app.eq_ignore_ascii_case(id))
}

fn remove(group: &AppGroup, window: &mut Window, cx: &mut App) {
    let original = group.clone();
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let target = original.clone();
        dialog
            .title(tr!(
                "alerts.delete_title",
                name = app_name(&target.id, &current(cx).sources)
            ))
            .description(tr!("alerts.delete_group_hint"))
            .button_props(
                DialogButtonProps::default()
                    .ok_variant(ButtonVariant::Danger)
                    .ok_text(tr!("alerts.delete"))
                    .cancel_text(tr!("common.cancel"))
                    .show_cancel(true),
            )
            .on_ok(move |_, _, cx| {
                commit(cx, |s| {
                    if !in_use(s, &target.id) {
                        s.sources.groups.retain(|g| g != &target);
                    }
                });
                true
            })
    });
}

pub(super) fn list(settings: &Rules, cx: &App) -> gpui::Div {
    let pal = theme::palette(cx);
    v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("alerts.groups_hint")),
                )
                .child(
                    control_button("add-windows-group")
                        .debug_selector(|| "add-windows-group".into())
                        .outline()
                        .icon(IconName::Plus)
                        .label(tr!("alerts.add_group"))
                        .on_click(|_, window, cx| open(None, window, cx)),
                ),
        )
        .children(settings.sources.groups.iter().map(|g| {
            let name = app_name(&g.id, &settings.sources);
            let edit = g.clone();
            let target = g.clone();
            let used = in_use(settings, &g.id);
            let edit_id = format!("edit-group-{}", g.id);
            let delete_id = format!("delete-group-{}", g.id);
            h_flex()
                .w_full()
                .gap_2()
                .child(div().flex_1().min_w_0().truncate().text_body().child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(g.id.clone()),
                )
                .child(
                    control_button(edit_id.clone())
                        .debug_selector(move || edit_id.clone())
                        .outline()
                        .label(tr!("alerts.edit"))
                        .on_click(move |_, window, cx| open(Some(&edit), window, cx)),
                )
                .child(
                    control_button(delete_id.clone())
                        .debug_selector(move || delete_id.clone())
                        .ghost()
                        .label(tr!("alerts.delete"))
                        .disabled(used)
                        .tooltip(if used {
                            tr!("alerts.group_in_use")
                        } else {
                            tr!("alerts.delete")
                        })
                        .on_click(move |_, window, cx| remove(&target, window, cx)),
                )
        }))
}

fn open(original: Option<&AppGroup>, window: &mut Window, cx: &mut App) {
    let title = if original.is_some() {
        tr!("alerts.edit_group")
    } else {
        tr!("alerts.add_group")
    };
    let editor = cx.new(|cx| GroupForm::new(original, window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        let form = editor.clone();
        dialog
            .w(px(612.))
            .title(title.clone())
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

struct GroupForm {
    original: Option<AppGroup>,
    id: Entity<InputState>,
    label: Entity<InputState>,
    aliases: Entity<TextareaState>,
    prefixes: Entity<TextareaState>,
    suffixes: Entity<TextareaState>,
    error: Option<SharedString>,
}

fn lines(values: &[String], window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
    cx.new(|cx| {
        let mut state = TextareaState::new(window, cx).rows(3);
        state.set_value(values.join("\n"), window, cx);
        state
    })
}

fn values(area: &Entity<TextareaState>, cx: &App) -> Vec<String> {
    area.read(cx)
        .value()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

impl GroupForm {
    fn new(original: Option<&AppGroup>, window: &mut Window, cx: &mut App) -> Self {
        let data = original.cloned().unwrap_or_default();
        Self {
            original: original.cloned(),
            id: input(&data.id, window, cx),
            label: input(&data.label, window, cx),
            aliases: lines(&data.aliases, window, cx),
            prefixes: lines(&data.id_prefixes, window, cx),
            suffixes: lines(&data.id_suffixes, window, cx),
            error: None,
        }
    }

    fn save(&self, cx: &mut App) -> Result<(), SharedString> {
        let settings = current(cx);
        let mut group = self.original.clone().unwrap_or_default();
        if let Some(original) = &self.original {
            if !settings.sources.groups.contains(original) {
                return Err(tr!("alerts.conflict"));
            }
        } else {
            let text = typed(&self.id, cx);
            let id = source_id(text.strip_prefix('@').unwrap_or(&text))
                .ok_or_else(|| tr!("alerts.bad_source"))?;
            group.id = format!("@{id}");
            if settings
                .sources
                .groups
                .iter()
                .any(|g| g.id.eq_ignore_ascii_case(&group.id))
                || in_use(&settings, &group.id)
            {
                return Err(tr!("alerts.used_id"));
            }
        }
        group.label = typed(&self.label, cx);
        group.aliases = values(&self.aliases, cx);
        group.id_prefixes = values(&self.prefixes, cx);
        group.id_suffixes = values(&self.suffixes, cx);
        if group.aliases.is_empty() && group.id_prefixes.is_empty() && group.id_suffixes.is_empty()
        {
            return Err(tr!("alerts.empty_group"));
        }
        let mut book = settings.sources;
        if let Some(target) = book.groups.iter_mut().find(|g| g.id == group.id) {
            target.clone_from(&group);
        } else {
            book.groups.push(group.clone());
        }
        if book
            .hooks
            .iter()
            .any(|(id, profile)| !book.valid_profile(id, profile))
        {
            return Err(tr!("alerts.group_overlap"));
        }
        commit(cx, |s| s.sources.groups = book.groups);
        if !current(cx).sources.groups.contains(&group) {
            return Err(tr!("alerts.conflict"));
        }
        Ok(())
    }
}

impl Render for GroupForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        localize_placeholder(&self.id, tr!("alerts.group_id_hint"), window, cx);
        let id = if let Some(existing) = &self.original {
            let name = app_name(&existing.id, &current(cx).sources);
            localize_placeholder(&self.label, name, window, cx);
            div()
                .text_body()
                .child(existing.id.clone())
                .into_any_element()
        } else {
            localize_placeholder(&self.label, tr!("alerts.name_hint"), window, cx);
            control_input(&self.id).into_any_element()
        };
        let pal = theme::palette(cx);
        let mut body = v_flex()
            .w_full()
            .gap_2()
            .child(form_row(tr!("alerts.group_id"), "group-id", id))
            .child(form_row(
                tr!("alerts.display_name"),
                "group-name",
                control_input(&self.label),
            ))
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("alerts.group_filters")),
            )
            .child(form_row(
                tr!("alerts.group_aliases"),
                "group-aliases",
                Textarea::new(&self.aliases).h(px(104.)),
            ))
            .child(form_row(
                tr!("alerts.group_prefix"),
                "group-prefix",
                Textarea::new(&self.prefixes).h(px(68.)),
            ))
            .child(form_row(
                tr!("alerts.group_suffix"),
                "group-suffix",
                Textarea::new(&self.suffixes).h(px(68.)),
            ));
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .debug_selector(|| "group-error".into())
                    .text_caption()
                    .text_color(pal.text_danger)
                    .child(error.clone()),
            );
        }
        body
    }
}

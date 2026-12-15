//! Show the event boundaries set by Codex without changing its trust policy.
//! Only this app's event and matcher names leave the background task.
use super::{
    Adapter, Context, HOOK_PREFIX, Operator, Panel, RuleForm, Window, current, hint, hook_app,
    typed,
};
use crate::ui::components::{control_button, control_input};
use crate::ui::theme::{self, Typography as _};
use gpui::{
    ClipboardItem, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div,
};
use gpui_kit::component::{
    button::ButtonVariants as _,
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use openlogi_core::config::notification_haptics::{CODEX_HOOK, terms};
use serde_json::Value;
use std::io::Read as _;

fn events(key: &str) -> Vec<String> {
    let root = std::env::var_os("CODEX_HOME")
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            openlogi_core::paths::home_dir()
                .ok()
                .map(|p| p.join(".codex"))
        });
    let Some(file) = root.and_then(|p| std::fs::File::open(p.join("hooks.json")).ok()) else {
        return Vec::new();
    };
    let Ok(doc) = serde_json::from_reader(file.take(512 * 1024)) else {
        return Vec::new();
    };
    handlers(&doc, key)
}

fn is_ours(handler: &Value, key: &str) -> bool {
    if handler["type"] != "command" {
        return false;
    }
    let Some(cmd) = handler["command"].as_str() else {
        return false;
    };
    let cmd = cmd.trim().replace('\\', "/").to_ascii_lowercase();
    let Some(id) = key.strip_prefix(HOOK_PREFIX) else {
        return false;
    };
    let generic = format!(" api haptic --hook {id}");
    let suffix = cmd.strip_suffix(generic.as_str()).or_else(|| {
        if key == CODEX_HOOK {
            cmd.strip_suffix(" api haptic --codex-hook")
        } else {
            None
        }
    });
    let Some(program) = suffix else {
        return false;
    };
    matches!(
        program.trim().trim_matches('"').rsplit('/').next(),
        Some("openlogi.exe" | "openlogi")
    )
}

fn handlers(doc: &Value, key: &str) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(events) = doc["hooks"].as_object() {
        for (name, groups) in events {
            for group in groups.as_array().into_iter().flatten() {
                if group["hooks"]
                    .as_array()
                    .is_none_or(|hooks| !hooks.iter().any(|h| is_ours(h, key)))
                {
                    continue;
                }
                let matcher = group["matcher"].as_str().unwrap_or_default().trim();
                found.push(if matcher.is_empty() {
                    name.clone()
                } else {
                    format!("{name} · {matcher}")
                });
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

fn program_path() -> String {
    let program = std::env::current_exe()
        .ok()
        .and_then(|p| {
            // The installed GUI is itself OpenLogi.exe on case-insensitive
            // Windows filesystems. Only a development build has a sibling CLI.
            let installed = p.parent()?.join("bin").join("openlogi.exe");
            if installed.is_file() {
                return Some(installed);
            }
            let sibling = p.with_file_name("openlogi.exe");
            (p.file_name()?
                .to_str()?
                .eq_ignore_ascii_case("openlogi-desktop.exe")
                && sibling.is_file())
            .then_some(sibling)
        })
        .map_or_else(
            || "openlogi".to_owned(),
            |p| p.to_string_lossy().replace('\\', "/"),
        );
    if program.contains(' ') {
        format!("\"{program}\"")
    } else {
        program
    }
}

impl RuleForm {
    pub(super) fn refresh_registration(&mut self, cx: &mut Context<Self>) {
        self.registrations.clear();
        if self.profile.adapter != Adapter::Codex {
            return;
        }
        let Some(key) = hook_app(&typed(&self.hook_id, cx)) else {
            return;
        };
        cx.spawn(async move |form, cx| {
            let source = key.clone();
            let items = cx
                .background_executor()
                .spawn(async move { events(&source) })
                .await;
            let _ = form.update(cx, |form, cx| {
                if hook_app(&typed(&form.hook_id, cx)).as_ref() == Some(&key)
                    && form.panel == Panel::Hooks
                {
                    form.registrations = items;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn hook_status(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let view = cx.weak_entity();
        let selected = typed(&self.hook_id, cx);
        h_flex()
            .w_full()
            .gap_2()
            .child(div().text_body().child(tr!("alerts.source_id")))
            .child(
                div()
                    .debug_selector(|| "hook-source".into())
                    .min_w_0()
                    .flex_1()
                    .child(control_input(&self.hook_id)),
            )
            .child(
                control_button("hook-sources")
                    .debug_selector(|| "hook-sources".into())
                    .outline()
                    .label(tr!("alerts.source_list"))
                    .tooltip(tr!("alerts.source_hint"))
                    .child(gpui_kit::component::IconName::ChevronDown)
                    .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |mut menu, _, cx| {
                        let settings = current(cx);
                        menu = menu.max_h(gpui::px(285.)).scrollable(true);
                        for name in settings.hook_ids() {
                            let label = &settings.sources.profile(name).label;
                            let title = if label.is_empty() || label.eq_ignore_ascii_case(name) {
                                name.to_owned()
                            } else {
                                format!("{label} · {name}")
                            };
                            let id = name.to_owned();
                            let form = view.clone();
                            menu = menu.item(
                                PopupMenuItem::new(title)
                                    .checked(name.eq_ignore_ascii_case(&selected))
                                    .on_click(move |_, window, cx| {
                                        let form = form.clone();
                                        let selected = id.clone();
                                        window.defer(cx, move |window, cx| {
                                            let _ = form.update(cx, |form, cx| {
                                                form.show(Panel::Conditions, window, cx);
                                                form.change_source(&selected);
                                                form.hook_id.update(cx, |s, cx| {
                                                    s.set_value(selected, window, cx);
                                                });
                                            });
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .into_any_element()
    }

    fn command_row(id: &'static str, desc: gpui::SharedString, flags: &str) -> gpui::AnyElement {
        let cmd = format!("{} api haptic {flags}", program_path());
        h_flex()
            .w_full()
            .gap_2()
            .child(div().text_body().child(desc))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_caption()
                    .child(format!("openlogi api haptic {flags}")),
            )
            .child(
                control_button(id)
                    .debug_selector(move || id.into())
                    .outline()
                    .label(tr!("alerts.command"))
                    .tooltip(cmd.clone())
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(cmd.clone()));
                    }),
            )
            .into_any_element()
    }

    fn generic_help(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let Some(key) = hook_app(&typed(&self.hook_id, cx)) else {
            return hint(tr!("alerts.bad_source"), cx);
        };
        let Some(source) = key.strip_prefix(HOOK_PREFIX) else {
            return hint(tr!("alerts.bad_source"), cx);
        };
        let filter = self.draft().value(cx);
        let event = filter
            .clauses
            .iter()
            .find(|c| c.field == self.profile.event_field && c.op == Operator::Equals)
            .and_then(|c| terms(&c.value).next())
            .filter(|name| hook_app(name).is_some())
            .unwrap_or("completed");
        v_flex()
            .w_full()
            .gap_1()
            .px_2()
            .py_1()
            .border_1()
            .border_color(theme::palette(cx).border)
            .rounded_md()
            .child(hint(tr!("alerts.forward"), cx))
            .child(Self::command_row(
                "copy-hook-json",
                tr!("alerts.stdin"),
                &format!("--hook {source}"),
            ))
            .child(Self::command_row(
                "copy-hook-event",
                tr!("alerts.event_example"),
                &format!("--hook {source} --event {event}"),
            ))
            .child(hint(
                tr!("alerts.dry_help", field = self.profile.event_field.clone()),
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn hook_help(&self, cx: &Context<Self>) -> gpui::AnyElement {
        if self.profile.adapter != Adapter::Codex {
            return self.generic_help(cx);
        }
        let Some(key) = hook_app(&typed(&self.hook_id, cx)) else {
            return hint(tr!("alerts.bad_source"), cx);
        };
        let Some(id) = key.strip_prefix(HOOK_PREFIX) else {
            return hint(tr!("alerts.bad_source"), cx);
        };
        let flags = if key == CODEX_HOOK {
            "--codex-hook".to_owned()
        } else {
            format!("--hook {id}")
        };
        let count = self.registrations.len();
        let pal = theme::palette(cx);
        v_flex()
            .w_full()
            .gap_1()
            .px_2()
            .py_1()
            .border_1()
            .border_color(pal.border)
            .rounded_md()
            .child(hint(
                if count == 0 {
                    tr!("alerts.no_hooks")
                } else {
                    tr!("alerts.hook_count", count = count)
                },
                cx,
            ))
            .children(
                self.registrations
                    .iter()
                    .map(|entry| div().text_body().child(entry.clone())),
            )
            .child(hint(tr!("alerts.hook_help"), cx))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        control_button("hook-command")
                            .outline()
                            .label(tr!("alerts.command"))
                            .on_click(move |_, _: &mut Window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(format!(
                                    "{} api haptic {flags}",
                                    program_path()
                                )));
                            }),
                    )
                    .child(
                        control_button("hook-reference")
                            .ghost()
                            .label(tr!("alerts.reference"))
                            .on_click(|_, _, cx| {
                                cx.open_url("https://developers.openai.com/codex/hooks/");
                            }),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_hook_help_only_shows_our_registered_event_and_tool_matcher() {
        let doc = serde_json::json!({"hooks":{
            "ExampleEvent":[{"matcher":"^sample$","hooks":[{"type":"command","command":"\"C:\\Program Files\\OpenLogi\\openlogi.exe\" api haptic --codex-hook"}]}],
            "Stop":[{"hooks":[{"type":"command","command":"other-openlogi.exe api haptic --codex-hook"}]}],
            "Unrelated":[{"hooks":[{"type":"command","command":"example"}]}]
        }});
        assert_eq!(handlers(&doc, CODEX_HOOK), ["ExampleEvent · ^sample$"]);
    }
}

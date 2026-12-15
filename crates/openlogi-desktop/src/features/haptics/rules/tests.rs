use super::{
    AppState, Feedback, NotificationRule, add_button, add_group, add_source, application_groups,
    current, rule_item, sources,
};
use crate::services::{assets::AssetResolver, i18n::LOCALE_LOCK};
use crate::state::{Sources, StateEvent};
use gpui::{
    AppContext as _, Context, IntoElement, Render, Subscription, TestAppContext, VisualTestContext,
    Window, px, size,
};
use gpui::{ParentElement as _, Styled as _};
use gpui_kit::component::{Root, v_flex};
use openlogi_core::config::Config;
use openlogi_core::config::notification_haptics::{CODEX_HOOK, Clause, Operator, WECOM, presets};

struct Harness {
    groups_visible: bool,
    _watch: Subscription,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = current(cx);
        let active = &settings.rules;
        v_flex()
            .w_full()
            .gap_2()
            .child(add_button())
            .children(
                active
                    .iter()
                    .enumerate()
                    .map(|(i, r)| rule_item(r, i, &settings, cx)),
            )
            .child(if self.groups_visible {
                v_flex().child(add_group()).child(application_groups(
                    &settings,
                    cx.listener(|view, _, _, cx| {
                        view.groups_visible = false;
                        cx.notify();
                    }),
                    cx,
                ))
            } else {
                v_flex().child(add_source()).child(sources(
                    &settings,
                    cx.listener(|view, _, _, cx| {
                        view.groups_visible = true;
                        cx.notify();
                    }),
                    cx,
                ))
            })
    }
}

fn manager(cx: &mut TestAppContext) -> VisualTestContext {
    let (commands, _ipc) = tokio::sync::mpsc::unbounded_channel();
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::theme::register_builtin_themes(cx);
        let mut config = Config::ephemeral();
        let settings = &mut config.app_settings.notification_haptics;
        settings.windows = true;
        let mut filtered = NotificationRule::new("first", "Sample", Feedback::Double);
        filtered
            .filter
            .clauses
            .push(Clause::new("text", Operator::Contains, "urgent"));
        settings.rules = vec![
            filtered,
            NotificationRule::new("second", "Sample", Feedback::Single),
        ];
        AppState::set_global(
            cx.new(|_| AppState::new(Sources::in_memory(config, &AssetResolver::new(), commands))),
            cx,
        );
    });
    let window = cx.open_window(size(px(920.), px(720.)), |window, cx| {
        let root = cx.new(|cx| Harness {
            groups_visible: false,
            _watch: AppState::repaint_on(cx, |event| matches!(event, StateEvent::SettingsChanged)),
        });
        Root::new(root, window, cx)
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    redraw(&mut visual);
    visual
}

fn redraw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
}

fn click(visual: &mut VisualTestContext, id: &'static str) {
    let rect = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    visual.simulate_click(rect.center(), gpui::Modifiers::none());
    redraw(visual);
}

fn menu(visual: &mut VisualTestContext, id: &'static str, keys: &str) {
    click(visual, id);
    visual.simulate_keystrokes(keys);
    redraw(visual);
}

#[gpui::test]
fn notification_rules_reorder_and_confirm_deletion(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("en");
    let mut visual = manager(cx);
    let ids = |visual: &mut VisualTestContext| {
        visual.update(|_, cx| {
            current(cx)
                .rules
                .into_iter()
                .map(|r| r.id)
                .collect::<Vec<_>>()
        })
    };
    menu(&mut visual, "rule-more-second", "down enter");
    assert_eq!(ids(&mut visual), ["second", "first"]);
    menu(&mut visual, "rule-more-second", "down down enter");
    assert_eq!(ids(&mut visual), ["first", "second"]);
    menu(&mut visual, "rule-more-first", "up enter");
    assert!(visual.update(gpui_kit::component::WindowExt::has_active_dialog));
    visual.simulate_keystrokes("escape");
    redraw(&mut visual);
    assert_eq!(ids(&mut visual), ["first", "second"]);
    menu(&mut visual, "rule-more-first", "up enter");
    visual.simulate_keystrokes("enter");
    redraw(&mut visual);
    assert_eq!(ids(&mut visual), ["second"]);
}

#[gpui::test]
fn notification_source_can_be_searched_and_selected_by_id(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("en");
    let mut visual = manager(cx);
    click(&mut visual, "add-notification-rule");
    click(&mut visual, "rule-app");
    assert!(
        visual.debug_bounds("source-@browsers").is_some(),
        "picker opens"
    );
    visual.simulate_input("@wecom");
    redraw(&mut visual);
    assert!(
        visual.debug_bounds("source-@browsers").is_none(),
        "other sources filtered"
    );
    assert!(
        visual.debug_bounds("source-@wecom").is_some(),
        "matched source"
    );
    click(&mut visual, "source-@wecom");
    assert!(visual.debug_bounds("source-@wecom").is_none());
    click(&mut visual, "rule-presets");
    click(&mut visual, "preset-mention");
    click(&mut visual, "dialog-save");
    let saved = visual.update(|_, cx| current(cx));
    assert_eq!(saved.rules.len(), 3);
    assert_eq!(saved.rules[0].app, WECOM);
    assert_eq!(
        saved.rules[0].filter,
        presets().iter().find(|p| p.id == "mention").unwrap().filter
    );
    assert_eq!(saved.rules[0].feedback, Feedback::Single);
    assert!(visual.debug_bounds("notification-rule-editor").is_none());
}

#[gpui::test]
fn notification_picker_confirms_a_unique_search_before_saving(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    let mut visual = manager(cx);
    click(&mut visual, "add-notification-rule");
    click(&mut visual, "rule-app");
    visual.simulate_input("企业微信");
    redraw(&mut visual);
    visual.simulate_keystrokes("enter");
    redraw(&mut visual);
    assert!(
        visual.debug_bounds("source-@wecom").is_none(),
        "selection confirmed"
    );
    assert!(
        visual.debug_bounds("notification-rule-editor").is_some(),
        "no implicit save"
    );
    click(&mut visual, "dialog-save");
    let saved = visual.update(|_, cx| current(cx));
    assert_eq!(saved.rules.len(), 3);
    assert_eq!(saved.rules[2].app, WECOM);
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn notification_exact_app_precedes_its_group_and_duplicates_stay_in_the_editor(
    cx: &mut TestAppContext,
) {
    use openlogi_core::config::notification_haptics::BROWSERS;
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("en");
    let mut visual = manager(cx);
    visual.update(|_, cx| {
        super::commit(cx, |settings| {
            settings.rules = vec![NotificationRule::new("family", BROWSERS, Feedback::Single)];
        });
    });
    redraw(&mut visual);
    for name in ["Chrome", "chrome"] {
        click(&mut visual, "add-notification-rule");
        click(&mut visual, "rule-manual");
        click(&mut visual, "rule-app");
        visual.simulate_input(name);
        click(&mut visual, "rule-pattern");
        visual.simulate_keystrokes("down down down enter");
        redraw(&mut visual);
        click(&mut visual, "dialog-save");
        let settings = visual.update(|_, cx| current(cx));
        assert_eq!(settings.rules.len(), 2);
        assert_eq!(settings.rules[0].app, "Chrome");
        assert_eq!(settings.rules[1].app, BROWSERS);
    }
    assert!(
        visual.debug_bounds("rule-error").is_some(),
        "duplicate filter warns before saving"
    );
    click(&mut visual, "dialog-cancel");
}

#[gpui::test]
fn notification_clauses_fit_and_presets_are_copies_at_both_scales(cx: &mut TestAppContext) {
    use openlogi_core::config::UiScale;
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    let mut visual = manager(cx);
    click(&mut visual, "add-notification-rule");
    for scale in [UiScale::default(), UiScale::ExtraLarge] {
        visual.update(|window, cx| {
            crate::ui::theme::apply_scale(window, scale);
            window.draw(cx).clear(cx);
        });
        click(&mut visual, "rule-presets");
        click(&mut visual, "preset-direct");
        let outer = visual.debug_bounds("rule-filter").expect("filter");
        let mut bottom = outer.top();
        for id in ["clause-value-0", "clause-value-1", "clause-value-2"] {
            let rect = visual.debug_bounds(id).expect("value");
            assert!(rect.top() > bottom && rect.right() < outer.right());
            assert!(rect.size.width > px(110.));
            bottom = rect.bottom();
        }
        click(&mut visual, "remove-1");
        assert!(visual.debug_bounds("clause-value-2").is_none());
        click(&mut visual, "edit-values-0");
        assert!(visual.debug_bounds("clause-lines-0").is_some());
        assert!(visual.debug_bounds("clause-value-1").is_none());
        click(&mut visual, "values-done");
    }
    click(&mut visual, "dialog-cancel");
    assert_eq!(visual.update(|_, cx| current(cx)).rules.len(), 2);
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn notification_custom_hook_path_and_preview_survive_a_channel_switch(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("en");
    let mut ui = manager(cx);
    click(&mut ui, "add-notification-rule");
    click(&mut ui, "channel-hook");
    click(&mut ui, "dialog-save");
    assert!(ui.debug_bounds("rule-error").is_some());
    click(&mut ui, "hook-source");
    ui.simulate_input("My-Build");
    redraw(&mut ui);
    click(&mut ui, "hook-help");
    assert!(ui.debug_bounds("copy-hook-json").is_some());
    assert!(ui.debug_bounds("copy-hook-event").is_some());
    assert!(ui.debug_bounds("rule-filter").is_none());
    click(&mut ui, "rule-conditions");
    click(&mut ui, "rule-add-clause");
    click(&mut ui, "clause-value-0");
    ui.simulate_input("MyEvent");
    click(&mut ui, "rule-add-clause");
    menu(&mut ui, "clause-field-1", "up enter");
    click(&mut ui, "clause-path-1");
    ui.simulate_input("payload.jobs.0.state");
    click(&mut ui, "clause-value-1");
    ui.simulate_input("failed");
    click(&mut ui, "channel-windows");
    assert!(ui.debug_bounds("clause-value-0").is_none());
    click(&mut ui, "channel-hook");
    click(&mut ui, "rule-sample");
    ui.simulate_input(r#"{"event":"MyEvent","payload":{"jobs":[{"state":"ok"}]}}"#);
    redraw(&mut ui);
    assert!(ui.debug_bounds("sample-miss").is_some());
    assert!(ui.debug_bounds("rule-filter").is_none());
    click(&mut ui, "rule-conditions");
    // The JSON sample still contributes a suggested path after leaving Test.
    menu(&mut ui, "clause-field-1", "up up enter");
    assert!(ui.debug_bounds("clause-path-1").is_some());
    click(&mut ui, "join-Any");
    click(&mut ui, "rule-sample");
    assert!(ui.debug_bounds("sample-match").is_some());
    click(&mut ui, "rule-conditions");
    click(&mut ui, "join-All");
    click(&mut ui, "dialog-save");
    let settings = ui.update(|_, cx| current(cx));
    assert_eq!(settings.rules.len(), 3);
    let rule = &settings.rules[0];
    assert!(rule.is_hook());
    assert_eq!(rule.app, "@hook:my-build");
    assert_eq!(rule.filter.clauses[0].field, "event");
    assert!(rule.label.is_empty());
    assert_eq!(
        rule.filter.clauses[1],
        Clause::new("payload.jobs.0.state", Operator::Equals, "failed")
    );
    assert!(!serde_json::to_string(rule).unwrap().contains("\"ok\""));
}

#[gpui::test]
fn notification_filters_saved_as_presets_do_not_alias_the_original_rule(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("en");
    let mut ui = manager(cx);
    click(&mut ui, "rule-edit-first");
    click(&mut ui, "rule-presets");
    click(&mut ui, "rule-store");
    click(&mut ui, "preset-name");
    ui.simulate_input("Escalation");
    click(&mut ui, "preset-save");
    assert!(ui.debug_bounds("saved-0").is_some());
    click(&mut ui, "dialog-cancel");
    click(&mut ui, "add-notification-rule");
    click(&mut ui, "rule-manual");
    click(&mut ui, "rule-app");
    ui.simulate_input("Build Monitor");
    click(&mut ui, "rule-presets");
    click(&mut ui, "saved-0");
    menu(&mut ui, "clause-field-0", "down down enter");
    click(&mut ui, "rule-sample");
    click(&mut ui, "sample-body");
    ui.simulate_input("URGENT");
    redraw(&mut ui);
    assert!(ui.debug_bounds("sample-miss").is_some());
    click(&mut ui, "sample-title");
    ui.simulate_input("Urgent task");
    redraw(&mut ui);
    assert!(ui.debug_bounds("sample-match").is_some());
    click(&mut ui, "dialog-save");
    let settings = ui.update(|_, cx| current(cx));
    assert_eq!(settings.rules[0].label, "Escalation");
    assert_eq!(settings.rules[0].filter.clauses[0].field, "title");
    assert_eq!(
        settings.saved_filters[0].filter,
        settings.rule("first").unwrap().filter
    );
    click(&mut ui, "rule-edit-first");
    click(&mut ui, "rule-presets");
    click(&mut ui, "delete-saved-0");
    ui.simulate_keystrokes("enter");
    redraw(&mut ui);
    let cleaned = ui.update(|_, cx| current(cx));
    assert!(cleaned.saved_filters.is_empty());
    assert_eq!(cleaned.rules, settings.rules);
    click(&mut ui, "dialog-cancel");
}

#[gpui::test]
fn notification_named_hooks_reuse_sources_and_keep_codex_fields_separate(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    let mut ui = manager(cx);
    click(&mut ui, "add-notification-rule");
    click(&mut ui, "channel-hook");
    assert!(ui.debug_bounds("hook-sources").is_some());
    click(&mut ui, "hook-source");
    ui.simulate_input("ci");
    click(&mut ui, "rule-presets");
    assert!(ui.debug_bounds("preset-hook_approval").is_none());
    click(&mut ui, "preset-event_failed");
    click(&mut ui, "rule-sample");
    ui.simulate_input(r#"{"event":"failed"}"#);
    redraw(&mut ui);
    assert!(ui.debug_bounds("sample-match").is_some());
    click(&mut ui, "rule-conditions");
    menu(&mut ui, "clause-field-0", "down down down down enter");
    click(&mut ui, "rule-sample");
    assert!(ui.debug_bounds("sample-miss").is_some());
    click(&mut ui, "dialog-save");
    let saved = ui.update(|_, cx| current(cx));
    assert_eq!(saved.rules[0].app, "@hook:ci");
    assert_eq!(
        saved.rules[0].filter.clauses[0],
        Clause::new("status", Operator::Equals, "failed")
    );
    click(&mut ui, "add-notification-rule");
    click(&mut ui, "channel-hook");
    menu(&mut ui, "hook-sources", "up enter");
    click(&mut ui, "dialog-save");
    assert!(ui.debug_bounds("rule-error").is_some());
    click(&mut ui, "rule-presets");
    assert!(ui.debug_bounds("preset-event_failed").is_none());
    click(&mut ui, "preset-hook_approval");
    click(&mut ui, "rule-sample");
    ui.simulate_input(r#"{"hook_event_name":"PermissionRequest","$reviewer":"user"}"#);
    redraw(&mut ui);
    assert!(ui.debug_bounds("sample-match").is_some());
    click(&mut ui, "dialog-save");
    let settings = ui.update(|_, cx| current(cx));
    assert_eq!(settings.rules[0].app, CODEX_HOOK);
    assert_eq!(settings.rules[1], saved.rules[0]);
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn notification_add_a_sender_edit_event_name_and_route_by_settings(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    let mut ui = manager(cx);
    click(&mut ui, "add-hook-source");
    click(&mut ui, "sender-id");
    ui.simulate_input("ci");
    click(&mut ui, "sender-label");
    ui.simulate_input("构建服务");
    click(&mut ui, "sender-event");
    ui.simulate_keystrokes("ctrl-a");
    ui.simulate_input("action");
    click(&mut ui, "sender-windows");
    ui.simulate_input("Sample");
    click(&mut ui, "dialog-save");
    let settings = ui.update(|_, cx| current(cx));
    let source = settings.sources.profile("ci");
    assert_eq!(source.label, "构建服务");
    assert_eq!(source.event_field, "action");
    assert_eq!(source.windows_app, "Sample");
    assert!(!settings.selected(&settings.rules[0]));
    click(&mut ui, "route-ci-Windows");
    let saved = ui.update(|_, cx| current(cx));
    assert!(saved.selected(&saved.rules[0]));
    assert!(saved.windows);
    click(&mut ui, "route-ci-Hooks");
    click(&mut ui, "add-notification-rule");
    click(&mut ui, "channel-hook");
    menu(&mut ui, "hook-sources", "down enter");
    click(&mut ui, "rule-presets");
    click(&mut ui, "preset-event_failed");
    click(&mut ui, "rule-sample");
    ui.simulate_input(r#"{"action":"failed"}"#);
    redraw(&mut ui);
    assert!(ui.debug_bounds("sample-match").is_some());
    click(&mut ui, "dialog-save");
    let saved = ui.update(|_, cx| current(cx));
    assert_eq!(saved.rules[0].filter.clauses[0].field, "action");
    assert_eq!(saved.rules[0].app, "@hook:ci");
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn notification_sources_can_be_removed_without_deleting_rules(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("en");
    let mut ui = manager(cx);
    let baseline = ui.update(|_, cx| current(cx));
    click(&mut ui, "add-hook-source");
    click(&mut ui, "sender-id");
    ui.simulate_input("spare");
    click(&mut ui, "dialog-save");
    click(&mut ui, "delete-hook-spare");
    ui.simulate_keystrokes("enter");
    redraw(&mut ui);
    assert_eq!(ui.update(|_, cx| current(cx)), baseline);
}

#[gpui::test]
fn notification_windows_groups_accept_custom_identity_lists(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    let mut ui = manager(cx);
    let before = ui.update(|_, cx| current(cx));
    click(&mut ui, "windows-groups");
    click(&mut ui, "add-windows-group");
    click(&mut ui, "group-id");
    ui.simulate_input("builders");
    click(&mut ui, "dialog-save");
    assert!(ui.debug_bounds("group-error").is_some());
    click(&mut ui, "group-name");
    ui.simulate_input("构建工具");
    click(&mut ui, "group-aliases");
    ui.simulate_input("Build Agent\nCI, Inc.");
    click(&mut ui, "group-prefix");
    ui.simulate_input("local.builder_");
    click(&mut ui, "group-suffix");
    ui.simulate_input(r"\builder.exe");
    click(&mut ui, "dialog-save");
    let saved = ui.update(|_, cx| current(cx));
    let book = &saved.sources;
    for (id, name) in [
        ("", "build agent"),
        ("", "CI, Inc."),
        ("Local.builder_101", ""),
        (r"C:\App\Builder.exe", ""),
    ] {
        assert!(book.matches_app("@builders", id, name), "{id} {name}");
    }
    assert!(!book.matches_app("@builders", "app", "CI"));
    assert_eq!(before.rules, saved.rules);
    click(&mut ui, "edit-group-@builders");
    click(&mut ui, "group-name");
    ui.simulate_keystrokes("ctrl-a");
    ui.simulate_input("本地构建");
    click(&mut ui, "dialog-save");
    let revised = ui.update(|_, cx| current(cx));
    assert_eq!(revised.sources.groups.last().unwrap().label, "本地构建");
    assert!(revised.sources.matches_app("@builders", "", "CI, Inc."));
    click(&mut ui, "delete-group-@builders");
    ui.simulate_keystrokes("enter");
    redraw(&mut ui);
    assert_eq!(ui.update(|_, cx| current(cx)), before);
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn notification_windows_cooldown_is_editable_without_changing_hooks(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("en");
    let mut ui = manager(cx);
    let mut expected = ui.update(|_, cx| current(cx));
    click(&mut ui, "notification-cooldown");
    click(&mut ui, "interval-value");
    ui.simulate_keystrokes("ctrl-a");
    ui.simulate_input("-1");
    click(&mut ui, "dialog-save");
    assert!(ui.debug_bounds("interval-error").is_some());
    assert_eq!(ui.update(|_, cx| current(cx)), expected);
    click(&mut ui, "interval-value");
    ui.simulate_keystrokes("ctrl-a");
    ui.simulate_input("13");
    click(&mut ui, "dialog-save");
    expected.sources.windows_cooldown_secs = 13;
    assert_eq!(ui.update(|_, cx| current(cx)), expected);
}

#[gpui::test]
fn notification_saved_hook_template_adapts_to_the_target_source(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    let mut ui = manager(cx);
    click(&mut ui, "add-hook-source");
    click(&mut ui, "sender-id");
    ui.simulate_input("runner-b");
    click(&mut ui, "sender-event");
    ui.simulate_keystrokes("ctrl-a");
    ui.simulate_input("action");
    click(&mut ui, "dialog-save");
    click(&mut ui, "add-notification-rule");
    click(&mut ui, "channel-hook");
    click(&mut ui, "hook-source");
    ui.simulate_input("runner-a");
    click(&mut ui, "rule-presets");
    click(&mut ui, "preset-event_failed");
    click(&mut ui, "rule-presets");
    click(&mut ui, "rule-store");
    assert!(ui.debug_bounds("preset-event-path").is_some());
    click(&mut ui, "preset-name");
    ui.simulate_input("失败提醒");
    click(&mut ui, "preset-save");
    click(&mut ui, "dialog-cancel");
    click(&mut ui, "add-notification-rule");
    click(&mut ui, "channel-hook");
    menu(&mut ui, "hook-sources", "up enter");
    click(&mut ui, "rule-presets");
    click(&mut ui, "saved-0");
    click(&mut ui, "rule-sample");
    ui.simulate_input(r#"{"action":"failed"}"#);
    redraw(&mut ui);
    assert!(ui.debug_bounds("sample-match").is_some());
    click(&mut ui, "dialog-save");
    let saved = ui.update(|_, cx| current(cx));
    assert_eq!(saved.rules[0].filter.clauses[0].field, "action");
    assert_eq!(saved.saved_filters[0].filter.clauses[0].field, "event");
    rust_i18n::set_locale("en");
}

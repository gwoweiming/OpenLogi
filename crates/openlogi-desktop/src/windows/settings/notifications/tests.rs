use super::{AppState, Feedback, NotificationRule, WECOM, current, page};
use crate::services::{assets::AssetResolver, i18n::LOCALE_LOCK};
use crate::state::{Sources, StateEvent};
use gpui::{
    AppContext as _, Context, IntoElement, Render, Subscription, TestAppContext, VisualTestContext,
    Window, px, size,
};
use gpui_kit::component::{Root, setting::Settings};
use openlogi_core::config::Config;

struct Harness {
    _watch: Subscription,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Settings::new("test-notification-rules").page(page(cx))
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
        filtered.include = "urgent".into();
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
    click(&mut visual, "rule-up-second");
    assert_eq!(ids(&mut visual), ["second", "first"]);
    click(&mut visual, "rule-down-second");
    assert_eq!(ids(&mut visual), ["first", "second"]);
    click(&mut visual, "rule-delete-first");
    assert!(visual.update(gpui_kit::component::WindowExt::has_active_dialog));
    visual.simulate_keystrokes("escape");
    redraw(&mut visual);
    assert_eq!(ids(&mut visual), ["first", "second"]);
    click(&mut visual, "rule-delete-first");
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
    click(&mut visual, "rule-type-Mention");
    click(&mut visual, "dialog-save");
    let saved = visual.update(|_, cx| current(cx));
    assert_eq!(saved.rules.len(), 3);
    assert_eq!(saved.rules[0].app, WECOM);
    assert_eq!(saved.rules[0].condition, super::Condition::Mention);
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
        click(&mut visual, "rule-mode-Double");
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
fn notification_types_share_three_columns_at_both_scales(cx: &mut TestAppContext) {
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
        let rows = [
            "rule-type-Any",
            "rule-type-Direct",
            "rule-type-Mention",
            "rule-type-Everyone",
            "rule-type-DirectOrMention",
            "rule-type-Meeting",
        ]
        .map(|id| visual.debug_bounds(id).expect("condition"));
        let outer = visual.debug_bounds("rule-filter").expect("filter");
        for i in 0..3 {
            assert_eq!(rows[i].left(), rows[i + 3].left());
            assert_eq!(rows[i].right(), rows[i + 3].right());
            assert_eq!(rows[i].top(), rows[0].top());
            assert_eq!(rows[i + 3].top(), rows[3].top());
            assert!(rows[i].bottom() < rows[i + 3].top());
            assert!(rows[i].left() >= outer.left() && rows[i].right() <= outer.right());
        }
    }
    rust_i18n::set_locale("en");
}

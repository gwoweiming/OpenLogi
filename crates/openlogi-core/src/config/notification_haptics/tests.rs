use super::*;

#[test]
fn legacy_config_leaves_listener_dormant_and_hook_enabled() {
    let config = Config::default();
    let mut settings = config.notification_haptics_for("mouse");
    assert!(settings.is_default());
    assert_eq!(settings.codex, CodexSource::Hooks);
    assert!(!settings.listens());
    assert_eq!(settings.feedback(CODEX_COMPLETE), Feedback::Single);
    assert_eq!(settings.feedback(CODEX_INPUT), Feedback::Double);
    settings.windows = true;
    assert!(!settings.listens());
}

#[test]
fn old_flat_table_and_device_keys_survive_the_first_save() {
    let legacy = r#"
        [app_settings.notification_haptics]
        windows = true
        codex = "hooks"
        browser = "single"
        browser_keywords = "ok"
        wecom_direct = "double"
        wecom_mention = "double"
        wecom_all = "double"
        wechat = "off"
        outlook = "off"
        app = ""
        custom = "off"
        keywords = ""

        [devices.mouse.notification_feedback]
        wecom_all = "single"
        codex_complete = "off"
    "#;
    let source = format!(
        "schema_version = {}\n{legacy}",
        super::super::SCHEMA_VERSION
    );
    let config: Config = toml::from_str(&source).unwrap();
    let other = config.notification_haptics_for("other");
    assert_eq!(other.rules.len(), 4);
    assert_eq!(other.rules[0].include, "ok");
    assert_eq!(other.rules[1].condition, Condition::Direct);
    assert_eq!(other.rules[2].condition, Condition::Mention);
    assert_eq!(other.rules[3].condition, Condition::Everyone);
    assert_eq!(other.feedback("wecom_all"), Feedback::Double);
    assert!(other.listens());
    let text = toml::to_string(&config).unwrap();
    assert!(!text.contains("browser_keywords"));
    let mut saved: Config = toml::from_str(&text).unwrap();
    let active = saved.notification_haptics_for("mouse");
    assert_eq!(active.feedback(CODEX_COMPLETE), Feedback::Off);
    assert_eq!(active.feedback("wecom_all"), Feedback::Single);
    assert_eq!(saved.notification_haptics_for("other"), other);
    saved.set_notification_feedback("mouse", "wecom_all", Feedback::Double);
    saved.set_notification_feedback("mouse", CODEX_COMPLETE, Feedback::Single);
    assert!(saved.devices["mouse"].notification_feedback.is_none());
    assert_eq!(saved.notification_haptics_for("mouse"), other);
}

#[test]
fn legacy_extras_convert_once_and_do_not_unmask_shadowed_filters() {
    let prefs: NotificationHaptics = toml::from_str(
        r#"
        wechat = "single"
        outlook = "double"
        app = "Example"
        custom = "double"
        keywords = "test"
    "#,
    )
    .unwrap();
    assert_eq!(prefs.rules.len(), 3);
    assert_eq!(prefs.rules[0].condition, Condition::DirectOrMention);
    assert_eq!(prefs.rules[1].condition, Condition::Meeting);
    assert_eq!(prefs.rules[2].include, "test");
    let shadowed: NotificationHaptics = toml::from_str("app='Chrome'\ncustom='double'").unwrap();
    assert_eq!(shadowed.rules[0].feedback, Feedback::Off);
    let empty: NotificationHaptics = toml::from_str("rules=[]\nbrowser='single'").unwrap();
    assert!(empty.rules.is_empty());
}

#[test]
fn device_rules_follow_ids_across_reorder_rename_and_deletion() {
    let mut config = Config::default();
    let mut settings = NotificationHaptics {
        windows: true,
        ..Default::default()
    };
    settings
        .rules
        .push(NotificationRule::new("app1", "Example", Feedback::Single));
    settings
        .rules
        .push(NotificationRule::new("app2", "Example", Feedback::Double));
    config.set_notification_haptics(settings.clone());
    config.set_notification_feedback("a", "app1", Feedback::Double);
    config.set_notification_feedback("b", "app1", Feedback::Off);
    config.set_notification_feedback("a", "app2", Feedback::Single);
    settings.rules.swap(0, 1);
    settings.rules[1].label = "Edited".into();
    config.set_notification_haptics(settings.clone());
    let a = config.notification_haptics_for("a");
    assert_eq!(a.rules[1].label, "Edited");
    assert_eq!(a.rules[1].feedback, Feedback::Double);
    assert_eq!(
        config.notification_haptics_for("b").rules[1].feedback,
        Feedback::Off
    );
    settings.rules.pop();
    config.set_notification_haptics(settings.clone());
    assert!(config.devices["b"].notification_feedback.is_none());
    assert_eq!(
        config.devices["a"]
            .notification_feedback
            .as_ref()
            .unwrap()
            .len(),
        1
    );
    config.set_notification_feedback("a", "app1", Feedback::Double);
    assert_eq!(
        config.notification_haptics_for("a").feedback("app1"),
        Feedback::Off
    );
    settings.rules[0].feedback = Feedback::Single;
    config.set_notification_haptics(settings);
    assert!(config.devices["a"].notification_feedback.is_none());
}

#[test]
fn invalid_and_reserved_rule_keys_cannot_override_another_rule() {
    for id in ["", " ", "a", CODEX_COMPLETE, CODEX_INPUT] {
        let source = format!(
            r#"rules = [{{id="a", app="a", feedback="off"}},{{id="{id}", app="b", feedback="single"}}]"#
        );
        toml::from_str::<NotificationHaptics>(&source).unwrap_err();
    }
    let mut bad = NotificationRule::new("app", "  ", Feedback::Single);
    assert_eq!(bad.problem(), Some(RuleProblem::Empty));
    bad.app = "OpenAI.Codex_abc!App".into();
    assert_eq!(bad.problem(), Some(RuleProblem::Reserved));
    bad.app = "my app".into();
    bad.exclude = "，,;; ".into();
    assert_eq!(bad.problem(), Some(RuleProblem::Terms));
    let settings = NotificationHaptics {
        windows: true,
        rules: vec![bad],
        ..Default::default()
    };
    assert!(!settings.listens());
}

use super::*;
use serde_json::json;

fn from_preset(id: &str) -> NotificationRule {
    presets().iter().find(|p| p.id == id).unwrap().clone()
}

#[test]
fn bundled_presets_are_valid_data_and_never_a_runtime_switch() {
    assert!(!presets().is_empty());
    for preset in presets() {
        let mut rule = preset.clone();
        if rule.app == HOOK_TEMPLATE {
            rule.app = hook_app("example").unwrap();
        } else if rule.app.is_empty() {
            rule.app = "Example".into();
        }
        assert_eq!(rule.problem(SourceBook::bundled()), None, "{}", rule.id);
    }
    let mut private = from_preset("direct");
    private.filter.clauses.clear();
    private
        .filter
        .clauses
        .push(Clause::new("title", Operator::Equals, "custom"));
    assert!(private.filter.matches(toast("Custom\nanything")));
    assert!(!private.filter.matches(toast("[私聊] old")));
    assert_eq!(private.preset, "direct");
    assert_ne!(private.filter, from_preset("direct").filter);
}

fn toast(text: &str) -> Fields<'_> {
    Fields::Windows {
        id: "Example.App!Chat",
        name: "Example",
        text,
    }
}

#[test]
fn field_scopes_operators_composition_and_invalid_filters() {
    let mut f = Filter {
        join: Join::All,
        clauses: vec![
            Clause::new("title", Operator::StartsWith, "build，构建"),
            Clause::new("body", Operator::Contains, "失败;Error"),
            Clause::new("body", Operator::Excludes, "演习,Test"),
            Clause::new("app_id", Operator::EndsWith, "!Chat"),
            Clause::new("app_name", Operator::Equals, "EXAMPLE"),
        ],
    };
    assert!(f.matches(toast("BUILD\nError code 17")));
    assert!(f.matches(toast("构建\n任务失败")));
    assert!(!f.matches(toast("Build Error\nOK")));
    assert!(!f.matches(toast("Build\nERROR\nTest")));
    f.join = Join::Any;
    assert!(f.matches(toast("release\nok")));
    f.clauses.push(Clause::new("body", Operator::NotRegex, "("));
    assert!(!f.matches(toast("Build\nok")));
    f.clauses = vec![Clause::new("title", Operator::Regex, r"^build [0-9]{2,3}$")];
    assert!(f.matches(toast("Build 25\nxx")));
    assert!(!f.matches(toast("Build 1\nxx")));
    f.clauses[0].op = Operator::NotRegex;
    assert!(f.matches(toast("Build 1\nxx")));
    f.clauses[0] = Clause::new("unrecognized", Operator::Missing, "");
    assert!(!f.matches(toast("x")));
    f.clauses[0] = Clause::new("body", Operator::Missing, "");
    assert!(f.matches(toast("title")));
    assert!(!f.matches(toast("title\nbody")));
}

#[test]
fn arbitrary_nested_hook_fields_match_without_named_event_handlers() {
    let event =
        json!({"hook_event_name":"NewEvent","tool_input":{"requests":[{"branch":"release-4"}]}});
    let hook = Fields::Hook {
        event: &event,
        reviewer: &|| None,
    };
    let mut f = Filter {
        join: Join::All,
        clauses: vec![
            Clause::new("hook_event_name", Operator::Equals, "NewEvent"),
            Clause::new(
                "tool_input.requests.0.branch",
                Operator::StartsWith,
                "release",
            ),
            Clause::new("agent_id", Operator::Missing, ""),
        ],
    };
    assert!(f.matches(hook));
    f.clauses[1].field = "tool_input.requests.1.branch".into();
    assert!(!f.matches(hook));
    f.join = Join::Any;
    assert!(f.matches(hook));
    f.clauses.clear();
    assert!(!SourceBook::bundled().profile("codex").matches(&f, hook));
    assert!(f.matches(toast("any")));
}

#[test]
fn old_flat_settings_and_overrides_migrate_once() {
    let source = format!(
        r#"
        schema_version = {}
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
        codex_input = "single"
    "#,
        super::super::SCHEMA_VERSION
    );
    let config: Config = toml::from_str(&source).unwrap();
    let other = config.notification_haptics_for("other");
    assert!(other.listens());
    assert_eq!(other.rules.iter().filter(|r| other.selected(r)).count(), 7);
    assert_eq!(other.rule("browser").unwrap().filter.clauses[0].value, "ok");
    assert_eq!(other.feedback("wecom_all"), Feedback::Double);
    assert_eq!(other.feedback("hook_approval"), Feedback::Double);
    assert_eq!(other.feedback("hook_question"), Feedback::Double);
    assert_eq!(other.feedback("hook_complete"), Feedback::Single);
    let text = toml::to_string(&config).unwrap();
    assert!(!text.contains("browser_keywords"));
    let mut saved: Config = toml::from_str(&text).unwrap();
    let active = saved.notification_haptics_for("mouse");
    assert_eq!(active.feedback("hook_complete"), Feedback::Off);
    assert_eq!(active.feedback("hook_approval"), Feedback::Single);
    assert_eq!(active.feedback("hook_question"), Feedback::Single);
    assert_eq!(active.feedback("toast_input"), Feedback::Single);
    assert_eq!(active.feedback("wecom_all"), Feedback::Single);
    assert_eq!(saved.notification_haptics_for("other"), other);
    for rule in other.rules {
        saved.set_notification_feedback("mouse", &rule.id, rule.feedback);
    }
    assert!(saved.devices["mouse"].notification_feedback.is_none());
}

#[test]
fn previous_rule_list_custom_filters_and_intentional_empty_round_trip() {
    let mut r: NotificationHaptics = toml::from_str(
        r#"
        windows = true
        codex_input = "off"
        [[rules]]
        id = "abc"
        app = "Work"
        label = "Original name"
        condition = "mention"
        include = "urgent"
        exclude = "drill"
        feedback = "double"
    "#,
    )
    .unwrap();
    let a = r.rule("abc").unwrap();
    assert_eq!(a.label, "Original name");
    assert!(a.filter.matches(toast("[有人@我] urgent")));
    assert!(!a.filter.matches(toast("urgent")));
    assert!(!a.filter.matches(toast("[有人@我] urgent drill")));
    assert_eq!(r.feedback("hook_question"), Feedback::Off);
    assert_eq!(r.feedback("hook_approval"), Feedback::Off);
    let cloned = a.filter.clone();
    r.saved_filters.push(SavedFilter {
        name: "copy".into(),
        hook: false,
        event_field: String::new(),
        filter: cloned,
    });
    r.rules.clear();
    let saved: NotificationHaptics = toml::from_str(&toml::to_string(&r).unwrap()).unwrap();
    assert_eq!(saved, r);
    assert!(!saved.listens());
    assert!(saved.rules.is_empty());
}

#[test]
fn legacy_extras_do_not_unmask_shadowed_filters() {
    let prefs: NotificationHaptics = toml::from_str(
        "wechat='single'\noutlook='double'\napp='Example'\ncustom='double'\nkeywords='test'",
    )
    .unwrap();
    assert_eq!(prefs.rule("wechat").unwrap().preset, "direct_or_mention");
    assert_eq!(prefs.rule("outlook").unwrap().preset, "meeting");
    assert_eq!(
        prefs.rule("custom").unwrap().filter.clauses[0].value,
        "test"
    );
    let shadowed: NotificationHaptics = toml::from_str("app='Chrome'\ncustom='double'").unwrap();
    assert_eq!(shadowed.feedback("custom"), Feedback::Off);
}

#[test]
fn invalid_and_reserved_rules_cannot_alias_another_rule() {
    for id in [
        "",
        " ",
        "a",
        "codex_complete",
        "codex_input",
        "hook_question",
    ] {
        let text = format!(
            r#"rules = [{{id="a",app="a",feedback="off"}},{{id="{id}",app="b",feedback="single"}}]"#
        );
        toml::from_str::<NotificationHaptics>(&text).unwrap_err();
    }
    let mut rule = NotificationRule::new("rule1", " ", Feedback::Single);
    assert_eq!(
        rule.problem(SourceBook::bundled()),
        Some(RuleProblem::Empty)
    );
    rule.app = "OpenAI.Codex_abc!App".into();
    assert!(!SourceBook::bundled().selected(&rule));
    rule.app = CODEX_HOOK.into();
    assert_eq!(
        rule.problem(SourceBook::bundled()),
        Some(RuleProblem::EmptyHook)
    );
    rule.filter
        .clauses
        .push(Clause::new("tool_name", Operator::Contains, ",；， "));
    assert_eq!(
        rule.problem(SourceBook::bundled()),
        Some(RuleProblem::Terms)
    );
}

#[cfg(feature = "fs")]
#[test]
fn hook_keys_are_invalidated_by_filters_and_follow_each_mouse() {
    let mut cfg = Config::default();
    let mut settings = NotificationHaptics::default();
    assert!(!settings.listens());
    let mut r = from_preset("hook_question");
    let key = r.match_key(&settings.sources).unwrap();
    assert_eq!(settings.hook_feedback(&[key]), Feedback::Double);
    cfg.set_notification_feedback("m", &r.id, Feedback::Off);
    assert_eq!(
        cfg.notification_haptics_for("m").hook_feedback(&[key]),
        Feedback::Off
    );
    r.filter
        .clauses
        .push(Clause::new("cwd", Operator::Exists, ""));
    settings.rules = vec![r];
    assert_eq!(settings.hook_feedback(&[key]), Feedback::Off);
    let key = settings.rules[0].match_key(&settings.sources).unwrap();
    settings.sources.hooks.get_mut("codex").unwrap().channel = Channel::Windows;
    assert_eq!(settings.hook_feedback(&[key]), Feedback::Off);
    settings.rules.clear();
    cfg.set_notification_haptics(settings);
    assert!(cfg.devices["m"].notification_feedback.is_none());
}

#[test]
fn device_rules_follow_ids_across_reorder_rename_and_deletion() {
    let mut config = Config::default();
    let mut settings = NotificationHaptics {
        windows: true,
        rules: Vec::new(),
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
fn reviewer_is_lazy_and_not_tied_to_a_specific_codex_event() {
    let event = json!({"hook_event_name":"AnyFutureEvent"});
    let mut f = Filter {
        join: Join::All,
        clauses: vec![
            Clause::new("$reviewer", Operator::Equals, "user"),
            Clause::new("hook_event_name", Operator::Equals, "Other"),
        ],
    };
    let skipped = Fields::Hook {
        event: &event,
        reviewer: &|| panic!("unnecessary read"),
    };
    assert!(!f.matches(skipped));
    f.clauses[1].value = "AnyFutureEvent".into();
    f.join = Join::Any;
    assert!(f.matches(skipped));
    f.join = Join::All;
    assert!(f.matches(Fields::Hook {
        event: &event,
        reviewer: &|| Some("user")
    }));
    assert!(!f.matches(Fields::Hook {
        event: &event,
        reviewer: &|| Some("auto_review")
    }));
    f.join = Join::Any;
    f.clauses
        .push(Clause::new("tool_name", Operator::NotToken, "^$"));
    assert!(
        !f.matches(skipped),
        "an invalid negative test cannot widen OR"
    );
}

#[test]
fn source_catalog_is_data_and_new_sources_can_reuse_the_same_transport() {
    let mut rules: NotificationHaptics = toml::from_str(
        r#"
    rule_format=3
    windows=true
    [sources.hooks.pipeline]
    label="自动构建"
    event_field="action"
    fields=["action","jobs.0.result"]
    windows_app="@ci"
    require_filter=true
    [sources.hooks.runner]
    event_field="type"
    [[sources.groups]]
    id="@ci"
    aliases=["Local CI"]
    id_prefixes=["local.build_"]
    [[rules]]
    id="done"
    app="@hook:pipeline"
    feedback="double"
    [rules.filter]
    clauses=[{field="action",op="equals",value="completed"}]
    [[rules]]
    id="windows"
    app="@ci"
    feedback="single"
    [rules.filter]
    clauses=[]
    "#,
    )
    .unwrap();
    let book = &rules.sources;
    let pipeline = book.profile("pipeline");
    let data = pipeline.event("completed").unwrap();
    assert_eq!(data, json!({"action":"completed"}));
    let projected = pipeline
        .fields(&data, &|| panic!("generic JSON cannot access the reviewer"))
        .unwrap();
    let template = from_preset("event_completed").instantiate(Some(pipeline));
    assert_eq!(template, rules.rules[0].filter);
    assert!(pipeline.matches(&template, projected));
    assert!(!pipeline.matches(&Filter::default(), projected));
    assert!(book.matches_app("@ci", "LOCAL.BUILD_1!App", ""));
    assert!(!rules.listens());
    assert!(!book.accepts("@ci", "x", "Local CI"));
    assert!(book.selected(&rules.rules[0]));
    assert!(!book.selected(&rules.rules[1]));
    let mut duplicate = book.profile("runner").clone();
    duplicate.windows_app = "Local CI".into();
    assert!(!book.valid_profile("runner", &duplicate));
    rules.sources.hooks.get_mut("pipeline").unwrap().channel = Channel::Windows;
    assert!(rules.listens());
    assert!(rules.sources.accepts("@ci", "x", "Local CI"));
    assert!(!rules.selected(&rules.rules[0]));
    let loaded: NotificationHaptics = toml::from_str(&toml::to_string(&rules).unwrap()).unwrap();
    assert_eq!(loaded, rules);
    assert_eq!(
        loaded.sources.profile("runner").event("done").unwrap(),
        json!({"type":"done"})
    );
}

#[test]
fn previous_custom_conditions_and_inactive_channel_survive_conversion() {
    let config: NotificationHaptics = toml::from_str(
        r#"
    rule_format=2
    codex="off"
    [[rules]]
    id="a"
    app="@codex-hook"
    feedback="single"
    [rules.filter]
    clauses=[{ field="tool_name", op="equals", value="MyTool" }]
    "#,
    )
    .unwrap();
    assert_eq!(config.rules.len(), 1);
    assert_eq!(config.rules[0].app, CODEX_HOOK);
    assert_eq!(config.rules[0].filter.clauses[0].value, "MyTool");
    assert!(!config.selected(&config.rules[0]));
    assert_eq!(config.sources.profile("codex").channel, Channel::Off);
}

#[cfg(feature = "fs")]
#[test]
fn changing_one_source_invalidates_its_old_matches_but_keeps_other_senders() {
    let mut settings = NotificationHaptics::default();
    let rule = NotificationRule::new("worker", "@hook:worker", Feedback::Single);
    let key = rule.match_key(&settings.sources).unwrap();
    settings.rules.push(rule);
    let original = settings.rules[0].match_key(&settings.sources).unwrap();
    let mut profile = settings.sources.generic.clone();
    profile.event_field = "action".into();
    settings.sources.hooks.insert("worker".into(), profile);
    assert_eq!(settings.hook_feedback(&[key]), Feedback::Off);
    assert_eq!(settings.hook_feedback(&[original]), Feedback::Single);
}

#[test]
fn sampled_paths_are_bounded_and_never_include_sample_values() {
    let source = &SourceBook::bundled().generic;
    let data = json!({"jobs":[{"state":"private body","result":true}],"a.b":"literal"});
    let keys = source.suggestions(Some(&data));
    assert!(keys.iter().any(|k| k == "jobs.0.state"));
    assert!(!keys.iter().any(|k| k == "private body" || k == "a.b"));
    assert_eq!(
        keys.iter()
            .filter(|k| k.as_str() == source.event_field)
            .count(),
        1
    );
    assert!(keys.len() <= source.fields.len() + 25);
}

#[test]
fn handwritten_source_ids_are_normalized_and_never_shadow_each_other() {
    let good: NotificationHaptics =
        toml::from_str("rule_format=3\n[sources.hooks.Build]\nlabel='CI'").unwrap();
    assert_eq!(good.sources.profile("build").label, "CI");
    assert_eq!(
        good.sources.profile("build").event_field,
        good.sources.generic.event_field
    );
    let bad = "rule_format=3\n[sources.hooks.Build]\n[sources.hooks.build]";
    toml::from_str::<NotificationHaptics>(bad).unwrap_err();
}

#[test]
fn notification_delivery_defaults_and_field_labels_are_configurable() {
    let mut r: NotificationHaptics = toml::from_str("rule_format=3\n[sources]\n").unwrap();
    assert_eq!(r.sources.windows_cooldown_secs, 5);
    assert_eq!(
        r.sources.profile("codex").field_labels["$reviewer"],
        "alerts.reviewer"
    );
    r.sources.windows_cooldown_secs = 0;
    r.sources
        .hooks
        .entry("ci".into())
        .or_insert_with(|| r.sources.generic.clone())
        .field_labels
        .insert("job.status".to_owned(), "Build status".to_owned());
    let copy: NotificationHaptics = toml::from_str(&toml::to_string(&r).unwrap()).unwrap();
    assert_eq!(copy, r);
    assert_eq!(source_id(" 项目-CI "), Some("项目-ci".into()));
    assert!(source_id("@hook:ci").is_none());
}

#[test]
fn portable_notification_presets_bind_only_the_event_path_at_apply_time() {
    let old = r#"name="ci"
hook=true
[filter]
clauses=[{field="event",op="equals",value="done"},{field="job.event",op="exists"}]"#;
    let mut preset: SavedFilter = toml::from_str(old).unwrap();
    let mut profile = SourceBook::default().generic;
    profile.event_field = "action".to_owned();
    assert_eq!(preset.instantiate(Some(&profile)), preset.filter);
    preset.event_field = "event".to_owned();
    let copy = preset.instantiate(Some(&profile));
    assert_eq!(copy.clauses[0].field, "action");
    assert_eq!(copy.clauses[1].field, "job.event");
    assert_eq!(preset.filter.clauses[0].field, "event");
    assert_eq!(preset.instantiate(None), preset.filter);
    assert_eq!(
        toml::from_str::<SavedFilter>(&toml::to_string(&preset).unwrap()).unwrap(),
        preset
    );
}

#[test]
fn notification_double_gap_is_independent_of_source_permissions_and_throttling() {
    let legacy: NotificationHaptics = toml::from_str("windows = true").unwrap();
    assert_eq!(legacy.double_gap_ms.into_inner(), 160);
    let custom: NotificationHaptics = toml::from_str("windows=true\ndouble_gap_ms=127").unwrap();
    assert_eq!(
        custom.double_gap_ms.duration(),
        std::time::Duration::from_millis(127)
    );
    assert_eq!(custom.sources, legacy.sources);
    assert_eq!(custom.rules, legacy.rules);
    assert_eq!(
        toml::from_str::<NotificationHaptics>(&toml::to_string(&custom).unwrap()).unwrap(),
        custom
    );
    for bad in [0, 1001] {
        toml::from_str::<NotificationHaptics>(&format!("double_gap_ms={bad}")).unwrap_err();
    }
}

fn sample_pattern() -> SavedPattern {
    SavedPattern {
        id: PatternId::new(19).unwrap(),
        name: "Two taps and a knock".to_owned(),
        sequence: PulseSequence {
            first: EffectId::try_new(4).unwrap(),
            then: [(100, 4), (310, 12)]
                .map(|(ms, index)| NextPulse {
                    after_ms: DoubleGap::try_new(ms).unwrap(),
                    effect: EffectId::try_new(index).unwrap(),
                })
                .to_vec(),
        },
    }
}

#[cfg(feature = "fs")]
#[test]
fn custom_pattern_round_trips_across_rule_and_device_scopes_by_id() {
    let mut cfg = Config::default();
    let saved = sample_pattern();
    let id = saved.id;
    let mode = Feedback::Pattern(id);
    let settings = &mut cfg.app_settings.notification_haptics;
    settings.patterns.push(saved);
    settings
        .rules
        .iter_mut()
        .find(|r| r.id == "hook_question")
        .unwrap()
        .feedback = mode;
    let key = settings
        .rule("hook_question")
        .unwrap()
        .match_key(&settings.sources)
        .unwrap();
    assert_eq!(settings.hook_feedback(&[key]), mode);
    assert_eq!(cfg.next_notification_pattern_id().unwrap().get(), 20);
    cfg.set_notification_feedback("offline", "hook_complete", mode);
    cfg.set_notification_feedback("other", "hook_question", Feedback::Off);
    cfg.set_notification_feedback(
        "other",
        "hook_complete",
        Feedback::Pattern(PatternId::new(123).unwrap()),
    );
    assert_eq!(cfg.notification_pattern_usage(id), (1, 1));
    let text = toml::to_string(&cfg).unwrap();
    let mut copy: Config = toml::from_str(&text).unwrap();
    assert_eq!(
        copy.app_settings.notification_haptics,
        cfg.app_settings.notification_haptics
    );
    let mut revised = copy.app_settings.notification_haptics.clone();
    revised.patterns[0].name = "紧急".into();
    revised.patterns[0].sequence.then[1].after_ms = DoubleGap::try_new(285).unwrap();
    copy.set_notification_haptics(revised.clone());
    let mouse = copy.notification_haptics_for("offline");
    assert_eq!(mouse.hook_feedback(&[key]), mode);
    assert_eq!(mouse.feedback("hook_complete"), mode);
    assert_eq!(mouse.pattern(id), revised.pattern(id));
    let other = copy.notification_haptics_for("other");
    assert_eq!(other.feedback("hook_complete"), Feedback::Single);
    assert_eq!(other.hook_feedback(&[key]), Feedback::Off);
    assert_eq!(copy.notification_pattern_usage(id), (1, 1));
    copy.set_notification_feedback("offline", "hook_complete", Feedback::Single);
    assert_eq!(copy.notification_pattern_usage(id), (1, 0));
    assert_eq!(
        copy.notification_haptics_for("offline")
            .feedback("hook_complete"),
        Feedback::Single
    );
}

#[test]
fn pattern_constraints_validate_whole_sequences_and_names_without_device_io() {
    let mut p = sample_pattern();
    assert!(p.sequence.playable((1 << 4) | (1 << 12)));
    assert!(!p.sequence.playable(1 << 4));
    assert_eq!(p.sequence.steps().count(), 3);
    assert_eq!(
        waveform_title_key(p.sequence.first),
        Some("alerts.wave_tap")
    );
    EffectId::try_new(32).unwrap_err();
    assert!(EffectId::try_new(31).unwrap().supported(1 << 31));
    toml::from_str::<PulseSequence>("first=32").unwrap_err();
    toml::from_str::<PulseSequence>("first=3\nthen=[{after_ms=0,effect=1}]").unwrap_err();
    let mut prefs = NotificationHaptics::default();
    assert!(!prefs.enabled(Feedback::Pattern(p.id)));
    p.sequence.then[1].after_ms = DoubleGap::try_new(900).unwrap();
    assert!(p.sequence.is_valid());
    p.sequence.then[1].after_ms = DoubleGap::try_new(901).unwrap();
    assert!(!p.sequence.is_valid());
    prefs.patterns.push(p.clone());
    let invalid = |settings: &NotificationHaptics| {
        let text = toml::to_string(settings).unwrap();
        toml::from_str::<NotificationHaptics>(&text).unwrap_err();
    };
    invalid(&prefs);
    p.sequence.then.resize(5, p.sequence.then[0]);
    p.sequence.then[1] = p.sequence.then[0];
    assert!(!p.sequence.is_valid());
    p.sequence.then.pop();
    assert!(p.sequence.is_valid());
    p.name = "Same ID".into();
    prefs.patterns = vec![sample_pattern(), p];
    invalid(&prefs);
    prefs.patterns[1].id = PatternId::new(25).unwrap();
    prefs.patterns[1].name = "  TWO TAPS AND A KNOCK  ".into();
    invalid(&prefs);
    prefs.patterns[1].name = "  ".into();
    invalid(&prefs);
}

#[test]
fn missing_pattern_ids_do_not_acquire_new_bindings_from_a_different_device() {
    let mut cfg = Config::default();
    cfg.app_settings.notification_haptics.rules[0].feedback =
        Feedback::Pattern(PatternId::new(1).unwrap());
    cfg.devices
        .entry("offline".into())
        .or_default()
        .notification_feedback = Some(
        [(
            "hook_question".to_string(),
            Feedback::Pattern(PatternId::new(2).unwrap()),
        )]
        .into(),
    );
    assert_eq!(cfg.next_notification_pattern_id().unwrap().get(), 3);
    assert_eq!(EffectId::preferred(0), None);
    assert_eq!(EffectId::preferred(0x0800_7fff).unwrap().into_inner(), 1);
    assert_eq!(EffectId::preferred(1 << 27).unwrap().into_inner(), 27);
    assert_eq!(EffectId::available(0x0800_7fff).count(), 16);
}

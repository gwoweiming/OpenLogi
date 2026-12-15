//! Haptics: a change persists the settings and writes the device through the
//! agent; the device's echo replaces what the controls show.

use super::fn_lock::drain;
use super::*;
use crate::services::ipc::{Command, ReadHaptics, SetHaptics};
use crate::state::HapticsLoad;
use openlogi_core::hid::{HapticIntensity, HapticLevels, HapticReading, HapticSettings};

fn settings(enabled: bool, intensity: u8) -> HapticSettings {
    HapticSettings {
        enabled,
        power_save: false,
        intensity: HapticIntensity::try_new(intensity).expect("in range"),
    }
}

/// The known mouse on its cable, with or without haptic feedback.
fn mouse_inventory(haptic_feedback: bool) -> DeviceInventory {
    let mut inventory = direct_inventory([0xa3, 0x93, 0xca, 0xe0]);
    inventory.paired[0]
        .capabilities
        .as_mut()
        .expect("the fixture mouse has capabilities")
        .haptic_feedback = haptic_feedback;
    inventory
}

pub(crate) fn mouse_state(
    haptic_feedback: bool,
    config: Config,
) -> (AppState, tokio::sync::mpsc::UnboundedReceiver<Command>) {
    let resolver = AssetResolver::new();
    let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
    let state = AppState::new(Sources {
        inventories: &[mouse_inventory(haptic_feedback)],
        ..Sources::in_memory(config, &resolver, commands)
    });
    (state, receiver)
}

#[test]
fn commit_haptics_persists_and_sends() {
    let (mut state, mut receiver) = mouse_state(true, Config::ephemeral());
    drain(&mut receiver);
    let record = state.current_record().expect("the mouse is selected");
    let key = record.device_key();
    let route = record.route.clone().expect("a direct route");

    let events = state.commit_haptics(settings(true, 40), true);

    assert_eq!(events, [StateEvent::HapticsChanged(key.clone())]);
    assert_eq!(
        state.config.haptics(KNOWN_MOUSE_KEY),
        Some(settings(true, 40))
    );
    let commands = drain(&mut receiver);
    let [
        Command::ReloadConfig(_),
        Command::SetHaptics(SetHaptics {
            route: written_route,
            settings: written,
            preview,
            key: written_key,
            ..
        }),
    ] = commands.as_slice()
    else {
        panic!("expected a config reload followed by one haptics write");
    };
    assert_eq!(*written_route, route);
    assert_eq!(*written, settings(true, 40));
    assert!(*preview);
    assert_eq!(*written_key, key);
}

#[test]
fn commit_haptics_is_inert_on_a_device_without_haptics() {
    let (mut state, mut receiver) = mouse_state(false, Config::ephemeral());
    drain(&mut receiver);
    assert!(!state.current_haptics_supported());

    let _ = state.commit_haptics(settings(true, 40), false);

    assert_eq!(state.config.haptics(KNOWN_MOUSE_KEY), None);
    assert!(drain(&mut receiver).is_empty());
}

#[test]
fn a_silenced_engine_silences_the_ring_toggle() {
    let mut config = Config::ephemeral();
    let (state, _receiver) = mouse_state(true, config.clone());
    assert!(!state.current_haptics_silenced(), "nothing saved");
    config.set_haptics(KNOWN_MOUSE_KEY, settings(true, 0));
    let (state, _receiver) = mouse_state(true, config.clone());
    assert!(state.current_haptics_silenced(), "zero intensity");
    config.set_haptics(KNOWN_MOUSE_KEY, settings(false, 60));
    let (state, _receiver) = mouse_state(true, config);
    assert!(state.current_haptics_silenced(), "engine off");
}

/// Answer the haptics read the state has queued. Every other read is left
/// unanswered.
pub(crate) fn answer_haptics_read(
    receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Command>,
    reading: HapticReading,
) {
    let mut answered = false;
    for command in drain(receiver) {
        if let Command::ReadHaptics(ReadHaptics { reply, .. }) = command {
            assert!(!answered, "one haptics read at a time");
            let _ = reply.send(Ok(reading));
            answered = true;
        }
    }
    assert!(answered, "the state asked the device for its haptics");
}

/// Install `state` with live swr-backed reads, as the app does, and have it
/// read the selected device.
fn install(state: AppState, cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let runtime: Arc<dyn swr_core::Runtime> = Arc::new(swr_gpui::GpuiRuntime::new(cx));
        let client = swr_core::SwrClient::builder().build(runtime.clone());
        let state = cx.new(|_| {
            let mut state = state;
            state.connect_device_reads(client, runtime);
            state
        });
        AppState::set_global(state, cx);
        AppState::load_current_device_reads(cx);
    });
    cx.run_until_parked();
}

fn shown(cx: &gpui::TestAppContext) -> Option<HapticSettings> {
    cx.read(|cx| {
        AppState::try_read(cx)
            .expect("state installed")
            .current_haptics_shown()
    })
}

#[gpui::test]
fn written_echo_replaces_shown_value(cx: &mut gpui::TestAppContext) {
    let (state, mut receiver) = mouse_state(true, Config::ephemeral());
    let key = state.current_record().expect("mouse").device_key();
    install(state, cx);
    let reading = HapticReading {
        settings: settings(true, 60),
        levels: HapticLevels::Any,
        default_intensity: 60,
    };
    answer_haptics_read(&mut receiver, reading);
    cx.run_until_parked();
    assert_eq!(shown(cx), Some(settings(true, 60)));

    // The controls show the asked-for settings at once.
    let _ = cx.update(|cx| {
        AppState::update(cx, |state, _| {
            state.commit_haptics(settings(true, 30), true)
        })
    });
    assert_eq!(shown(cx), Some(settings(true, 30)));
    let write = drain(&mut receiver)
        .into_iter()
        .find_map(|command| match command {
            Command::SetHaptics(SetHaptics { write, .. }) => Some(write),
            _ => None,
        })
        .expect("the change writes the device");

    // The device kept power save on: its echo is what the controls show.
    let echoed = HapticSettings {
        power_save: true,
        ..settings(true, 30)
    };
    let events = cx.update(|cx| {
        AppState::update(cx, |state, _| {
            state.apply_haptics_written(&key, write, Ok(echoed))
        })
    });
    assert_eq!(events, [StateEvent::HapticsChanged(key.clone())]);
    assert_eq!(shown(cx), Some(echoed));
    let load = cx.read(|cx| {
        AppState::try_read(cx)
            .expect("state installed")
            .current_haptics_load()
    });
    let HapticsLoad::Ready(kept) = load else {
        panic!("the reading stays ready");
    };
    assert_eq!(
        kept.levels,
        HapticLevels::Any,
        "the levels come from the read"
    );
}

/// The haptic mouse on a Bolt receiver slot, online or asleep.
fn mouse_on_receiver(online: bool) -> DeviceInventory {
    let mut inventory = mouse_inventory(true);
    inventory.receiver = ReceiverInfo {
        name: "Bolt Receiver".to_string(),
        vendor_id: 0x046d,
        product_id: 0xc548,
        unique_id: Some("82839805".to_string()),
    };
    inventory.paired[0].slot = 1;
    inventory.paired[0].online = online;
    inventory
}

fn refresh(cx: &mut gpui::TestAppContext, inventory: DeviceInventory) {
    cx.update(|cx| {
        AppState::update(cx, |state, _| {
            let resolver = AssetResolver::new();
            let _ = state.refresh_inventories(&[inventory], &[], &resolver, &[]);
        });
    });
    cx.run_until_parked();
}

fn reads_haptics(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Command>) -> bool {
    drain(receiver)
        .iter()
        .any(|command| matches!(command, Command::ReadHaptics(_)))
}

fn reading(settings: HapticSettings) -> HapticReading {
    HapticReading {
        settings,
        levels: HapticLevels::Any,
        default_intensity: 60,
    }
}

/// The agent writes saved haptic settings again when the mouse reconnects,
/// and answers a read only once that write has finished. The app therefore
/// reads the mouse again, and shows its answer rather than the saved
/// settings it has not confirmed.
#[gpui::test]
fn a_reconnect_reads_the_settings_the_agent_wrote(cx: &mut gpui::TestAppContext) {
    let mut config = Config::ephemeral();
    config.set_haptics(KNOWN_MOUSE_KEY, settings(true, 40));
    let resolver = AssetResolver::new();
    let (commands, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let state = AppState::new(Sources {
        inventories: &[mouse_on_receiver(true)],
        ..Sources::in_memory(config, &resolver, commands)
    });
    install(state, cx);
    // The mouse holds other settings than the saved ones, as after a write
    // it refused.
    answer_haptics_read(&mut receiver, reading(settings(true, 60)));
    cx.run_until_parked();
    assert_eq!(shown(cx), Some(settings(true, 60)));

    refresh(cx, mouse_on_receiver(false));
    refresh(cx, mouse_on_receiver(true));

    answer_haptics_read(&mut receiver, reading(settings(true, 40)));
    cx.run_until_parked();
    assert_eq!(shown(cx), Some(settings(true, 40)));
}

/// With nothing saved the agent writes no haptics on reconnect, so the mouse
/// is read again: it may have been changed while away.
#[gpui::test]
fn a_reconnect_without_saved_settings_reads_the_mouse(cx: &mut gpui::TestAppContext) {
    let resolver = AssetResolver::new();
    let (commands, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let state = AppState::new(Sources {
        inventories: &[mouse_on_receiver(true)],
        ..Sources::in_memory(Config::ephemeral(), &resolver, commands)
    });
    install(state, cx);
    answer_haptics_read(&mut receiver, reading(settings(true, 60)));
    cx.run_until_parked();

    refresh(cx, mouse_on_receiver(false));
    refresh(cx, mouse_on_receiver(true));

    assert!(reads_haptics(&mut receiver), "the mouse is read again");
}

/// Two changes in a row: the first write's answer arrives after the second
/// change, and must not bring the first settings back, or the next switch
/// would write them again.
#[gpui::test]
fn an_older_answer_does_not_undo_a_newer_change(cx: &mut gpui::TestAppContext) {
    let (state, mut receiver) = mouse_state(true, Config::ephemeral());
    let key = state.current_record().expect("mouse").device_key();
    install(state, cx);
    answer_haptics_read(&mut receiver, reading(settings(true, 60)));
    cx.run_until_parked();

    let _ = cx.update(|cx| {
        AppState::update(cx, |state, _| {
            let _ = state.commit_haptics(settings(true, 30), true);
            state.commit_haptics(settings(true, 80), true)
        })
    });
    let writes: Vec<_> = drain(&mut receiver)
        .into_iter()
        .filter_map(|command| match command {
            Command::SetHaptics(write) => Some(write),
            _ => None,
        })
        .collect();
    let [first, second] = writes.as_slice() else {
        panic!("two haptics writes");
    };
    assert_eq!(first.settings, settings(true, 30));
    assert_eq!(second.settings, settings(true, 80));

    let _ = cx.update(|cx| {
        AppState::update(cx, |state, _| {
            state.apply_haptics_written(&key, first.write, Ok(settings(true, 30)))
        })
    });
    assert_eq!(
        shown(cx),
        Some(settings(true, 80)),
        "the older answer leaves the newer change shown"
    );
}

/// A drag of one mouse's intensity slider released after the selection moved
/// to another mouse writes neither: the other mouse keeps its settings.
#[test]
fn a_release_after_the_selection_moved_leaves_the_other_device_alone() {
    let resolver = AssetResolver::new();
    let (commands, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let first = mouse_inventory(true);
    let mut second = direct_inventory([0x11, 0x22, 0x33, 0x44]);
    second.paired[0]
        .capabilities
        .as_mut()
        .expect("the fixture mouse has capabilities")
        .haptic_feedback = true;
    let mut state = AppState::new(Sources {
        inventories: &[first, second],
        ..Sources::in_memory(Config::ephemeral(), &resolver, commands)
    });
    let dragged = state.current_record().expect("a mouse").device_key();
    let other_index = (0..state.devices().len())
        .find(|index| {
            !state.devices()[*index]
                .device_key()
                .as_str()
                .eq(dragged.as_str())
        })
        .expect("a second mouse");
    let _ = state.select_device(other_index);
    let other = state.current_record().expect("the other mouse");
    let other_config_key = other
        .persistent_config_key()
        .expect("persistent")
        .to_string();
    state
        .config
        .edit(|saved| saved.set_haptics(&other_config_key, settings(true, 60)));
    drain(&mut receiver);

    let _ =
        state.commit_haptics_intensity(&dragged, HapticIntensity::try_new(25).expect("in range"));

    assert_eq!(
        state.config.haptics(&other_config_key),
        Some(settings(true, 60)),
        "the other mouse keeps its settings"
    );
    assert!(
        !drain(&mut receiver)
            .iter()
            .any(|command| matches!(command, Command::SetHaptics(_))),
        "nothing is written"
    );
}

#[cfg(target_os = "windows")]
fn install_notification_mouse(
    cx: &mut gpui::TestAppContext,
) -> (
    crate::state::DeviceKey,
    openlogi_core::hid::DeviceRoute,
    tokio::sync::mpsc::UnboundedReceiver<Command>,
) {
    use openlogi_core::config::notification_haptics::{
        BROWSERS, Feedback, NotificationRule, WECOM, presets,
    };
    let mut config = Config::ephemeral();
    config.app_settings.notification_haptics.windows = true;
    let rules = &mut config.app_settings.notification_haptics.rules;
    rules.push(NotificationRule::new("browser", BROWSERS, Feedback::Single));
    for (id, condition) in [
        ("wecom_direct", "direct"),
        ("wecom_mention", "mention"),
        ("wecom_all", "everyone"),
    ] {
        let mut rule = NotificationRule::new(id, WECOM, Feedback::Double);
        rule.preset = condition.to_owned();
        rule.filter = presets()
            .iter()
            .find(|t| t.id == condition)
            .unwrap()
            .filter
            .clone();
        rules.push(rule);
    }
    let (state, receiver) = mouse_state(true, config);
    let record = state.current_record().unwrap();
    let key = record.device_key();
    let route = record.route.clone().unwrap();
    install(state, cx);
    (key, route, receiver)
}

// SWR may enqueue unrelated inventory reads while a window redraws.
#[cfg(target_os = "windows")]
fn notification_actions(
    receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Command>,
) -> Vec<Command> {
    drain(receiver)
        .into_iter()
        .filter(|c| {
            matches!(
                c,
                Command::PreviewNotification(_)
                    | Command::ReloadConfig(_)
                    | Command::SetHaptics(_)
                    | Command::HapticWaveforms(_)
            )
        })
        .collect()
}

/// Column positions must be independent of which row is active and which
/// label its preview button is showing.
#[cfg(target_os = "windows")]
fn notification_columns(visual: &mut gpui::VisualTestContext) -> [gpui::Pixels; 3] {
    let rows = [
        (
            "notify-pattern-hook_complete",
            "notify-preview-hook_complete",
        ),
        (
            "notify-pattern-hook_question",
            "notify-preview-hook_question",
        ),
        (
            "notify-pattern-hook_approval",
            "notify-preview-hook_approval",
        ),
        ("notify-pattern-browser", "notify-preview-browser"),
        ("notify-pattern-wecom_direct", "notify-preview-wecom_direct"),
        (
            "notify-pattern-wecom_mention",
            "notify-preview-wecom_mention",
        ),
        ("notify-pattern-wecom_all", "notify-preview-wecom_all"),
    ];
    let columns = rows.map(|(mode, preview)| {
        let choice = visual
            .debug_bounds(mode)
            .unwrap_or_else(|| panic!("missing {mode}"));
        let test = visual
            .debug_bounds(preview)
            .unwrap_or_else(|| panic!("missing {preview}"));
        assert!(
            choice.right() < test.left(),
            "{preview} overlaps its mode selector"
        );
        [choice.left(), test.left(), test.right()]
    });
    for row in &columns[1..] {
        assert_eq!(row, &columns[0], "misaligned notification columns");
    }
    columns[0]
}

#[cfg(target_os = "windows")]
fn open_notification_panel(
    cx: &mut gpui::TestAppContext,
    receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Command>,
) -> gpui::VisualTestContext {
    use crate::features::haptics::HapticsPanel;
    use gpui::{AppContext as _, VisualTestContext, px, size};

    // Open a shell first, then navigate to the panel as a real user would.
    // This also keeps the initial GPUI layout off the window-creation stack.
    struct PanelHost(Option<gpui::Entity<HapticsPanel>>);
    impl gpui::Render for PanelHost {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::ParentElement as _;
            gpui::div().children(self.0.clone())
        }
    }

    let host = cx.new(|_| PanelHost(None));
    let handle = cx.open_window(size(px(900.), px(1280.)), |window, cx| {
        gpui_kit::component::Root::new(host.clone(), window, cx)
    });
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    cx.run_until_parked();
    answer_haptics_read(receiver, reading(settings(true, 45)));
    cx.run_until_parked();
    host.update(cx, |view, cx| {
        view.0 = Some(cx.new(HapticsPanel::new));
        cx.notify();
    });
    cx.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn notification_rules_and_sources_share_the_haptics_tab(cx: &mut gpui::TestAppContext) {
    use crate::services::i18n::LOCALE_LOCK;
    use gpui::px;
    use openlogi_core::config::UiScale;
    let _guard = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::theme::register_builtin_themes(cx);
    });
    let (_, _, mut receiver) = install_notification_mouse(cx);
    let mut visual = open_notification_panel(cx, &mut receiver);
    visual.update(|window, cx| {
        crate::ui::theme::apply_scale(window, UiScale::ExtraLarge);
        window.draw(cx).clear(cx);
    });
    let pages = [
        "notification-events",
        "manage-notifications",
        "pattern-library",
        "notification-inputs",
    ];
    let toolbar = |ui: &mut gpui::VisualTestContext| {
        pages.map(|name| {
            ui.debug_bounds(name)
                .unwrap_or_else(|| panic!("missing {name}"))
        })
    };
    let original = toolbar(&mut visual);
    for pair in original.windows(2) {
        assert_eq!(pair[0].top(), pair[1].top());
        assert!(pair[0].right() <= pair[1].left());
    }
    for page in [0, 2, 1, 3, 0] {
        click_notification(&mut visual, pages[page]);
        assert_eq!(toolbar(&mut visual), original, "navigation moved");
        for (i, id) in [
            "notify-preview-browser",
            "rule-edit-browser",
            "pattern-new",
            "notification-sources",
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(
                visual.debug_bounds(id).is_some(),
                i == page,
                "unexpected content {id} on {page}"
            );
        }
        if page == 1 {
            assert!(
                visual.debug_bounds("rule-edit-toast_input").is_some(),
                "inactive routes are still editable"
            );
            assert!(visual.debug_bounds("rule-edit-hook_approval").is_some());
            assert!(visual.debug_bounds("rule-more-browser").is_some());
            assert!(visual.debug_bounds("rule-delete-browser").is_none());
        } else if page == 2 {
            let first = visual.debug_bounds("pattern-test-Single").unwrap();
            let second = visual.debug_bounds("pattern-test-Double").unwrap();
            assert_eq!(first.left(), second.left());
            assert_eq!(first.right(), second.right());
            assert!(visual.debug_bounds("notification-double-gap").is_some());
        } else if page == 3 {
            for id in [
                "add-hook-source",
                "edit-hook-codex",
                "route-codex-Hooks",
                "notification-privacy",
                "notification-windows-control",
            ] {
                let rect = visual
                    .debug_bounds(id)
                    .unwrap_or_else(|| panic!("missing {id}"));
                assert!(
                    rect.size.width > px(0.) && rect.right() <= px(900.),
                    "{id} {rect:?}"
                );
            }
            click_notification(&mut visual, "windows-groups");
            assert!(visual.debug_bounds("add-windows-group").is_some());
            assert!(
                visual
                    .debug_bounds("notification-windows-control")
                    .is_none()
            );
            assert!(visual.debug_bounds("edit-hook-codex").is_none());
            click_notification(&mut visual, "windows-groups-back");
            assert!(
                visual
                    .debug_bounds("notification-windows-control")
                    .is_some()
            );
        }
    }
    assert!(visual.debug_bounds("notify-preview-toast_input").is_none());
    assert_eq!(visual.update(|_, cx| cx.windows().len()), 1);
    assert!(notification_actions(&mut receiver).is_empty());
    rust_i18n::set_locale("en");
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn notification_rule_list_is_compact_and_aligned_at_the_device_card_width(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::{px, size};
    let _locale = crate::services::i18n::LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::theme::register_builtin_themes(cx);
    });
    let (_, _, mut receiver) = install_notification_mouse(cx);
    let mut ui = open_notification_panel(cx, &mut receiver);
    ui.simulate_resize(size(px(680.), px(750.)));
    ui.update(|window, cx| window.draw(cx).clear(cx));
    let events = ui.debug_bounds("notification-events").unwrap();
    click_notification(&mut ui, "manage-notifications");
    let mut last = events.bottom();
    let mut edge = None;
    macro_rules! coordinates {
        ($id:literal) => {
            (
                concat!("rule-row-", $id),
                concat!("rule-edit-", $id),
                concat!("rule-more-", $id),
            )
        };
    }
    for (id, edit, actions) in [
        coordinates!("hook_complete"),
        coordinates!("hook_question"),
        coordinates!("hook_approval"),
        coordinates!("toast_input"),
        coordinates!("toast_complete"),
        coordinates!("browser"),
        coordinates!("wecom_direct"),
        coordinates!("wecom_mention"),
        coordinates!("wecom_all"),
    ] {
        let row = ui.debug_bounds(id).expect("one row per rule");
        let pen = ui.debug_bounds(edit).unwrap();
        let more = ui.debug_bounds(actions).unwrap();
        assert!(
            row.top() > last && row.bottom() <= px(750.),
            "row {id} {row:?}"
        );
        assert!(pen.right() < more.left() && more.right() <= row.right());
        let columns = (pen.left(), more.left());
        assert_eq!(*edge.get_or_insert(columns), columns);
        last = row.bottom();
    }
    click_notification(&mut ui, "notification-events");
    assert_eq!(events, ui.debug_bounds("notification-events").unwrap());
    assert!(notification_actions(&mut receiver).is_empty());
    rust_i18n::set_locale("en");
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn notification_gap_edits_only_the_pair_timing(cx: &mut gpui::TestAppContext) {
    use crate::services::i18n::LOCALE_LOCK;
    use openlogi_core::config::notification_haptics::DoubleGap;
    let _guard = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::theme::register_builtin_themes(cx);
    });
    let (key, _, mut receiver) = install_notification_mouse(cx);
    let mut ui = open_notification_panel(cx, &mut receiver);
    let settings = |ui: &mut gpui::VisualTestContext| {
        ui.update(|_, cx| {
            AppState::try_read(cx)
                .unwrap()
                .device_notifications(&key)
                .unwrap()
        })
    };
    let mut before = settings(&mut ui);
    assert_eq!(before.double_gap_ms.into_inner(), 160);
    assert!(ui.debug_bounds("notification-double-gap").is_none());
    click_notification(&mut ui, "pattern-library");
    click_notification(&mut ui, "notification-double-gap");
    click_notification(&mut ui, "interval-value");
    ui.simulate_keystrokes("ctrl-a");
    ui.simulate_input("0");
    click_notification(&mut ui, "dialog-save");
    assert!(ui.debug_bounds("interval-error").is_some());
    assert_eq!(settings(&mut ui), before);
    click_notification(&mut ui, "interval-value");
    ui.simulate_keystrokes("ctrl-a");
    ui.simulate_input("135");
    click_notification(&mut ui, "dialog-save");
    before.double_gap_ms = DoubleGap::try_new(135).unwrap();
    assert_eq!(settings(&mut ui), before);
    let actions = notification_actions(&mut receiver);
    assert!(matches!(actions.as_slice(), [Command::ReloadConfig(_)]));
    rust_i18n::set_locale("en");
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn notification_choices_and_previews_use_the_selected_mouse(cx: &mut gpui::TestAppContext) {
    use crate::services::i18n::LOCALE_LOCK;
    use gpui::{VisualTestContext, px, size};
    use openlogi_core::config::notification_haptics::Feedback;
    use openlogi_ipc::HapticPattern;

    let _guard = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::theme::register_builtin_themes(cx);
    });
    let (key, route, mut receiver) = install_notification_mouse(cx);
    let mut visual = open_notification_panel(cx, &mut receiver);
    let click = click_notification;
    let mode = |visual: &mut VisualTestContext| {
        visual.update(|_, cx| {
            AppState::try_read(cx)
                .unwrap()
                .device_notifications(&key)
                .unwrap()
                .feedback("browser")
        })
    };
    let columns = notification_columns(&mut visual);
    assert_eq!(mode(&mut visual), Feedback::Single);
    select_response(
        &mut visual,
        "notify-pattern-browser",
        "down down down enter",
    );
    assert_eq!(mode(&mut visual), Feedback::Double);
    assert_eq!(notification_columns(&mut visual), columns);
    assert!(
        notification_actions(&mut receiver)
            .iter()
            .any(|c| matches!(c, Command::ReloadConfig(_)))
    );
    click(&mut visual, "notify-preview-browser");
    assert_eq!(notification_columns(&mut visual), columns, "in flight");
    let mut commands = notification_actions(&mut receiver);
    assert_eq!(commands.len(), 1);
    let Command::PreviewNotification(request) = commands.remove(0) else {
        panic!("expected preview")
    };
    assert_eq!(request.route, route);
    assert_eq!(request.pattern, HapticPattern::Double);
    request.reply.send(true).unwrap();
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(notification_columns(&mut visual), columns, "acknowledged");
    visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(3));
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(notification_columns(&mut visual), columns, "back to idle");
    select_response(&mut visual, "notify-pattern-browser", "down enter");
    assert_eq!(mode(&mut visual), Feedback::Off);
    notification_actions(&mut receiver);
    click(&mut visual, "notify-preview-browser");
    assert!(notification_actions(&mut receiver).is_empty());
    click(&mut visual, "notify-reset-browser");
    assert_eq!(mode(&mut visual), Feedback::Single);
    assert_eq!(notification_columns(&mut visual), columns);
    visual.simulate_resize(size(px(410.), px(1100.)));
    visual.update(|window, cx| {
        crate::ui::theme::apply_scale(window, openlogi_core::config::UiScale::ExtraLarge);
        window.draw(cx).clear(cx);
    });
    let narrow = notification_columns(&mut visual);
    assert!(narrow[0] >= px(0.) && narrow[2] <= px(410.));
    click(&mut visual, "notify-preview-browser");
    assert_eq!(notification_columns(&mut visual), narrow, "narrow preview");
    let actions = notification_actions(&mut receiver);
    let request = actions
        .into_iter()
        .find_map(|command| match command {
            Command::PreviewNotification(request) => Some(request),
            _ => None,
        })
        .expect("narrow preview");
    request.reply.send(true).unwrap();
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        notification_columns(&mut visual),
        narrow,
        "narrow acknowledgement"
    );
    rust_i18n::set_locale("en");
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn notification_preview_respects_silence(cx: &mut gpui::TestAppContext) {
    let (state, mut receiver) = mouse_state(true, Config::ephemeral());
    let key = state.current_record().unwrap().device_key();
    install(state, cx);
    answer_haptics_read(&mut receiver, reading(settings(true, 0)));
    cx.run_until_parked();
    assert!(
        cx.read(|cx| AppState::try_read(cx)
            .unwrap()
            .preview_notification(&key, "hook_complete"))
            .is_none()
    );
    assert!(notification_actions(&mut receiver).is_empty());
}

#[cfg(target_os = "windows")]
fn select_response(visual: &mut gpui::VisualTestContext, id: &'static str, keys: &str) {
    click_notification(visual, id);
    visual.simulate_keystrokes(keys);
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
}

#[cfg(target_os = "windows")]
fn click_notification(visual: &mut gpui::VisualTestContext, id: &'static str) {
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::none());
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
}

#[cfg(target_os = "windows")]
fn enter_test_filters(visual: &mut gpui::VisualTestContext) {
    click_notification(visual, "rule-add-clause");
    click_notification(visual, "clause-value-0");
    visual.simulate_input("Failed，超时");
    click_notification(visual, "rule-add-clause");
    let before = visual.debug_bounds("clause-value-1").expect("second value");
    select_response(visual, "clause-op-1", "down down enter");
    assert_eq!(visual.debug_bounds("clause-value-1").unwrap(), before);
    click_notification(visual, "clause-value-1");
    visual.simulate_input("test");
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn notification_editor_adds_edits_and_tests_an_arbitrary_application(
    cx: &mut gpui::TestAppContext,
) {
    use crate::services::i18n::LOCALE_LOCK;
    use gpui::VisualTestContext;
    use openlogi_core::config::notification_haptics::Feedback;
    use openlogi_ipc::HapticPattern;
    let _guard = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::theme::register_builtin_themes(cx);
    });
    let (key, route, mut receiver) = install_notification_mouse(cx);
    let mut visual = open_notification_panel(cx, &mut receiver);
    let rules = |visual: &mut VisualTestContext| {
        visual.update(|_, cx| {
            AppState::try_read(cx)
                .unwrap()
                .app_settings()
                .notification_haptics
                .rules
                .clone()
        })
    };
    let before = rules(&mut visual);
    let columns = notification_columns(&mut visual);
    notification_actions(&mut receiver);
    click_notification(&mut visual, "add-notification-rule");
    click_notification(&mut visual, "dialog-save");
    assert!(visual.debug_bounds("rule-error").is_some());
    click_notification(&mut visual, "rule-manual");
    click_notification(&mut visual, "rule-app");
    visual.simulate_input("Build Monitor");
    enter_test_filters(&mut visual);
    select_response(&mut visual, "rule-pattern", "down down down enter");
    assert_eq!(rules(&mut visual), before);
    assert!(notification_actions(&mut receiver).is_empty());
    click_notification(&mut visual, "dialog-save");
    assert!(visual.debug_bounds("notification-rule-editor").is_none());
    let saved = rules(&mut visual);
    assert_eq!(&saved[1..], before);
    let rule = &saved[0];
    assert_eq!(rule.app, "Build Monitor");
    assert_eq!(rule.filter.clauses[0].value, "Failed，超时");
    assert_eq!(rule.filter.clauses[1].value, "test");
    assert_eq!(
        rule.filter.clauses[1].op,
        openlogi_core::config::notification_haptics::Operator::Excludes
    );
    assert_eq!(rule.feedback, Feedback::Double);
    assert_eq!(rule.id, "rule_1");
    assert_eq!(
        visual.debug_bounds("notify-pattern-rule_1").unwrap().left(),
        columns[0]
    );
    assert_eq!(notification_columns(&mut visual), columns);
    assert!(
        notification_actions(&mut receiver)
            .iter()
            .any(|c| matches!(c, Command::ReloadConfig(_)))
    );
    click_notification(&mut visual, "notify-preview-rule_1");
    let commands = notification_actions(&mut receiver);
    let req = commands
        .into_iter()
        .find_map(|c| match c {
            Command::PreviewNotification(req) => Some(req),
            _ => None,
        })
        .expect("new rule preview");
    assert_eq!(req.route, route);
    assert_eq!(req.pattern, HapticPattern::Double);
    req.reply.send(true).unwrap();
    visual.run_until_parked();
    select_response(&mut visual, "notify-pattern-rule_1", "down down enter");
    click_notification(&mut visual, "notify-edit-rule_1");
    click_notification(&mut visual, "rule-name");
    visual.simulate_input("Build failure");
    click_notification(&mut visual, "dialog-save");
    let edited = rules(&mut visual);
    assert_eq!(edited[0].id, rule.id);
    assert_eq!(edited[0].label, "Build failure");
    assert_eq!(edited[0].app, rule.app);
    assert_eq!(edited[0].feedback, Feedback::Double);
    let active = visual.update(|_, cx| {
        AppState::try_read(cx)
            .unwrap()
            .device_notifications(&key)
            .unwrap()
    });
    assert_eq!(active.feedback(&rule.id), Feedback::Single);
    click_notification(&mut visual, "notify-edit-rule_1");
    select_response(&mut visual, "rule-pattern", "down enter");
    click_notification(&mut visual, "dialog-cancel");
    assert_eq!(rules(&mut visual), edited);
    rust_i18n::set_locale("en");
}

#[cfg(target_os = "windows")]
mod patterns;

//! Exercise the rendered editor, keyboard menus and the actual IPC request
//! types. Simulate only the hardware replies and persisted profile.
use super::{
    AppState, Command, click_notification, install_notification_mouse, notification_actions,
    open_notification_panel,
};
use crate::services::i18n::LOCALE_LOCK;
use crate::state::DeviceKey;
use gpui::{TestAppContext, VisualTestContext, px, size};
use openlogi_core::config::notification_haptics::{Feedback, NotificationHaptics, PulseSequence};
use openlogi_core::hid::DeviceRoute;
use openlogi_ipc::HapticPattern;

const MASK: u32 = (1 << 1) | (1 << 4) | (1 << 12);

struct Panel {
    ui: VisualTestContext,
    key: DeviceKey,
    route: DeviceRoute,
    receiver: tokio::sync::mpsc::UnboundedReceiver<Command>,
}

impl Panel {
    fn open(cx: &mut TestAppContext) -> Self {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::ui::theme::register_builtin_themes(cx);
        });
        let (key, route, mut receiver) = install_notification_mouse(cx);
        let ui = open_notification_panel(cx, &mut receiver);
        let mut panel = Self {
            ui,
            key,
            route,
            receiver,
        };
        panel.click("pattern-library");
        panel
    }

    fn settings(&mut self) -> NotificationHaptics {
        self.ui.update(|_, cx| {
            AppState::try_read(cx)
                .unwrap()
                .device_notifications(&self.key)
                .unwrap()
        })
    }

    fn actions(&mut self) -> Vec<Command> {
        notification_actions(&mut self.receiver)
    }

    fn click(&mut self, id: &'static str) {
        click_notification(&mut self.ui, id);
    }
    fn refresh(&mut self) {
        self.ui.run_until_parked();
        self.ui.update(|window, cx| window.draw(cx).clear(cx));
    }
    fn fill(&mut self, id: &'static str, value: &str) {
        self.click(id);
        self.ui.simulate_keystrokes("ctrl-a");
        self.ui.simulate_input(value);
    }
    fn choose_last(&mut self, id: &'static str) {
        self.click(id);
        self.ui.simulate_keystrokes("up enter");
        self.refresh();
    }
    fn answer(&mut self, mask: Option<u32>) {
        let reads = self.actions();
        assert_eq!(
            reads.len(),
            1,
            "opening the editor should only read the mask"
        );
        let Command::HapticWaveforms(query) = reads.into_iter().next().unwrap() else {
            panic!("waveform query expected")
        };
        assert_eq!(query.route, self.route);
        query.reply.send(mask).unwrap();
        self.refresh();
    }
    fn try_pattern(&mut self, id: &'static str) -> PulseSequence {
        self.click(id);
        let mut commands = self.actions();
        assert_eq!(commands.len(), 1);
        let Command::PreviewNotification(test) = commands.pop().unwrap() else {
            panic!("preview expected")
        };
        assert_eq!(test.route, self.route);
        let HapticPattern::Custom(draft) = test.pattern else {
            panic!("custom pattern expected")
        };
        self.click(id);
        assert!(self.actions().is_empty());
        test.reply.send(true).unwrap();
        self.refresh();
        draft
    }

    fn save_draft(&mut self) {
        let initial = self.settings();
        self.click("pattern-new");
        self.answer(None);
        assert!(self.ui.debug_bounds("pattern-add").is_none());
        self.click("pattern-retry");
        self.answer(Some(MASK));
        self.click("dialog-save");
        assert!(self.ui.debug_bounds("pattern-error").is_some());
        self.fill("pattern-name", "Urgent");
        self.click("pattern-add");
        self.click("pattern-add");
        self.fill("pattern-gap-2", "900");
        self.click("dialog-save");
        assert!(
            self.ui.debug_bounds("pattern-editor").is_some(),
            "160+900 must be rejected"
        );
        assert_eq!(self.settings(), initial);
        self.fill("pattern-gap-2", "305");
        self.choose_last("pattern-effect-2");
        let draft = self.try_pattern("pattern-preview");
        assert_eq!(effects(&draft), [(0, 1), (160, 1), (305, 12)]);
        assert_eq!(self.settings(), initial);
        self.click("dialog-save");
        assert!(self.ui.debug_bounds("pattern-editor").is_none());
        let saved = self.settings();
        assert_eq!(saved.patterns.len(), 1);
        assert_eq!(saved.rules, initial.rules);
        assert_eq!(saved.patterns[0].sequence, draft);
        assert!(matches!(
            self.actions().as_slice(),
            [Command::ReloadConfig(_)]
        ));
        assert_eq!(self.try_pattern("pattern-test-1"), draft);
        assert_eq!(self.settings(), saved);
    }
}
fn effects(sequence: &PulseSequence) -> Vec<(u16, u8)> {
    sequence
        .steps()
        .map(|(ms, w)| (ms, w.into_inner()))
        .collect()
}

#[gpui::test]
fn notification_pattern_editor_previews_saves_and_reuses_across_channels(cx: &mut TestAppContext) {
    let _guard = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    let mut panel = Panel::open(cx);
    panel.save_draft();
    let id = panel.settings().patterns[0].id;
    let choice = Feedback::Pattern(id);
    panel.choose_last("notify-pattern-browser");
    assert_eq!(panel.settings().feedback("browser"), choice);
    panel.click("notify-edit-hook_question");
    panel.choose_last("rule-pattern");
    panel.click("dialog-save");
    let bound = panel.settings();
    assert_eq!(bound.feedback("hook_question"), choice);
    assert_eq!(
        panel.ui.update(|_, cx| AppState::try_read(cx)
            .unwrap()
            .notification_pattern_usage(id)),
        (1, 1)
    );
    assert!(matches!(
        panel.actions().as_slice(),
        [Command::ReloadConfig(_), Command::ReloadConfig(_)]
    ));
    panel.click("pattern-delete-1");
    assert_eq!(panel.settings(), bound);
    panel.click("pattern-edit-1");
    panel.answer(Some(MASK));
    panel.click("pattern-remove-0");
    panel.click("dialog-cancel");
    assert_eq!(panel.settings(), bound);
    assert!(panel.actions().is_empty());
    panel.click("pattern-edit-1");
    panel.answer(Some(MASK));
    panel.fill("pattern-name", "紧急提醒");
    panel.click("pattern-remove-0");
    panel.click("dialog-save");
    let updated = panel.settings();
    assert_eq!(updated.pattern(id).unwrap().name, "紧急提醒");
    assert_eq!(updated.rules, bound.rules);
    assert!(matches!(
        panel.actions().as_slice(),
        [Command::ReloadConfig(_)]
    ));
    let edited = panel.try_pattern("notify-preview-browser");
    assert_eq!(effects(&edited), [(0, 1), (305, 12)]);
    panel.click("notify-reset-browser");
    assert_eq!(panel.settings().feedback("browser"), Feedback::Single);
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn notification_pattern_editor_rejects_duplicates_caps_steps_and_respects_column_widths(
    cx: &mut TestAppContext,
) {
    let _guard = LOCALE_LOCK.lock().unwrap();
    rust_i18n::set_locale("zh-CN");
    let mut panel = Panel::open(cx);
    panel.click("pattern-new");
    panel.answer(Some(1 << 27));
    panel.fill(
        "pattern-name",
        "A very long notification pattern name that cannot fit in a button",
    );
    for _ in 0..5 {
        panel.click("pattern-add");
    }
    let draft = panel.try_pattern("pattern-preview");
    assert_eq!(
        effects(&draft),
        [(0, 27), (160, 27), (160, 27), (160, 27), (160, 27)]
    );
    panel.click("dialog-save");
    let saved = panel.settings();
    assert_eq!(saved.patterns.len(), 1);
    assert!(matches!(
        panel.actions().as_slice(),
        [Command::ReloadConfig(_)]
    ));
    panel.click("pattern-new");
    panel.answer(Some(MASK));
    panel.fill("pattern-name", &saved.patterns[0].name.to_lowercase());
    panel.click("dialog-save");
    assert!(panel.ui.debug_bounds("pattern-error").is_some());
    panel.click("dialog-cancel");
    panel.click("pattern-edit-1");
    panel.answer(Some(MASK));
    panel.click("pattern-preview");
    panel.click("dialog-save");
    assert!(panel.ui.debug_bounds("pattern-editor").is_some());
    assert!(panel.actions().is_empty());
    panel.click("dialog-cancel");
    assert_eq!(panel.settings(), saved);
    panel.choose_last("notify-pattern-browser");
    panel.ui.simulate_resize(size(px(410.), px(1480.)));
    panel.ui.update(|window, cx| {
        crate::ui::theme::apply_scale(window, openlogi_core::config::UiScale::ExtraLarge);
        window.draw(cx).clear(cx);
    });
    let mut columns = None;
    for (picker, test) in [
        ("notify-pattern-browser", "notify-preview-browser"),
        (
            "notify-pattern-hook_question",
            "notify-preview-hook_question",
        ),
        ("notify-pattern-wecom_all", "notify-preview-wecom_all"),
    ] {
        let dropdown = panel.ui.debug_bounds(picker).unwrap();
        let button = panel.ui.debug_bounds(test).unwrap();
        assert!(
            dropdown.left() >= px(0.)
                && dropdown.right() < button.left()
                && button.right() <= px(410.)
        );
        let positions = (dropdown.left(), button.left(), button.right());
        assert_eq!(*columns.get_or_insert(positions), positions);
    }
    rust_i18n::set_locale("en");
}

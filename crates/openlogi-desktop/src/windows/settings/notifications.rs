//! App-wide notification feedback, kept separate from the device's physical settings.
use super::{
    App, AppState, Button, Icon, SettingField, SettingGroup, SettingItem, SettingPage, SharedString,
};
use gpui::InteractiveElement as _;
use openlogi_core::config::notification_haptics::{
    CodexSource, Feedback, NotificationHaptics as Rules,
};

fn current(cx: &App) -> Rules {
    AppState::try_read(cx).map_or_default(|s| s.app_settings().notification_haptics.clone())
}

fn commit(cx: &mut App, edit: impl FnOnce(&mut Rules)) {
    AppState::apply(cx, move |state| state.commit_notification_haptics(edit));
}

fn feedback(
    title: SharedString,
    get: fn(&Rules) -> Feedback,
    set: fn(&mut Rules, Feedback),
) -> SettingItem {
    SettingItem::new(
        title,
        SettingField::dropdown(
            vec![
                ("off".into(), tr!("alerts.off")),
                ("single".into(), tr!("alerts.single")),
                ("double".into(), tr!("alerts.double")),
            ],
            move |cx| {
                match get(&current(cx)) {
                    Feedback::Off => "off",
                    Feedback::Single => "single",
                    Feedback::Double => "double",
                }
                .into()
            },
            move |value, cx| {
                commit(cx, |r| {
                    set(
                        r,
                        match value.as_ref() {
                            "single" => Feedback::Single,
                            "double" => Feedback::Double,
                            _ => Feedback::Off,
                        },
                    );
                });
            },
        ),
    )
}

fn text(title: SharedString, get: fn(&mut Rules) -> &mut String) -> SettingItem {
    SettingItem::new(
        title,
        SettingField::input(
            move |cx| get(&mut current(cx)).clone().into(),
            move |value, cx| commit(cx, |r| *get(r) = value.to_string()),
        ),
    )
}

fn codex_item() -> SettingItem {
    SettingItem::new(
        "Codex",
        SettingField::dropdown(
            vec![
                ("hooks".into(), tr!("alerts.hooks")),
                ("windows".into(), tr!("alerts.system")),
                ("off".into(), tr!("alerts.off")),
            ],
            |cx| {
                match current(cx).codex {
                    CodexSource::Hooks => "hooks",
                    CodexSource::Windows => "windows",
                    CodexSource::Off => "off",
                }
                .into()
            },
            |value, cx| {
                commit(cx, |r| {
                    r.codex = match value.as_ref() {
                        "hooks" => CodexSource::Hooks,
                        "windows" => CodexSource::Windows,
                        _ => CodexSource::Off,
                    };
                    if r.codex == CodexSource::Windows {
                        r.windows = true;
                    }
                });
            },
        ),
    )
    .description(tr!("alerts.codex_hint"))
}

pub(super) fn page() -> SettingPage {
    let source = SettingGroup::new()
        .item(codex_item())
        .item(
            SettingItem::new(
                tr!("alerts.listen"),
                SettingField::switch(
                    |cx| current(cx).windows,
                    |enabled, cx| commit(cx, |r| r.windows = enabled),
                ),
            )
            .description(tr!("alerts.privacy")),
        )
        .item(
            SettingItem::new(
                tr!("alerts.access"),
                SettingField::render(|_, _, _| {
                    Button::new("notification-privacy")
                        .debug_selector(|| "notification-privacy".into())
                        .outline()
                        .label(tr!("alerts.open_settings"))
                        .on_click(|_, _, cx| cx.open_url("ms-settings:privacy-notifications"))
                }),
            )
            .description(tr!("alerts.quiet")),
        );
    let apps = SettingGroup::new()
        .title(tr!("alerts.allowed"))
        .description(tr!("alerts.explicit"))
        .item(feedback(
            tr!("alerts.browser"),
            |r| r.browser,
            |r, v| r.browser = v,
        ))
        .item(
            text(tr!("alerts.browser_keywords"), |r| &mut r.browser_keywords)
                .description(tr!("alerts.filter_hint")),
        )
        .item(feedback(
            tr!("alerts.wecom_direct"),
            |r| r.wecom_direct,
            |r, v| r.wecom_direct = v,
        ))
        .item(feedback(
            tr!("alerts.wecom_mention"),
            |r| r.wecom_mention,
            |r, v| r.wecom_mention = v,
        ))
        .item(feedback(
            tr!("alerts.wecom_all"),
            |r| r.wecom_all,
            |r, v| r.wecom_all = v,
        ))
        .item(feedback(
            tr!("alerts.wechat"),
            |r| r.wechat,
            |r, v| r.wechat = v,
        ))
        .item(feedback(
            tr!("alerts.outlook"),
            |r| r.outlook,
            |r, v| r.outlook = v,
        ));
    let extra = SettingGroup::new()
        .title(tr!("alerts.extra"))
        .description(tr!("alerts.extra_hint"))
        .item(text(tr!("alerts.app"), |r| &mut r.app))
        .item(
            text(tr!("alerts.keywords"), |r| &mut r.keywords)
                .description(tr!("alerts.filter_hint")),
        )
        .item(feedback(
            tr!("alerts.pattern"),
            |r| r.custom,
            |r, v| r.custom = v,
        ));
    SettingPage::new(tr!("alerts.title"))
        .icon(Icon::empty().path("action-icons/bell.svg"))
        .resettable(false)
        .group(source)
        .group(apps)
        .group(extra)
}

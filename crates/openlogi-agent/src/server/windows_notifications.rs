//! Windows toast integration. Hold no notification text across await points.
//! Use an event as a wakeup, with bounded reconciliation for missed callbacks.
mod policy;

use super::{AgentServer, haptic_notification};
use openlogi_core::config::notification_haptics::NotificationHaptics;
use openlogi_ipc::HapticPattern;
use policy::Cooldown;
use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    Management::{
        UserNotificationListener as Listener, UserNotificationListenerAccessStatus as Access,
    },
    NotificationKinds, ToastNotificationManager, ToastNotificationMode, UserNotification,
    UserNotificationChangedEventArgs,
};
use windows::Win32::UI::Shell::{QUNS_ACCEPTS_NOTIFICATIONS, SHQueryUserNotificationState};

const RESCAN: Duration = Duration::from_secs(3);

/// Windows focus assist, presentation, screen lock, games and full-screen windows.
pub(super) fn interruptible() -> bool {
    #[expect(
        unsafe_code,
        reason = "read the shell's notification state without changing it"
    )]
    // SAFETY: the projection allocates the out parameter and returns an owned enum.
    let available = unsafe { SHQueryUserNotificationState() };
    available == Ok(QUNS_ACCEPTS_NOTIFICATIONS)
        && ToastNotificationManager::GetDefault()
            .and_then(|m| m.NotificationMode())
            .is_ok_and(|m| m == ToastNotificationMode::Unrestricted)
}

fn now_ticks() -> i64 {
    // WinRT DateTime uses 100 ns ticks since 1601.
    let ticks = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() / 100);
    i64::try_from(ticks).unwrap_or_default() + 116_444_736_000_000_000
}

/// Suppress pre-existing notifications, repeated snapshots and late alerts after sleep.
struct Seen {
    since: i64,
    recent: HashSet<(u32, i64)>,
}

impl Seen {
    fn new(since: i64) -> Self {
        Self {
            since,
            recent: HashSet::new(),
        }
    }
    fn fresh(&mut self, id: u32, created: i64, now: i64) -> bool {
        created > self.since
            && (0..=50_000_000).contains(&(now.saturating_sub(created)))
            && self.recent.insert((id, created))
    }
}

struct Subscription {
    api: Listener,
    wake: std::sync::Arc<Notify>,
    token: Option<i64>,
    seen: Seen,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            let _ = self.api.RemoveNotificationChanged(token);
        }
    }
}

impl Subscription {
    fn start() -> Option<Self> {
        let api = Listener::Current().ok()?;
        if api.GetAccessStatus().ok()? != Access::Allowed {
            return None;
        }
        let seen = Seen::new(now_ticks());
        let wake = std::sync::Arc::new(Notify::new());
        let sender = wake.clone();
        let handler =
            TypedEventHandler::<Listener, UserNotificationChangedEventArgs>::new(move |_, _| {
                sender.notify_one();
                Ok(())
            });
        let token = api.NotificationChanged(&handler).ok();
        Some(Self {
            api,
            wake,
            token,
            seen,
        })
    }

    async fn scan(
        &mut self,
        rules: &NotificationHaptics,
        gate: &mut Cooldown,
    ) -> Option<Vec<HapticPattern>> {
        if self.api.GetAccessStatus().ok()? != Access::Allowed {
            return None;
        }
        let toasts = self
            .api
            .GetNotificationsAsync(NotificationKinds::Toast)
            .ok()?
            .await
            .ok()?;
        let now = now_ticks();
        self.seen
            .recent
            .retain(|(_, t)| now.saturating_sub(*t) <= 50_000_000);
        let mut patterns = Vec::new();
        for item in toasts {
            let (Ok(id), Ok(when)) = (item.Id(), item.CreationTime()) else {
                continue;
            };
            if !self.seen.fresh(id, when.UniversalTime, now) || !interruptible() {
                continue;
            }
            if let Some((app, pattern)) = classify(&item, rules)
                && gate.admit(app, Instant::now(), rules.sources.windows_cooldown_secs)
            {
                patterns.push(pattern);
            }
        }
        Some(patterns)
    }
}

fn classify(
    item: &UserNotification,
    rules: &NotificationHaptics,
) -> Option<(String, HapticPattern)> {
    let app = item.AppInfo().ok()?;
    let id = app.AppUserModelId().unwrap_or_default().to_string_lossy();
    let name = app
        .DisplayInfo()
        .and_then(|d| d.DisplayName())
        .unwrap_or_default()
        .to_string_lossy();
    let source = policy::source(&id, &name, rules)?;
    let mut text = String::new();
    if source.needs_text() {
        let binding = item
            .Notification()
            .ok()?
            .Visual()
            .ok()?
            .GetBinding(&"ToastGeneric".into())
            .ok()?;
        for field in binding.GetTextElements().ok()? {
            text.push_str(&field.Text().ok()?.to_string_lossy());
            text.push('\n');
        }
    }
    let pattern = source.pattern(&text)?;
    Some((
        if id.is_empty() { name } else { id }.to_ascii_lowercase(),
        pattern,
    ))
}

/// Start after the agent boots. Never request permission from a background thread.
pub(crate) async fn run(server: AgentServer) {
    let mut gate = Cooldown::default();
    let mut listener: Option<Subscription> = None;
    loop {
        let Some(destination) = haptic_notification::destination(&server)
            .await
            .filter(|(_, rules)| rules.listens())
        else {
            listener = None;
            sleep(Duration::from_secs(1)).await;
            continue;
        };
        if listener.is_none() {
            listener = Subscription::start();
        }
        let Some(sub) = listener.as_mut() else {
            sleep(RESCAN).await;
            continue;
        };
        // Some unpackaged Windows builds grant reads but do not expose callbacks.
        let interval = if sub.token.is_some() {
            RESCAN
        } else {
            Duration::from_millis(1100)
        };
        let _ = timeout(interval, sub.wake.notified()).await;
        if haptic_notification::destination(&server).await.as_ref() != Some(&destination) {
            listener = None;
            continue;
        }
        let Ok(Some(patterns)) = timeout(RESCAN, sub.scan(&destination.1, &mut gate)).await else {
            listener = None;
            sleep(RESCAN).await;
            continue;
        };
        // Never build up a queue of alerts while the mouse is busy.
        for pattern in patterns.into_iter().take(2) {
            if haptic_notification::destination(&server).await.as_ref() != Some(&destination)
                || !interruptible()
            {
                break;
            }
            let _ = haptic_notification::notify_on(&server, destination.0.clone(), pattern).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_new_notices_and_distinct_updates_are_admitted() {
        let mut seen = Seen::new(200);
        assert!(!seen.fresh(1, 199, 201));
        assert!(seen.fresh(1, 201, 202));
        assert!(!seen.fresh(1, 201, 203));
        assert!(seen.fresh(1, 203, 203));
        assert!(!seen.fresh(2, 204, 60_000_204));
        assert!(!seen.fresh(3, 250, 240));
    }

    #[tokio::test]
    #[ignore = "post a fresh Windows notification from the selected test app within 20 seconds"]
    async fn application_toast_smoke() {
        use openlogi_core::config::notification_haptics::{BROWSERS, Feedback, NotificationRule};
        let mut listener = Subscription::start().expect("Windows notification permission");
        let mut gate = Cooldown::default();
        let app = std::env::var("OPENLOGI_TEST_TOAST_APP").unwrap_or_else(|_| BROWSERS.to_owned());
        let mut rule = NotificationRule::new("test", &app, Feedback::Single);
        if let Ok(term) = std::env::var("OPENLOGI_TEST_TOAST_TERM") {
            use openlogi_core::config::notification_haptics::{Clause, Operator};
            rule.filter
                .clauses
                .push(Clause::new("text", Operator::Contains, &term));
        }
        let rules = NotificationHaptics {
            windows: true,
            rules: vec![rule],
            ..Default::default()
        };
        assert!(
            interruptible(),
            "Windows is currently silencing notifications"
        );
        timeout(Duration::from_secs(20), async {
            loop {
                sleep(Duration::from_millis(1100)).await;
                let patterns = listener
                    .scan(&rules, &mut gate)
                    .await
                    .expect("enumerate notifications");
                if patterns.contains(&HapticPattern::Single) {
                    return;
                }
            }
        })
        .await
        .expect("no matching Windows toast");
    }

    // No emitter or device here. Verify the WinRT text projection and the
    // configured conditions even while Windows has paused all notifications.
    #[tokio::test]
    #[ignore = "requires an isolated, silent Windows test toast with a unique marker"]
    async fn silent_sample_classification() {
        use openlogi_core::config::notification_haptics::{
            Clause, Feedback, NotificationRule, Operator,
        };
        let app = std::env::var("OPENLOGI_TEST_TOAST_APP").unwrap();
        let term = std::env::var("OPENLOGI_TEST_TOAST_TERM").unwrap();
        assert!(!app.is_empty() && !term.is_empty());
        let mut listener = Subscription::start().expect("notification access");
        let mut rule = NotificationRule::new("silent_sample", &app, Feedback::Double);
        rule.filter.clauses = vec![
            Clause::new("title", Operator::Equals, "OpenLogi"),
            Clause::new("body", Operator::Contains, &term),
        ];
        let mut rules = NotificationHaptics {
            windows: true,
            rules: vec![rule],
            ..Default::default()
        };
        timeout(Duration::from_secs(20), async {
            loop {
                sleep(Duration::from_millis(550)).await;
                let snapshot = listener
                    .api
                    .GetNotificationsAsync(NotificationKinds::Toast)
                    .unwrap()
                    .await
                    .unwrap();
                for item in snapshot {
                    let (Ok(id), Ok(when)) = (item.Id(), item.CreationTime()) else {
                        continue;
                    };
                    if !listener.seen.fresh(id, when.UniversalTime, now_ticks()) {
                        continue;
                    }
                    let Some((_, pattern)) = classify(&item, &rules) else {
                        continue;
                    };
                    assert_eq!(pattern, HapticPattern::Double);
                    // The random term is in the body, not the title.
                    rules.rules[0].filter.clauses[1].field = "title".into();
                    assert!(classify(&item, &rules).is_none());
                    return;
                }
            }
        })
        .await
        .expect("no matching local sample");
    }

    #[tokio::test]
    #[ignore = "requires a signed-in Windows desktop and notification access"]
    async fn windows_listener_smoke() {
        let listener = Subscription::start().expect("Windows notification permission");
        let _snapshot = listener
            .api
            .GetNotificationsAsync(NotificationKinds::Toast)
            .unwrap()
            .await
            .unwrap();
        println!(
            "Listener authorized. Change callback registered: {}. Shell available: {}",
            listener.token.is_some(),
            interruptible()
        );
    }
}

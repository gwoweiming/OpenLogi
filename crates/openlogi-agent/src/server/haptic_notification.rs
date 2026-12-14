//! The motor may already have played on a missing reply. Do not retry
//! above the device layer or queue a late notification.

use std::time::{Duration, Instant};

use openlogi_core::config::notification_haptics::NotificationHaptics;
use openlogi_hid::{DeviceRoute, HapticWaveform, HidppOperation};
use openlogi_ipc::{
    AgentSnapshot, HapticNotificationError as Error, HapticPattern, InventoryHealth,
};
use tokio::sync::Mutex;
use tokio::time::{sleep, timeout};

use super::{AgentServer, HapticBreaker, PLAY_BUDGET, PlayOutcome};

fn target(snapshot: &AgentSnapshot) -> Result<DeviceRoute, Error> {
    if snapshot.status.inventory != InventoryHealth::Ready {
        return Err(Error::Unavailable);
    }
    let paired = snapshot.inventory.iter().flat_map(|inventory| {
        inventory.paired.iter().filter_map(move |device| {
            if device.online && device.capabilities.is_some_and(|c| c.haptic_feedback) {
                DeviceRoute::for_slot(inventory, device.slot)
            } else {
                None
            }
        })
    });
    let standalone = snapshot
        .standalone
        .iter()
        .filter(|device| device.online && device.capabilities.is_some_and(|c| c.haptic_feedback))
        .map(openlogi_core::device::StandaloneDevice::route);
    let mut routes = paired.chain(standalone);
    let route = routes.next().ok_or(Error::Unavailable)?;
    if routes.next().is_some() {
        return Err(Error::Ambiguous);
    }
    Ok(route)
}

pub(super) async fn destination(
    server: &AgentServer,
) -> Option<(DeviceRoute, NotificationHaptics)> {
    let route = target(&server.observable.snapshot()).ok()?;
    let rules = server
        .orchestrator
        .lock()
        .await
        .notification_haptics(&route)?;
    Some((route, rules))
}

/// Intersect device support with effects the driver knows how to play.
/// Reading capabilities must not depend on the motor being enabled.
pub(super) async fn waveforms(server: &AgentServer, route: &DeviceRoute) -> Result<u32, Error> {
    let mask = server
        .shared
        .device(route)
        .run(HidppOperation::ReadHaptics, |channel| async move {
            openlogi_hid::haptic_waveforms_on(&channel).await
        })
        .await
        .map_err(|_| Error::Unavailable)?;
    let known = (0..32u8)
        .filter(|id| HapticWaveform::try_from(*id).is_ok())
        .fold(0u32, |mask, id| mask | (1u32 << id));
    Ok(mask & known)
}

pub(super) async fn notify(server: &AgentServer, pattern: HapticPattern) -> Result<(), Error> {
    let route = target(&server.observable.snapshot())?;
    notify_on(server, route, pattern).await
}

pub(super) async fn notify_on(
    server: &AgentServer,
    route: DeviceRoute,
    pattern: HapticPattern,
) -> Result<(), Error> {
    // Snapshot once for the entire pair. Never keep a configuration or
    // device lock across the pause, and leave single-pulse calls unchanged.
    let gap = if pattern == HapticPattern::Double {
        server.orchestrator.lock().await.notification_double_gap()
    } else {
        Duration::ZERO
    };
    let route = &route;
    sequence(
        &server.notification_breaker,
        pattern,
        gap,
        waveforms(server, route),
        |waveform| async move {
            if server.ring_haptics.sessions().paused || server.action_ring.is_showing() {
                return Err(Error::Busy);
            }
            // A disconnect during the gap must not send a later pulse to
            // whichever other mouse happens to be online now.
            if target(&server.observable.snapshot())? != *route {
                return Err(Error::Unavailable);
            }
            let sent = server
                .shared
                .device(route)
                .run(HidppOperation::PlayHaptic, |channel| async move {
                    openlogi_hid::play_notification_on(&channel, waveform, || {
                        !server.ring_haptics.sessions().paused
                            && !server.action_ring.is_showing()
                            && target(&server.observable.snapshot()).as_ref() == Ok(route)
                    })
                    .await
                })
                .await
                .map_err(|error| {
                    tracing::debug!(%error,"haptic notification failed");
                    Error::Failed
                })?;
            if sent { Ok(()) } else { Err(Error::Busy) }
        },
    )
    .await
}

async fn sequence<F: Future<Output = Result<(), Error>>>(
    gate: &Mutex<HapticBreaker>,
    pattern: HapticPattern,
    gap: Duration,
    capabilities: impl Future<Output = Result<u32, Error>>,
    play: impl Fn(HapticWaveform) -> F,
) -> Result<(), Error> {
    // The gate spans the sequence, but each play releases the device's transport
    // turn before sleeping. Ring feedback has its own failure budget.
    let mut breaker = gate.try_lock().map_err(|_| Error::Busy)?;
    if !breaker.allows(Instant::now()) {
        return Err(Error::Busy);
    }
    let result = timeout(PLAY_BUDGET, async {
        match pattern {
            HapticPattern::Tick => play(HapticWaveform::SubtleCollision).await,
            HapticPattern::Single => play(HapticWaveform::DampStateChange).await,
            HapticPattern::Double => {
                play(HapticWaveform::DampStateChange).await?;
                sleep(gap).await;
                play(HapticWaveform::DampStateChange).await
            }
            HapticPattern::Custom(steps) => {
                // Validate everything before playing even the first pulse.
                // Built-ins do not pay for an extra capability exchange.
                if !steps.is_valid() || !steps.playable(capabilities.await?) {
                    return Err(Error::Unavailable);
                }
                let commands = steps
                    .steps()
                    .map(|(ms, id)| {
                        let effect = HapticWaveform::try_from(id.into_inner())
                            .map_err(|_| Error::Unavailable)?;
                        Ok((Duration::from_millis(u64::from(ms)), effect))
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                for (pause, effect) in commands {
                    if !pause.is_zero() {
                        sleep(pause).await;
                    }
                    play(effect).await?;
                }
                Ok(())
            }
        }
    })
    .await
    .unwrap_or(Err(Error::Failed));
    let outcome = match result {
        Ok(()) => PlayOutcome::Played,
        Err(Error::Failed) => PlayOutcome::Failed,
        Err(_) => PlayOutcome::Skipped,
    };
    breaker.record(outcome, Instant::now());
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use openlogi_core::config::notification_haptics::{
        DoubleGap, EffectId, NextPulse, PulseSequence,
    };

    fn example() -> PulseSequence {
        PulseSequence {
            first: EffectId::try_new(4).unwrap(),
            then: [(85, 4), (270, 1)]
                .map(|(ms, id)| NextPulse {
                    after_ms: DoubleGap::try_new(ms).unwrap(),
                    effect: EffectId::try_new(id).unwrap(),
                })
                .to_vec(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn custom_effects_wait_from_the_last_ack_and_use_each_own_gap() {
        let sent = std::cell::RefCell::new(Vec::new());
        let start = tokio::time::Instant::now();
        let log = &sent;
        sequence(
            &Mutex::default(),
            HapticPattern::Custom(example()),
            Duration::ZERO,
            ready(Ok(0x12)),
            |wave| async move {
                log.borrow_mut()
                    .push((start.elapsed().as_millis(), u8::from(wave)));
                sleep(Duration::from_millis(15)).await;
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(sent.into_inner(), [(0, 4), (100, 4), (385, 1)]);
    }

    #[tokio::test(start_paused = true)]
    async fn custom_preflight_never_sends_an_unsupported_prefix_or_plays_after_a_refusal() {
        let mut long = example();
        long.then[1].after_ms = DoubleGap::try_new(999).unwrap();
        let mut unknown = example();
        unknown.then[1].effect = EffectId::try_new(31).unwrap();
        for (steps, mask) in [(example(), 0x10), (long, u32::MAX), (unknown, u32::MAX)] {
            let result = sequence(
                &Mutex::default(),
                HapticPattern::Custom(steps),
                Duration::ZERO,
                ready(Ok(mask)),
                |_| -> std::future::Ready<Result<(), Error>> {
                    panic!("must preflight before playing")
                },
            )
            .await;
            assert_eq!(result, Err(Error::Unavailable));
        }
        let count = Cell::new(0);
        let result = sequence(
            &Mutex::default(),
            HapticPattern::Custom(example()),
            Duration::ZERO,
            ready(Ok(0x12)),
            |_| {
                count.set(count.get() + 1);
                ready(if count.get() == 2 {
                    Err(Error::Busy)
                } else {
                    Ok(())
                })
            },
        )
        .await;
        assert_eq!(result, Err(Error::Busy));
        assert_eq!(count.get(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn double_gap_begins_after_the_first_ack_and_uses_the_saved_value() {
        for ms in [1, 125, 160, 265, 1000] {
            let gap = DoubleGap::try_new(ms).unwrap().duration();
            let ack = Duration::from_millis(17);
            let start = tokio::time::Instant::now();
            let sent = Cell::new(0);
            sequence(
                &Mutex::default(),
                HapticPattern::Double,
                gap,
                pending(),
                |_| async {
                    if sent.get() == 1 {
                        assert_eq!(start.elapsed(), ack + gap);
                    }
                    sent.set(sent.get() + 1);
                    sleep(ack).await;
                    Ok(())
                },
            )
            .await
            .unwrap();
            assert_eq!(sent.get(), 2);
            assert_eq!(start.elapsed(), ack + gap + ack);
        }
    }
    use openlogi_agent_core::observable::ObservableState;
    use openlogi_core::device::{
        Capabilities, DeviceInventory, DeviceKind, PairedDevice, ReceiverInfo,
    };
    use std::cell::Cell;
    use std::future::{pending, ready};

    #[test]
    fn requires_one_online_advertised_target_and_a_complete_scan() {
        let mut snapshot = ObservableState::new("test".into()).snapshot();
        let mouse = PairedDevice {
            slot: 1,
            codename: None,
            wpid: None,
            kind: DeviceKind::Mouse,
            online: true,
            battery: None,
            model_info: None,
            capabilities: Some(Capabilities::from_feature_ids(&[0x19b0])),
            settings_revision: 0,
            hidpp10: false,
        };
        snapshot.inventory.push(DeviceInventory {
            receiver: ReceiverInfo {
                name: "Test receiver".into(),
                vendor_id: 0x046d,
                product_id: 0xc548,
                unique_id: Some("test-receiver".into()),
            },
            paired: vec![mouse.clone()],
        });
        snapshot.status.inventory = InventoryHealth::Scanning;
        assert_eq!(target(&snapshot), Err(Error::Unavailable));
        snapshot.status.inventory = InventoryHealth::Ready;
        let route = target(&snapshot).unwrap();
        snapshot.inventory[0]
            .paired
            .push(PairedDevice { slot: 2, ..mouse });
        assert_eq!(target(&snapshot), Err(Error::Ambiguous));
        snapshot.inventory[0].paired[1].online = false;
        assert_eq!(target(&snapshot), Ok(route));
        snapshot.inventory[0].paired[0].capabilities = Some(Capabilities::default());
        assert_eq!(target(&snapshot), Err(Error::Unavailable));
    }

    #[tokio::test(start_paused = true)]
    async fn stops_at_the_first_refusal_and_reports_a_missed_second_pulse() {
        for (pattern, first, second, expected, calls) in [
            (HapticPattern::Single, Ok(()), Err(Error::Failed), Ok(()), 1),
            (
                HapticPattern::Double,
                Err(Error::Failed),
                Ok(()),
                Err(Error::Failed),
                1,
            ),
            (
                HapticPattern::Double,
                Ok(()),
                Err(Error::Busy),
                Err(Error::Busy),
                2,
            ),
            (HapticPattern::Double, Ok(()), Ok(()), Ok(()), 2),
        ] {
            let sent = Cell::new(0);
            let start = tokio::time::Instant::now();
            let gap = DoubleGap::default().duration();
            let result = sequence(&Mutex::default(), pattern, gap, pending(), |_| {
                sent.set(sent.get() + 1);
                ready(if sent.get() == 1 { first } else { second })
            })
            .await;
            assert_eq!(result, expected);
            assert_eq!(sent.get(), calls);
            assert_eq!(
                start.elapsed(),
                if calls == 2 { gap } else { Duration::ZERO }
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_notifications_never_queue_and_the_budget_is_bounded() {
        let gate = Mutex::default();
        let (slow, concurrent) = tokio::join!(
            biased;
            sequence(&gate, HapticPattern::Double, DoubleGap::default().duration(), pending(), |_| pending()),
            sequence(&gate, HapticPattern::Single, Duration::ZERO, pending(), |_| ready(Ok(()))),
        );
        assert_eq!(slow, Err(Error::Failed));
        assert_eq!(concurrent, Err(Error::Busy));
        sequence(
            &gate,
            HapticPattern::Single,
            Duration::ZERO,
            pending(),
            |_| ready(Ok(())),
        )
        .await
        .unwrap();
    }
}

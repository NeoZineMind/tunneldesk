use crate::model::BehaviorSettings;
use crate::state::AppState;
use crate::tunnel::Probe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime};
#[cfg(feature = "tauri-ui")]
use tauri::Manager;
#[cfg(feature = "tauri-ui")]
use tauri_plugin_notification::NotificationExt;
use tokio::sync::Notify;
use tokio::task::JoinSet;

static INTERVAL: AtomicU64 = AtomicU64::new(60);
static ALERT: AtomicBool = AtomicBool::new(true);
static WAKE: Notify = Notify::const_new();

pub fn configure(behavior: &BehaviorSettings) {
    let seconds = behavior.health_interval;
    ALERT.store(behavior.health_notifications, Relaxed);
    INTERVAL.store(
        if seconds == 0 {
            0
        } else {
            seconds.clamp(15, 3600)
        },
        Relaxed,
    );
}

#[cfg(feature = "tauri-ui")]
#[tauri::command]
pub fn network_restored() {
    WAKE.notify_one();
}

fn snapshot(state: &AppState) -> Vec<Probe> {
    let Ok(runtimes) = state.tunnels.lock() else {
        return Vec::new();
    };
    runtimes.values().flat_map(|r| r.probes()).collect()
}

fn due(interval: u64, elapsed: Duration, since_tick: Duration, network_change: bool) -> bool {
    interval > 0 && (elapsed.as_secs() >= interval || since_tick.as_secs() >= 10 || network_change)
}

#[cfg(feature = "tauri-ui")]
pub async fn run(app: tauri::AppHandle) {
    let state = app.state::<AppState>();
    watch(&state, |alerts| {
        let result = app
            .notification()
            .builder()
            .title("TunnelDesk 连接异常")
            .body(format!(
                "{alerts} 个服务连续 3 次检测失败，请打开诊断查看详情。"
            ))
            .show();
        if let Err(error) = result {
            tracing::warn!("Desktop notification failed: {error}");
        }
    })
    .await;
}

pub async fn watch(state: &AppState, notify: impl Fn(usize)) {
    let mut last = SystemTime::now();
    let mut tick = last;
    loop {
        let change = tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(3)) => false,
            _ = WAKE.notified() => true,
        };
        let time = SystemTime::now();
        let elapsed = time.duration_since(last).unwrap_or(Duration::MAX);
        let gap = time.duration_since(tick).unwrap_or(Duration::MAX);
        tick = time;
        if !due(INTERVAL.load(Relaxed), elapsed, gap, change) {
            continue;
        }
        let mut pending = snapshot(state).into_iter();
        let mut tasks = JoinSet::new();
        let mut alerts = 0;
        while INTERVAL.load(Relaxed) > 0 {
            while tasks.len() < 8 {
                let Some(probe) = pending.next() else { break };
                tasks.spawn(async move { probe.run().await });
            }
            match tasks.join_next().await {
                Some(Ok(Ok((_, true)))) => alerts += 1,
                None => break,
                _ => {}
            }
        }
        if alerts > 0 && ALERT.load(Relaxed) {
            notify(alerts);
        }
        tick = SystemTime::now();
        last = tick;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interval_suspend_and_network_trigger_respect_disabled_state() {
        let small = Duration::from_secs(3);
        assert!(!due(60, small, small, false));
        assert!(due(60, Duration::from_secs(60), small, false));
        assert!(due(600, small, Duration::from_secs(90), false));
        assert!(due(60, small, small, true));
        assert!(!due(0, Duration::MAX, Duration::MAX, true));
    }
}

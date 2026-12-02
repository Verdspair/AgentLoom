use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

const DEFAULT_CHANNEL_CAPACITY: usize = 256;
const MAX_HISTORY_EVENTS: usize = 1024;
const MAX_DEDUP_KEYS: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoomEventKind {
    CaptureCommitted,
    ObjectReady,
    CheckpointPublished,
    HandoffUpdated,
    SnapshotCreated,
    ConflictForked,
    ApplyQueued,
    ApplyCompleted,
    CleanupCompleted,
    ConfigChanged,
    PeerStatusChanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoomEvent {
    pub seq: u64,
    pub event_id: String,
    pub kind: LoomEventKind,
    pub workspace_id: Option<String>,
    pub scope: Option<String>,
    pub reason: String,
    pub timestamp: DateTime<Utc>,
    pub rebuilding: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationLevel {
    Silent,
    ConflictsOnly,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerAction {
    RefreshProjection,
    RequestLocalSync,
    QueueDailyReport,
    EmitNotification,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerRule {
    pub id: String,
    pub enabled: bool,
    pub event_kind: LoomEventKind,
    pub action: TriggerAction,
    pub min_interval_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerDispatch {
    pub rule_id: String,
    pub event_seq: u64,
    pub event_id: String,
    pub action: TriggerAction,
    pub workspace_id: Option<String>,
    pub reason: String,
}

#[derive(Default)]
struct BusState {
    history: VecDeque<LoomEvent>,
    dedup_order: VecDeque<String>,
    dedup_set: HashMap<String, u64>,
}

#[derive(Clone)]
pub struct EventBus {
    sender: broadcast::Sender<LoomEvent>,
    seq: Arc<AtomicU64>,
    state: Arc<Mutex<BusState>>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(DEFAULT_CHANNEL_CAPACITY)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(16));
        Self {
            sender,
            seq: Arc::new(AtomicU64::new(0)),
            state: Arc::new(Mutex::new(BusState::default())),
        }
    }

    pub fn publish(
        &self,
        kind: LoomEventKind,
        workspace_id: Option<String>,
        scope: Option<String>,
        reason: impl Into<String>,
        rebuilding: bool,
    ) -> LoomEvent {
        let event_id = format!("evt-{}", Uuid::new_v4());
        self.publish_with_id(event_id, kind, workspace_id, scope, reason, rebuilding)
            .expect("unique event id")
    }

    pub fn publish_with_id(
        &self,
        event_id: impl Into<String>,
        kind: LoomEventKind,
        workspace_id: Option<String>,
        scope: Option<String>,
        reason: impl Into<String>,
        rebuilding: bool,
    ) -> Option<LoomEvent> {
        let event_id = event_id.into();
        let mut guard = self.state.lock().expect("event bus mutex poisoned");
        if guard.dedup_set.contains_key(&event_id) {
            return None;
        }
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let event = LoomEvent {
            seq,
            event_id: event_id.clone(),
            kind,
            workspace_id,
            scope,
            reason: sanitize_reason(&reason.into()),
            timestamp: Utc::now(),
            rebuilding,
        };
        guard.dedup_set.insert(event_id.clone(), seq);
        guard.dedup_order.push_back(event_id);
        while guard.dedup_order.len() > MAX_DEDUP_KEYS {
            if let Some(old) = guard.dedup_order.pop_front() {
                guard.dedup_set.remove(&old);
            }
        }
        guard.history.push_back(event.clone());
        while guard.history.len() > MAX_HISTORY_EVENTS {
            guard.history.pop_front();
        }
        drop(guard);
        let _ = self.sender.send(event.clone());
        Some(event)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LoomEvent> {
        self.sender.subscribe()
    }

    pub fn events_since(&self, after_seq: u64) -> Vec<LoomEvent> {
        let guard = self.state.lock().expect("event bus mutex poisoned");
        guard
            .history
            .iter()
            .filter(|evt| evt.seq > after_seq)
            .cloned()
            .collect()
    }

    pub fn latest_seq(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }
}

pub struct TriggerEngine {
    rules: Vec<TriggerRule>,
    notification_level: NotificationLevel,
    last_fired: HashMap<String, Instant>,
    seen_event_ids: VecDeque<String>,
}

impl TriggerEngine {
    pub fn new(rules: Vec<TriggerRule>, notification_level: NotificationLevel) -> Self {
        Self {
            rules,
            notification_level,
            last_fired: HashMap::new(),
            seen_event_ids: VecDeque::new(),
        }
    }

    pub fn set_notification_level(&mut self, level: NotificationLevel) {
        self.notification_level = level;
    }

    pub fn rules(&self) -> &[TriggerRule] {
        &self.rules
    }

    pub fn evaluate(&mut self, event: &LoomEvent) -> Vec<TriggerDispatch> {
        self.evaluate_at(event, Instant::now())
    }

    pub fn evaluate_at(&mut self, event: &LoomEvent, now: Instant) -> Vec<TriggerDispatch> {
        if event.rebuilding {
            return Vec::new();
        }
        if self.seen_event_ids.iter().any(|id| id == &event.event_id) {
            return Vec::new();
        }
        self.seen_event_ids.push_back(event.event_id.clone());
        while self.seen_event_ids.len() > MAX_DEDUP_KEYS {
            self.seen_event_ids.pop_front();
        }
        let mut dispatches = Vec::new();
        for rule in &self.rules {
            if !rule.enabled || rule.event_kind != event.kind {
                continue;
            }
            if rule.action == TriggerAction::EmitNotification && !self.should_notify(event.kind) {
                continue;
            }
            let min_interval = Duration::from_millis(rule.min_interval_ms);
            if let Some(prev) = self.last_fired.get(&rule.id)
                && now.saturating_duration_since(*prev) < min_interval
            {
                continue;
            }
            self.last_fired.insert(rule.id.clone(), now);
            dispatches.push(TriggerDispatch {
                rule_id: rule.id.clone(),
                event_seq: event.seq,
                event_id: event.event_id.clone(),
                action: rule.action,
                workspace_id: event.workspace_id.clone(),
                reason: event.reason.clone(),
            });
        }
        dispatches
    }

    fn should_notify(&self, kind: LoomEventKind) -> bool {
        match self.notification_level {
            NotificationLevel::Silent => false,
            NotificationLevel::ConflictsOnly => matches!(kind, LoomEventKind::ConflictForked),
            NotificationLevel::All => true,
        }
    }
}

fn sanitize_reason(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !ch.is_control() || *ch == ' ')
        .take(256)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bus_deduplicates_event_ids_and_tracks_sequence() {
        let bus = EventBus::new(32);
        let first = bus
            .publish_with_id(
                "evt-fixed-1",
                LoomEventKind::CaptureCommitted,
                Some("demo-app".into()),
                Some("demo-cli".into()),
                "captured 3 records",
                false,
            )
            .expect("first event");
        assert_eq!(first.seq, 1);
        assert!(
            bus.publish_with_id(
                "evt-fixed-1",
                LoomEventKind::CaptureCommitted,
                Some("demo-app".into()),
                Some("demo-cli".into()),
                "duplicate",
                false,
            )
            .is_none()
        );
        let second = bus.publish(
            LoomEventKind::ConflictForked,
            Some("demo-app".into()),
            None,
            "fork retained",
            false,
        );
        assert_eq!(second.seq, 2);
        assert_eq!(bus.events_since(1).len(), 1);
        assert_eq!(bus.latest_seq(), 2);
    }

    #[test]
    fn trigger_engine_skips_rebuilding_and_enforces_notification_level_and_throttle() {
        let rules = vec![
            TriggerRule {
                id: "notify-any".into(),
                enabled: true,
                event_kind: LoomEventKind::ApplyCompleted,
                action: TriggerAction::EmitNotification,
                min_interval_ms: 5_000,
            },
            TriggerRule {
                id: "notify-fork".into(),
                enabled: true,
                event_kind: LoomEventKind::ConflictForked,
                action: TriggerAction::EmitNotification,
                min_interval_ms: 5_000,
            },
            TriggerRule {
                id: "report-refresh".into(),
                enabled: true,
                event_kind: LoomEventKind::ApplyCompleted,
                action: TriggerAction::QueueDailyReport,
                min_interval_ms: 5_000,
            },
        ];
        let mut engine = TriggerEngine::new(rules, NotificationLevel::ConflictsOnly);
        let bus = EventBus::new(16);
        let t0 = Instant::now();

        let rebuild_evt = bus.publish(
            LoomEventKind::ConflictForked,
            Some("demo-app".into()),
            None,
            "rebuilding history",
            true,
        );
        assert!(engine.evaluate_at(&rebuild_evt, t0).is_empty());

        let apply_evt = bus.publish(
            LoomEventKind::ApplyCompleted,
            Some("demo-app".into()),
            None,
            "applied",
            false,
        );
        let out = engine.evaluate_at(&apply_evt, t0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].action, TriggerAction::QueueDailyReport);

        let apply_evt2 = bus.publish(
            LoomEventKind::ApplyCompleted,
            Some("demo-app".into()),
            None,
            "applied again too soon",
            false,
        );
        assert!(
            engine
                .evaluate_at(&apply_evt2, t0 + Duration::from_secs(1))
                .is_empty()
        );

        let fork_evt = bus.publish(
            LoomEventKind::ConflictForked,
            Some("demo-app".into()),
            None,
            "forked",
            false,
        );
        let fork_out = engine.evaluate_at(&fork_evt, t0 + Duration::from_secs(2));
        assert_eq!(fork_out.len(), 1);
        assert_eq!(fork_out[0].action, TriggerAction::EmitNotification);
    }
}

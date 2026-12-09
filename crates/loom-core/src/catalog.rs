use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::policy::{
    CatalogSummaryApp, CatalogSummaryResponse, CatalogSummarySession, CatalogSummaryWorkspace,
    is_standalone_workspace_id,
};
use crate::uhl::{UhlBatch, format_utc_millis};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub record_id: String,
    pub kind: String,
    pub workspace_id: String,
    pub checkpoint_ref: String,
    pub adapter_id: String,
    pub device_id: String,
    pub summary: String,
    #[serde(default)]
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineItem {
    pub event_id: String,
    pub workspace_id: String,
    pub device_id: String,
    pub adapter_id: String,
    pub kind: String,
    pub summary: String,
    pub observed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyProgressReport {
    pub date: String,
    pub workspace_filter: Option<String>,
    pub total_events: usize,
    pub items: Vec<TimelineItem>,
    pub unsynced_gaps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageFootprint {
    pub device_id: String,
    pub workspace_id: String,
    pub adapter_id: String,
    pub category: String,
    pub item_id: String,
    pub bytes: u64,
    pub protected_reason: Option<String>,
    pub stale: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPreview {
    pub retain_snapshots: usize,
    pub reclaimable_bytes: u64,
    pub protected_bytes: u64,
    pub reclaimable_items: Vec<StorageFootprint>,
    pub protected_items: Vec<StorageFootprint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchPublishMeta {
    pub adapter_id: String,
    pub device_id: String,
    pub published_at: DateTime<Utc>,
}

pub struct CatalogIndex {
    conn: Connection,
}

impl CatalogIndex {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let index = Self { conn };
        index.init_schema()?;
        Ok(index)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let index = Self { conn };
        index.init_schema()?;
        Ok(index)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS uhl_batches (
                 workspace_id TEXT NOT NULL,
                 checkpoint_ref TEXT NOT NULL,
                 adapter_id TEXT NOT NULL,
                 device_id TEXT NOT NULL,
                 published_at TEXT NOT NULL,
                 PRIMARY KEY (workspace_id, checkpoint_ref)
             );
             CREATE TABLE IF NOT EXISTS uhl_records (
                 record_id TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 workspace_id TEXT NOT NULL,
                 checkpoint_ref TEXT NOT NULL,
                 adapter_id TEXT NOT NULL,
                 device_id TEXT NOT NULL,
                 summary TEXT NOT NULL,
                 payload_json TEXT NOT NULL,
                 PRIMARY KEY (workspace_id, checkpoint_ref, kind, record_id)
             );
             CREATE INDEX IF NOT EXISTS idx_uhl_records_record_id ON uhl_records(record_id);
             CREATE INDEX IF NOT EXISTS idx_uhl_records_checkpoint_ref ON uhl_records(checkpoint_ref);
             CREATE INDEX IF NOT EXISTS idx_uhl_records_session_ref ON uhl_records(json_extract(payload_json, '$.sessionRef'));
             CREATE VIRTUAL TABLE IF NOT EXISTS sessions_fts USING fts5(
                 record_id UNINDEXED,
                 kind UNINDEXED,
                 workspace_id,
                 checkpoint_ref UNINDEXED,
                 adapter_id,
                 device_id,
                 summary
             );
             CREATE TABLE IF NOT EXISTS timeline_events (
                 event_id TEXT PRIMARY KEY,
                 workspace_id TEXT NOT NULL,
                 device_id TEXT NOT NULL,
                 adapter_id TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 summary TEXT NOT NULL,
                 observed_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS unsynced_gaps (
                 gap_id TEXT PRIMARY KEY,
                 workspace_id TEXT NOT NULL,
                 description TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS storage_footprints (
                 item_id TEXT PRIMARY KEY,
                 device_id TEXT NOT NULL,
                 workspace_id TEXT NOT NULL,
                 adapter_id TEXT NOT NULL,
                 category TEXT NOT NULL,
                 bytes INTEGER NOT NULL,
                 protected_reason TEXT,
                 stale INTEGER NOT NULL DEFAULT 0,
                 updated_at TEXT NOT NULL
             );",
        )?;
        Ok(())
    }

    pub fn publish_uhl_batch(&mut self, batch: &UhlBatch, meta: &BatchPublishMeta) -> Result<()> {
        batch.validate()?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO uhl_batches (workspace_id, checkpoint_ref, adapter_id, device_id, published_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                batch.workspace_id,
                batch.checkpoint_ref,
                meta.adapter_id,
                meta.device_id,
                format_utc_millis(meta.published_at),
            ],
        )?;
        tx.execute(
            "DELETE FROM uhl_records WHERE workspace_id = ?1 AND checkpoint_ref = ?2",
            params![batch.workspace_id, batch.checkpoint_ref],
        )?;
        tx.execute(
            "DELETE FROM sessions_fts WHERE workspace_id = ?1 AND checkpoint_ref = ?2",
            params![batch.workspace_id, batch.checkpoint_ref],
        )?;

        for rec in &batch.records {
            let record_id = rec
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| CoreError::InvalidInput("missing record id".into()))?;
            let kind = rec
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| CoreError::InvalidInput("missing record kind".into()))?;
            let summary = extract_record_summary(rec);
            let payload_json = serde_jcs::to_string(rec)
                .map_err(|err| CoreError::InvalidInput(format!("jcs failed: {err}")))?;
            tx.execute(
                "INSERT INTO uhl_records (record_id, kind, workspace_id, checkpoint_ref, adapter_id, device_id, summary, payload_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    record_id,
                    kind,
                    batch.workspace_id,
                    batch.checkpoint_ref,
                    meta.adapter_id,
                    meta.device_id,
                    summary,
                    payload_json,
                ],
            )?;
            tx.execute(
                "INSERT INTO sessions_fts (record_id, kind, workspace_id, checkpoint_ref, adapter_id, device_id, summary)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    record_id,
                    kind,
                    batch.workspace_id,
                    batch.checkpoint_ref,
                    meta.adapter_id,
                    meta.device_id,
                    summary,
                ],
            )?;
        }

        let event_id = format!("batch:{}:{}", batch.workspace_id, batch.checkpoint_ref);
        tx.execute(
            "INSERT OR REPLACE INTO timeline_events (event_id, workspace_id, device_id, adapter_id, kind, summary, observed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                event_id,
                batch.workspace_id,
                meta.device_id,
                meta.adapter_id,
                "checkpoint_published",
                format!("Published {} UHL records for {}", batch.records.len(), batch.checkpoint_ref),
                format_utc_millis(meta.published_at),
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_uhl_record(
        &self,
        workspace_id: &str,
        checkpoint_ref: &str,
        kind: &str,
        record_id: &str,
    ) -> Result<Option<Value>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT payload_json FROM uhl_records WHERE workspace_id = ?1 AND checkpoint_ref = ?2 AND kind = ?3 AND record_id = ?4",
                params![workspace_id, checkpoint_ref, kind, record_id],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }

    pub fn list_uhl_records(
        &self,
        workspace_id: &str,
        checkpoint_ref: &str,
        kind_filter: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<Value>> {
        let limit = limit.clamp(1, 100) as i64;
        let offset = offset as i64;
        let mut records = Vec::new();
        if let Some(kind) = kind_filter {
            let mut stmt = self.conn.prepare(
                "SELECT payload_json FROM uhl_records
                 WHERE workspace_id = ?1 AND checkpoint_ref = ?2 AND kind = ?3
                 ORDER BY kind ASC, record_id ASC
                 LIMIT ?4 OFFSET ?5",
            )?;
            let rows = stmt.query_map(
                params![workspace_id, checkpoint_ref, kind, limit, offset],
                |row| row.get::<_, String>(0),
            )?;
            for row in rows {
                records.push(serde_json::from_str(&row?)?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT payload_json FROM uhl_records
                 WHERE workspace_id = ?1 AND checkpoint_ref = ?2
                 ORDER BY kind ASC, record_id ASC
                 LIMIT ?3 OFFSET ?4",
            )?;
            let rows = stmt.query_map(
                params![workspace_id, checkpoint_ref, limit, offset],
                |row| row.get::<_, String>(0),
            )?;
            for row in rows {
                records.push(serde_json::from_str(&row?)?);
            }
        }
        Ok(records)
    }

    pub fn search(
        &self,
        query: &str,
        workspace_filter: Option<&str>,
        adapter_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let limit = limit.clamp(1, 100) as i64;
        let trimmed = query.trim();
        let mut hits = Vec::new();
        if trimmed.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT r.record_id, r.kind, r.workspace_id, r.checkpoint_ref, r.adapter_id, r.device_id, r.summary, b.published_at
                 FROM uhl_records r
                 LEFT JOIN uhl_batches b
                   ON r.workspace_id = b.workspace_id AND r.checkpoint_ref = b.checkpoint_ref
                 WHERE (?1 IS NULL OR r.workspace_id = ?1)
                   AND (?2 IS NULL OR r.adapter_id = ?2)
                 ORDER BY COALESCE(b.published_at, '') DESC, r.checkpoint_ref DESC, r.record_id ASC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![workspace_filter, adapter_filter, limit], |row| {
                Ok(SearchHit {
                    record_id: row.get(0)?,
                    kind: row.get(1)?,
                    workspace_id: row.get(2)?,
                    checkpoint_ref: row.get(3)?,
                    adapter_id: row.get(4)?,
                    device_id: row.get(5)?,
                    summary: row.get(6)?,
                    published_at: row.get(7)?,
                })
            })?;
            for r in rows {
                hits.push(r?);
            }
            return Ok(hits);
        }

        let safe_query = format!("\"{}\"", trimmed.replace('"', "\"\""));
        let mut stmt = self.conn.prepare(
            "SELECT f.record_id, f.kind, f.workspace_id, f.checkpoint_ref, f.adapter_id, f.device_id, f.summary, b.published_at
             FROM sessions_fts f
             LEFT JOIN uhl_batches b
               ON f.workspace_id = b.workspace_id AND f.checkpoint_ref = b.checkpoint_ref
             WHERE sessions_fts MATCH ?1
               AND (?2 IS NULL OR f.workspace_id = ?2)
               AND (?3 IS NULL OR f.adapter_id = ?3)
             LIMIT ?4",
        )?;
        let rows = stmt.query_map(
            params![safe_query, workspace_filter, adapter_filter, limit],
            |row| {
                Ok(SearchHit {
                    record_id: row.get(0)?,
                    kind: row.get(1)?,
                    workspace_id: row.get(2)?,
                    checkpoint_ref: row.get(3)?,
                    adapter_id: row.get(4)?,
                    device_id: row.get(5)?,
                    summary: row.get(6)?,
                    published_at: row.get(7)?,
                })
            },
        )?;
        for r in rows {
            hits.push(r?);
        }
        Ok(hits)
    }

    pub fn find_by_record_or_session_ref(&self, query_id: &str) -> Result<Vec<SearchHit>> {
        let trimmed = query_id.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT r.record_id, r.kind, r.workspace_id, r.checkpoint_ref, r.adapter_id, r.device_id, r.summary, b.published_at
             FROM uhl_records r
             LEFT JOIN uhl_batches b
               ON r.workspace_id = b.workspace_id AND r.checkpoint_ref = b.checkpoint_ref
             WHERE r.record_id = ?1
                OR r.checkpoint_ref = ?1
                OR json_extract(r.payload_json, '$.sessionRef') = ?1
             ORDER BY COALESCE(b.published_at, '') DESC, r.checkpoint_ref DESC, r.record_id ASC",
        )?;
        let rows = stmt.query_map(params![trimmed], |row| {
            Ok(SearchHit {
                record_id: row.get(0)?,
                kind: row.get(1)?,
                workspace_id: row.get(2)?,
                checkpoint_ref: row.get(3)?,
                adapter_id: row.get(4)?,
                device_id: row.get(5)?,
                summary: row.get(6)?,
                published_at: row.get(7)?,
            })
        })?;
        let mut hits = Vec::new();
        for r in rows {
            hits.push(r?);
        }
        Ok(hits)
    }

    pub fn record_timeline_event(&self, item: &TimelineItem) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO timeline_events (event_id, workspace_id, device_id, adapter_id, kind, summary, observed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                item.event_id,
                item.workspace_id,
                item.device_id,
                item.adapter_id,
                item.kind,
                item.summary,
                item.observed_at,
            ],
        )?;
        Ok(())
    }

    pub fn record_unsynced_gap(
        &self,
        gap_id: &str,
        workspace_id: &str,
        description: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO unsynced_gaps (gap_id, workspace_id, description) VALUES (?1, ?2, ?3)",
            params![gap_id, workspace_id, description],
        )?;
        Ok(())
    }

    pub fn build_daily_report(
        &self,
        date_prefix: &str,
        workspace_filter: Option<&str>,
    ) -> Result<DailyProgressReport> {
        let like_pattern = format!("{date_prefix}%");
        let mut stmt = self.conn.prepare(
            "SELECT event_id, workspace_id, device_id, adapter_id, kind, summary, observed_at
             FROM timeline_events
             WHERE observed_at LIKE ?1
               AND (?2 IS NULL OR workspace_id = ?2)
             ORDER BY observed_at ASC, event_id ASC",
        )?;
        let items: Vec<TimelineItem> = stmt
            .query_map(params![like_pattern, workspace_filter], |row| {
                Ok(TimelineItem {
                    event_id: row.get(0)?,
                    workspace_id: row.get(1)?,
                    device_id: row.get(2)?,
                    adapter_id: row.get(3)?,
                    kind: row.get(4)?,
                    summary: row.get(5)?,
                    observed_at: row.get(6)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut gap_stmt = self.conn.prepare(
            "SELECT description FROM unsynced_gaps
             WHERE (?1 IS NULL OR workspace_id = ?1)
             ORDER BY gap_id ASC",
        )?;
        let unsynced_gaps: Vec<String> = gap_stmt
            .query_map(params![workspace_filter], |row| row.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(DailyProgressReport {
            date: date_prefix.to_string(),
            workspace_filter: workspace_filter.map(ToString::to_string),
            total_events: items.len(),
            items,
            unsynced_gaps,
        })
    }

    pub fn record_storage_footprint(&self, item: &StorageFootprint) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO storage_footprints (item_id, device_id, workspace_id, adapter_id, category, bytes, protected_reason, stale, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                item.item_id,
                item.device_id,
                item.workspace_id,
                item.adapter_id,
                item.category,
                item.bytes as i64,
                item.protected_reason,
                i32::from(item.stale),
                item.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn preview_cleanup(&self, retain_snapshots: usize) -> Result<CleanupPreview> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, device_id, workspace_id, adapter_id, category, bytes, protected_reason, stale, updated_at
             FROM storage_footprints
             ORDER BY bytes DESC, item_id ASC",
        )?;
        let all: Vec<StorageFootprint> = stmt
            .query_map([], |row| {
                Ok(StorageFootprint {
                    item_id: row.get(0)?,
                    device_id: row.get(1)?,
                    workspace_id: row.get(2)?,
                    adapter_id: row.get(3)?,
                    category: row.get(4)?,
                    bytes: row.get::<_, i64>(5)?.max(0) as u64,
                    protected_reason: row.get(6)?,
                    stale: row.get::<_, i32>(7)? != 0,
                    updated_at: row.get(8)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut reclaimable_items = Vec::new();
        let mut protected_items = Vec::new();
        let mut reclaimable_bytes = 0u64;
        let mut protected_bytes = 0u64;
        for item in all {
            if item.protected_reason.is_some() || item.stale {
                protected_bytes = protected_bytes.saturating_add(item.bytes);
                protected_items.push(item);
            } else {
                reclaimable_bytes = reclaimable_bytes.saturating_add(item.bytes);
                reclaimable_items.push(item);
            }
        }
        Ok(CleanupPreview {
            retain_snapshots,
            reclaimable_bytes,
            protected_bytes,
            reclaimable_items,
            protected_items,
        })
    }

    pub fn rebuild_from_batches(&mut self, batches: &[(UhlBatch, BatchPublishMeta)]) -> Result<()> {
        self.conn.execute_batch(
            "DELETE FROM uhl_batches;
             DELETE FROM uhl_records;
             DELETE FROM sessions_fts;
             DELETE FROM timeline_events;",
        )?;
        for (batch, meta) in batches {
            self.publish_uhl_batch(batch, meta)?;
        }
        Ok(())
    }

    pub fn build_catalog_summary(
        &self,
        owner_device_id: &str,
        owner_device_name: &str,
        filter_device_id: Option<&str>,
        adapter_display_names: &std::collections::BTreeMap<String, String>,
        workspace_display_names: &std::collections::BTreeMap<String, String>,
        limit: usize,
    ) -> Result<CatalogSummaryResponse> {
        let cap = limit.clamp(1, 500) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT r.record_id, r.workspace_id, r.checkpoint_ref, r.adapter_id, r.device_id, r.summary, r.payload_json, b.published_at
             FROM uhl_records r
             LEFT JOIN uhl_batches b
               ON r.workspace_id = b.workspace_id AND r.checkpoint_ref = b.checkpoint_ref
             WHERE r.kind = 'SessionDigest'
               AND (?1 IS NULL OR r.device_id = ?1)
             ORDER BY COALESCE(b.published_at, '') DESC, r.checkpoint_ref DESC, r.record_id ASC
             LIMIT ?2",
        )?;

        struct RawRow {
            record_id: String,
            workspace_id: String,
            checkpoint_ref: String,
            adapter_id: String,
            summary: String,
            payload_json: String,
            published_at: Option<String>,
        }

        let rows = stmt.query_map(params![filter_device_id, cap], |row| {
            Ok(RawRow {
                record_id: row.get(0)?,
                workspace_id: row.get(1)?,
                checkpoint_ref: row.get(2)?,
                adapter_id: row.get(3)?,
                summary: row.get(5)?,
                payload_json: row.get(6)?,
                published_at: row.get(7)?,
            })
        })?;

        let mut deduped: std::collections::BTreeMap<(String, String), CatalogSummarySession> =
            std::collections::BTreeMap::new();
        for row_res in rows {
            let row = row_res?;
            let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or(Value::Null);
            let session_ref = payload
                .get("sessionRef")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&row.record_id)
                .to_string();
            let title = payload
                .pointer("/goal/text")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&row.summary)
                .to_string();
            let updated_at = row
                .published_at
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format_utc_millis(Utc::now()));
            let is_standalone = is_standalone_workspace_id(&row.workspace_id);
            let bundle_id = format!(
                "{}__{}__{}",
                row.workspace_id, row.adapter_id, row.checkpoint_ref
            );
            let key = (row.adapter_id.clone(), session_ref.clone());
            match deduped.get(&key) {
                Some(prev) if prev.updated_at >= updated_at => {}
                _ => {
                    deduped.insert(
                        key,
                        CatalogSummarySession {
                            session_ref,
                            record_id: row.record_id,
                            title,
                            workspace_id: row.workspace_id,
                            is_standalone,
                            updated_at,
                            bundle_id: Some(bundle_id),
                        },
                    );
                }
            }
        }

        #[derive(Default)]
        struct AppBucket {
            workspaces: std::collections::BTreeMap<String, Vec<CatalogSummarySession>>,
            standalone: Vec<CatalogSummarySession>,
        }

        let mut app_map: std::collections::BTreeMap<String, AppBucket> =
            std::collections::BTreeMap::new();

        for ((adapter_id, _), session) in deduped {
            let entry = app_map.entry(adapter_id).or_default();
            if session.is_standalone {
                entry.standalone.push(session);
            } else {
                entry
                    .workspaces
                    .entry(session.workspace_id.clone())
                    .or_default()
                    .push(session);
            }
        }

        let mut apps = Vec::new();
        let mut total_sessions = 0usize;
        for (adapter_id, bucket) in app_map {
            let ws_groups = bucket.workspaces;
            let mut standalone_sessions = bucket.standalone;
            standalone_sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            let mut workspaces = Vec::new();
            let mut app_latest = standalone_sessions
                .first()
                .map(|s| s.updated_at.clone())
                .unwrap_or_default();
            let mut app_count = standalone_sessions.len();

            for (workspace_id, mut sessions) in ws_groups {
                sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
                let latest = sessions
                    .first()
                    .map(|s| s.updated_at.clone())
                    .unwrap_or_default();
                if latest > app_latest {
                    app_latest = latest.clone();
                }
                let count = sessions.len();
                app_count += count;
                let workspace_name = workspace_display_names
                    .get(&workspace_id)
                    .cloned()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| workspace_id.clone());
                workspaces.push(CatalogSummaryWorkspace {
                    workspace_id,
                    workspace_name,
                    session_count: count,
                    latest_updated_at: latest,
                    sessions,
                });
            }
            workspaces.sort_by(|a, b| b.latest_updated_at.cmp(&a.latest_updated_at));
            let display_name = adapter_display_names
                .get(&adapter_id)
                .cloned()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| adapter_id.clone());
            total_sessions += app_count;
            apps.push(CatalogSummaryApp {
                adapter_id,
                display_name,
                session_count: app_count,
                latest_updated_at: app_latest,
                workspaces,
                standalone_sessions,
            });
        }
        apps.sort_by(|a, b| b.latest_updated_at.cmp(&a.latest_updated_at));

        Ok(CatalogSummaryResponse {
            device_id: owner_device_id.to_string(),
            device_name: owner_device_name.to_string(),
            total_sessions,
            cached_offline: false,
            apps,
        })
    }
}

fn extract_record_summary(rec: &Value) -> String {
    let kind = rec.get("kind").and_then(Value::as_str).unwrap_or("Record");
    match kind {
        "SessionDigest" => rec
            .pointer("/goal/text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|goal| !goal.is_empty())
            .or_else(|| rec.get("sessionRef").and_then(Value::as_str).map(str::trim))
            .unwrap_or_default()
            .to_string(),
        "TaskGraph" => {
            let graph = rec.get("graphRef").and_then(Value::as_str).unwrap_or("");
            let count = rec
                .get("tasks")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            format!("{graph} ({count} tasks)")
        }
        "WorkspaceCheckpoint" => {
            let cp = rec
                .get("checkpointRef")
                .and_then(Value::as_str)
                .unwrap_or("");
            let quality = rec
                .pointer("/capture/quality")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            format!("checkpoint {cp} ({quality})")
        }
        "EnvFingerprint" => {
            let os = rec.get("os").and_then(Value::as_str).unwrap_or("unknown");
            let arch = rec.get("arch").and_then(Value::as_str).unwrap_or("unknown");
            format!("env {os}/{arch}")
        }
        _ => kind.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uhl::seal_uhl_record;
    use serde_json::json;

    fn sample_batch() -> (UhlBatch, BatchPublishMeta) {
        let digest = seal_uhl_record(json!({
            "kind": "SessionDigest",
            "version": "1.0",
            "workspaceId": "demo-app",
            "checkpointRef": "cp-100",
            "derivation": {"recipeId": "demo", "recipeVersion": "1.0.0", "policyRef": "pol-1"},
            "completeness": "complete",
            "provenance": [{"sourceRef": "src-1", "origin": "observed", "completeness": "complete"}],
            "sessionRef": "sess-alpha",
            "branchHeads": [],
            "goal": {
                "text": "Refactor websocket reconnect queue",
                "provenance": {"sourceRef": "src-1", "origin": "user_declared", "completeness": "complete"}
            },
            "decisions": [],
            "taskRefs": [],
            "evidence": [],
            "unresolved": [],
            "privacyLabels": ["workspace"]
        }))
        .unwrap();
        let batch = UhlBatch {
            workspace_id: "demo-app".into(),
            checkpoint_ref: "cp-100".into(),
            records: vec![digest],
        };
        let meta = BatchPublishMeta {
            adapter_id: "demo-cli".into(),
            device_id: "alice-mac".into(),
            published_at: DateTime::parse_from_rfc3339("2026-12-02T10:15:00.000Z")
                .unwrap()
                .with_timezone(&Utc),
        };
        (batch, meta)
    }

    #[test]
    fn session_digest_summary_uses_trimmed_goal_without_session_prefix() {
        let mut digest = json!({
            "kind": "SessionDigest",
            "sessionRef": "41ed8411-6089-4d80-9a3b-327ae24bd374",
            "goal": {"text": "  Verify catalog titles\n"}
        });
        assert_eq!(extract_record_summary(&digest), "Verify catalog titles");

        digest["goal"]["text"] = json!("   ");
        assert_eq!(
            extract_record_summary(&digest),
            "41ed8411-6089-4d80-9a3b-327ae24bd374"
        );
    }

    #[test]
    fn publishes_searches_reports_cleans_and_rebuilds_consistently() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("catalog.sqlite");
        let (batch, meta) = sample_batch();

        let mut catalog = CatalogIndex::open(&db_path).unwrap();
        catalog.publish_uhl_batch(&batch, &meta).unwrap();
        catalog
            .record_unsynced_gap("gap-1", "demo-app", "alice-win offline since 09:00Z")
            .unwrap();

        let hits = catalog
            .search("websocket", Some("demo-app"), None, 10)
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].workspace_id, "demo-app");
        assert_eq!(hits[0].summary, "Refactor websocket reconnect queue");

        let report = catalog
            .build_daily_report("2026-12-02", Some("demo-app"))
            .unwrap();
        assert_eq!(report.total_events, 1);
        assert_eq!(report.unsynced_gaps.len(), 1);

        catalog
            .record_storage_footprint(&StorageFootprint {
                item_id: "snap-old".into(),
                device_id: "alice-mac".into(),
                workspace_id: "demo-app".into(),
                adapter_id: "demo-cli".into(),
                category: "rollback_snapshot".into(),
                bytes: 4096,
                protected_reason: None,
                stale: false,
                updated_at: "2026-12-02T10:15:00.000Z".into(),
            })
            .unwrap();
        catalog
            .record_storage_footprint(&StorageFootprint {
                item_id: "sole-unsynced".into(),
                device_id: "alice-mac".into(),
                workspace_id: "demo-app".into(),
                adapter_id: "demo-cli".into(),
                category: "session_archive".into(),
                bytes: 8192,
                protected_reason: Some("sole_unsynced_copy".into()),
                stale: false,
                updated_at: "2026-12-02T10:15:00.000Z".into(),
            })
            .unwrap();

        let preview = catalog.preview_cleanup(10).unwrap();
        assert_eq!(preview.reclaimable_bytes, 4096);
        assert_eq!(preview.protected_bytes, 8192);

        drop(catalog);
        std::fs::remove_file(&db_path).unwrap();

        let mut rebuilt = CatalogIndex::open(&db_path).unwrap();
        rebuilt.rebuild_from_batches(&[(batch, meta)]).unwrap();
        let rebuilt_hits = rebuilt
            .search("websocket", Some("demo-app"), None, 10)
            .unwrap();
        assert_eq!(rebuilt_hits, hits);
    }

    #[test]
    fn find_by_record_or_session_ref_handles_over_100_rows_without_cap() {
        let mut catalog = CatalogIndex::open_in_memory().unwrap();
        let base_time = DateTime::parse_from_rfc3339("2026-12-01T00:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut target_record_id = String::new();
        for idx in 0..110i64 {
            let cp = format!("cp-{idx:03}");
            let sref = format!("sess-{idx:03}");
            let rec = seal_uhl_record(json!({
                "kind": "SessionDigest",
                "version": "1.0",
                "workspaceId": "demo-app",
                "checkpointRef": cp,
                "derivation": {"recipeId": "demo", "recipeVersion": "1.0.0", "policyRef": "pol-1"},
                "completeness": "complete",
                "provenance": [{"sourceRef": "src-1", "origin": "observed", "completeness": "complete"}],
                "sessionRef": sref,
                "branchHeads": [],
                "goal": {
                    "text": format!("Goal {idx}"),
                    "provenance": {"sourceRef": "src-1", "origin": "observed", "completeness": "complete"}
                },
                "decisions": [],
                "taskRefs": [],
                "evidence": [],
                "unresolved": [],
                "privacyLabels": ["workspace"]
            }))
            .unwrap();
            if idx == 0 {
                target_record_id = rec.get("id").and_then(Value::as_str).unwrap().to_string();
            }
            let batch = UhlBatch {
                workspace_id: "demo-app".into(),
                checkpoint_ref: format!("cp-{idx:03}"),
                records: vec![rec],
            };
            let meta = BatchPublishMeta {
                adapter_id: "demo-cli".into(),
                device_id: format!("dev-{idx:03}"),
                published_at: base_time + chrono::Duration::seconds(idx),
            };
            catalog.publish_uhl_batch(&batch, &meta).unwrap();
        }

        let by_session = catalog.find_by_record_or_session_ref("sess-000").unwrap();
        assert_eq!(by_session.len(), 1);
        assert_eq!(by_session[0].record_id, target_record_id);
        assert_eq!(by_session[0].device_id, "dev-000");

        let by_record = catalog
            .find_by_record_or_session_ref(&target_record_id)
            .unwrap();
        assert_eq!(by_record.len(), 1);
        assert_eq!(by_record[0].checkpoint_ref, "cp-000");

        let by_cp = catalog.find_by_record_or_session_ref("cp-000").unwrap();
        assert_eq!(by_cp.len(), 1);
        assert_eq!(by_cp[0].record_id, target_record_id);
    }
}

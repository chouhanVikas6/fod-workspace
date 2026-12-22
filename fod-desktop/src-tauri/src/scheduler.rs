//! Background schedulers — OWNED BY AGENT R4.
//! Ports of src/schedular/primarySchedular.ts and src/services/syncing.ts.
//!
//! MAPPING (see AGENTS.md; parity-over-polish):
//!   spawn_primary_schedular  → primarySchedular.ts `resolveFodGroup` loop
//!                              (dirty "FodGroup" rows pushed to car-backend;
//!                              dirty cleared ONLY after a successful push).
//!   spawn_sync_service       → primarySchedular.ts `syncMission` loop
//!                              (periodic mission-list re-sync + `syncFod`
//!                              fod-group reconciliation).
//!   sync(state,"missionList") → syncing.ts SyncProcess.`syncMissionList`
//!                              (connect-triggered; activeMission reconcile +
//!                              mission upsert).
//!   sync(state,"dirty")      → syncing.ts `case "dirty"` is a no-op in the
//!                              Node source (syncMissionDirty() is commented
//!                              out), so this is a no-op here too.
//!
//! Cadence: the Node loops self-reschedule with setTimeout(fn, 1000) AFTER each
//! run completes. We use tokio interval @1s with MissedTickBehavior::Delay so a
//! slow tick (e.g. a 10s car-backend timeout) never causes overlapping runs.
//!
//! All car-backend calls go through car_call(): parity with apiToMain's default
//! 10s axios timeout (src/utils/apiMain.ts), wrapped in tokio::time::timeout so
//! a wedged car-backend can never hang a scheduler task. On any failure we log
//! and continue — the next tick retries (dirty flags survive the failure).
//! The Big Picture: Unified Architecture
//! When you combine:
//! Merging backend-rs into src-tauri (in-process Axum on Tokio)
//! Replacing PostgreSQL with SQLite (client.db in app data)
//! You get:
//! Single executable: One binary for desktop, one .apk for Android.
//! No external servers needed: No local Postgres daemon, no port conflicts, no sidecar process monitors.
//! 100% Mobile Ready: The exact same Rust and React codebase builds and runs directly on an Android tablet or phone.
//! NOT ported (documented dependency): syncFod's `createFodBatch([primaryPacket])`
//! writes Fod rows + JPEG frames — that is R1's fod-ingest / imagewriter domain
//! and has no frozen cross-module signature in services.rs. We log when a
//! primaryPacket is present and defer it. Everything else in syncFod (FodGroup
//! create/update, ClearedFod upsert) is plain table work and is ported.

use crate::models::{ClearedFod, FodGroup, FodGroupStatus};
use crate::state::AppState;
use serde_json::{json, Value};
use sqlx::types::chrono::NaiveDateTime;
use std::time::Duration;
use tokio::time::MissedTickBehavior;

/// Prisma ISO-8601 with millis + trailing Z (mirrors models::iso_millis).
fn iso(dt: NaiveDateTime) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// One car-backend call routed through api_to_main (which handles gRPC endpoints).
/// Returns (200, body) or None on error/timeout.
async fn car_call(
    state: &AppState,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Option<(u16, Value)> {
    match tokio::time::timeout(
        Duration::from_secs(10),
        crate::services::api_to_main(state, method, path, body, Some(10_000)),
    )
    .await
    {
        Ok(Some(res)) => Some((200, res)),
        Ok(None) => None,
        Err(_) => {
            tracing::warn!("car-backend {path} timed out (10s)");
            None
        }
    }
}

fn is_2xx(status: u16) -> bool {
    (200..300).contains(&status)
}

// ─────────────────────────── spawn entry points ───────────────────────────

/// primarySchedular.ts `resolveFodGroup`: dirty "FodGroup" resolution pushed to
/// car-backend on an interval. Dirty is cleared ONLY after a successful push.
pub fn spawn_primary_schedular(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(e) = resolve_fod_group(&state).await {
                tracing::warn!("resolveFodGroup tick error: {e}");
            }
        }
    });
}

/// primarySchedular.ts `syncMission`: periodic mission-list re-sync (the
/// "source of truth" reconciliation, ~1s) plus `syncFod` fod-group sync.
pub fn spawn_sync_service(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(e) = sync_mission(&state).await {
                tracing::warn!("syncMission tick error: {e}");
            }
        }
    });
}

/// syncService.sync(kind) — kind ∈ {"missionList", "dirty"}.
/// SIGNATURE FROZEN: called by realtime::backend_link on every (re)connect to
/// the car-backend socket.
pub async fn sync(state: &AppState, kind: &str) -> anyhow::Result<()> {
    match kind {
        "missionList" => sync_mission_list(state).await,
        "dirty" => {
            // PARITY: syncing.ts `case "dirty": // await this.syncMissionDirty();`
            // is commented out — the connect-triggered dirty sync is a no-op.
            // (The live dirty push lives in spawn_primary_schedular instead.)
            tracing::debug!("sync(dirty): no-op (Node syncMissionDirty is commented out)");
            Ok(())
        }
        other => {
            // Node's default case throws, caught by the surrounding try/catch and
            // logged. The only callers pass missionList/dirty, so just log.
            tracing::warn!("sync({other}): unknown kind, ignoring");
            Ok(())
        }
    }
}

// ─────────────────────── primary: resolveFodGroup ───────────────────────

pub async fn resolve_fod_group(state: &AppState) -> anyhow::Result<()> {
    let dirty_rows = sqlx::query_as::<_, FodGroup>(r#"SELECT * FROM "FodGroup" WHERE "dirty" = true"#)
        .fetch_all(&state.db)
        .await?;
    if dirty_rows.is_empty() {
        return Ok(());
    }

    // ── undo rows (status == NEW): POST /api/fod-group/update/{groupId} ──
    for row in dirty_rows.iter().filter(|r| r.status == FodGroupStatus::New) {
        let body = json!({
            "missionId": row.mission_id,
            "groupId": row.group_id,
            "status": "NEW",
            "version": row.version.unwrap_or(0),
            "versionVector": row.version_vector.as_deref().unwrap_or("{}"),
            "decidedAtMs": row.decided_at_ms.unwrap_or(0),
            "updatedBy": row.updated_by.as_deref().unwrap_or("desktop"),
        });
        let path = format!("/api/fod-group/update/{}", row.group_id);
        if let Some((status, data)) = car_call(state, reqwest::Method::POST, &path, Some(body)).await {
            // PARITY: apiToMain returns the response BODY; the Node code then
            // checks `res?.status == 200` — i.e. the BODY's `status` field, not
            // the HTTP status. Reproduce that literal check.
            let ok = is_2xx(status)
                && data
                    .get("status")
                    .and_then(|s| s.as_i64().or_else(|| s.as_str().and_then(|t| t.parse().ok())))
                    == Some(200);
            if ok {
                let resolved_ver = data.get("version").and_then(Value::as_i64);
                let resolved_vv = data
                    .get("versionVector")
                    .filter(|v| !v.is_null())
                    .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "{}".to_string()));
                let resolved_decided_at = data.get("decidedAtMs").and_then(Value::as_i64);
                let resolved_updated_by = data.get("updatedBy").and_then(Value::as_str);
                sqlx::query(
                    r#"UPDATE "FodGroup"
                       SET "dirty" = false,
                           "version" = COALESCE($4, "version"),
                           "versionVector" = COALESCE($5, "versionVector"),
                           "decidedAtMs" = COALESCE($6, "decidedAtMs"),
                           "updatedBy" = COALESCE($7, "updatedBy"),
                           "updatedAt" = $3
                       WHERE "groupId" = $1 AND "missionId" = $2"#,
                )
                .bind(row.group_id)
                .bind(row.mission_id)
                .bind(crate::services::now_naive())
                .bind(resolved_ver)
                .bind(resolved_vv)
                .bind(resolved_decided_at)
                .bind(resolved_updated_by)
                .execute(&state.db)
                .await?;

                state.emit_gui(
                    "update",
                    &json!({
                        "type": "fodGroup",
                        "message": {
                            "groupId": row.group_id,
                            "missionId": row.mission_id,
                            "status": "NEW"
                        }
                    }),
                );
            }
        }
    }

    // ── resolve rows (status != NEW): POST /api/fod-group/resolve ──
    let others: Vec<&FodGroup> = dirty_rows
        .iter()
        .filter(|r| r.status != FodGroupStatus::New)
        .collect();
    if others.is_empty() {
        return Ok(());
    }

    let mut payload: Vec<Value> = Vec::with_capacity(others.len());
    for g in &others {
        // clearedFod is only fetched for CLEARED groups (Prisma findFirst).
        let cleared = if g.status == FodGroupStatus::Cleared {
            fetch_cleared_fod_json(state, g.mission_id, g.group_id).await?
        } else {
            Value::Null
        };
        let mut obj = serde_json::Map::new();
        obj.insert("groupId".into(), json!(g.group_id));
        obj.insert("missionId".into(), json!(g.mission_id));
        obj.insert("status".into(), json!(g.status));
        obj.insert("version".into(), json!(g.version.unwrap_or(0)));
        obj.insert(
            "versionVector".into(),
            json!(g.version_vector.as_deref().unwrap_or("{}")),
        );
        obj.insert("decidedAtMs".into(), json!(g.decided_at_ms.unwrap_or(0)));
        obj.insert(
            "updatedBy".into(),
            json!(g.updated_by.as_deref().unwrap_or("desktop")),
        );
        obj.insert("updatedAt".into(), json!(iso(g.updated_at)));
        obj.insert("dirty".into(), json!(g.dirty.unwrap_or(false)));
        obj.insert("biggestFodSize".into(), json!(g.biggest_fod_size));
        obj.insert("clearedFod".into(), cleared);
        payload.push(Value::Object(obj));
    }

    let payload = Value::Array(payload);
    tracing::info!(
        "resolveFodGroup → POST /api/fod-group/resolve ({} group(s)): {}",
        others.len(),
        payload
    );

    let resolved: Vec<Value> = match car_call(
        state,
        reqwest::Method::POST,
        "/api/fod-group/resolve",
        Some(payload),
    )
    .await
    {
        Some((status, Value::Array(arr))) if is_2xx(status) => arr,
        Some((status, _)) => {
            // Non-2xx or non-array body → push not applied; dirty flags retained.
            tracing::warn!("resolve push returned status {status}; dirty flags retained");
            return Ok(());
        }
        None => {
            // Timeout / transport error → dirty flags retained, retry next tick.
            tracing::warn!("resolve push failed/timed out; dirty flags retained");
            return Ok(());
        }
    };

    // Upsert ClearedFod for CLEARED results (create-on-conflict-do-nothing).
    for data in &resolved {
        if data.get("status").and_then(|s| s.as_str()) == Some("CLEARED")
            && let Some(cf) = data.get("clearedFod")
            && cf.is_object()
            && let Err(e) = upsert_cleared_fod(state, cf).await
        {
            tracing::warn!("clearedFod upsert (resolve) failed: {e}");
        }
    }

    // Successful push: apply resolved status + clear dirty for each row.
    for data in &resolved {
        let (Some(gid), Some(mid), Some(st)) = (
            data.get("groupId").and_then(Value::as_i64),
            data.get("missionId").and_then(Value::as_i64),
            data.get("status").and_then(Value::as_str),
        ) else {
            continue;
        };
        let ver = data.get("version").and_then(Value::as_i64).unwrap_or(0);
        let vv_str = data
            .get("versionVector")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "{}".to_string()));
        let decided_at_ms = data.get("decidedAtMs").and_then(Value::as_i64);
        let updated_by = data.get("updatedBy").and_then(Value::as_str);
        if let Err(e) = sqlx::query(
            r#"UPDATE "FodGroup"
               SET "status" = $1,
                   "version" = $4,
                   "versionVector" = COALESCE($6, "versionVector"),
                   "decidedAtMs" = COALESCE($7, "decidedAtMs"),
                   "updatedBy" = COALESCE($8, "updatedBy"),
                   "dirty" = false,
                   "updatedAt" = $5
               WHERE "groupId" = $2 AND "missionId" = $3"#,
        )
        .bind(st)
        .bind(gid as i32)
        .bind(mid)
        .bind(ver)
        .bind(crate::services::now_naive())
        .bind(vv_str)
        .bind(decided_at_ms)
        .bind(updated_by)
        .execute(&state.db)
        .await
        {
            tracing::warn!("FodGroup resolve-update failed (group {gid}/mission {mid}): {e}");
        } else {
            state.emit_gui(
                "update",
                &json!({
                    "type": "fodGroup",
                    "message": {
                        "groupId": gid,
                        "missionId": mid,
                        "status": st
                    }
                }),
            );
        }
    }

    Ok(())
}

// ─────────────────────── sync_service: syncMission ───────────────────────

async fn sync_mission(state: &AppState) -> anyhow::Result<()> {
    let ids: Vec<i64> = sqlx::query_scalar(r#"SELECT "id" FROM "Mission""#)
        .fetch_all(&state.db)
        .await?;

    // GET /api/mission/exclude { missionList: [ids] } — car returns missions the
    // local DB does not yet have. Node uses `create`; excluded ⇒ non-existent, so
    // ON CONFLICT DO NOTHING is behaviourally identical and race-safe.
    let exclude_res =
        car_call(state, reqwest::Method::GET, "/api/mission/exclude", Some(json!({ "missionList": ids })))
            .await;
    match exclude_res {
        Some((status, data)) if is_2xx(status) => {
            if let Err(e) = reconcile_active_mission(state, &data).await {
                tracing::warn!("activeMission reconciliation failed in sync_mission: {e}");
            }

            if let Some(list) = data
                .get("allMissions")
                .or_else(|| data.get("missionList"))
                .and_then(Value::as_array)
            {
                for m in list {
                    if let Err(e) = insert_mission_full(state, m).await {
                        tracing::warn!("mission create failed: {e}");
                    }
                }
            }
        }
        _ => {
            // Transient sync error/timeout under heavy load: log and retry next tick.
            // Sustained Car disconnect is handled by the health monitor's grace window.
            tracing::debug!("sync_mission: /api/mission/exclude failed; will retry next tick");
        }
    }

    // Sync active mission, currently viewed mission, and latest mission
    let active_id: Option<i64> = sqlx::query_scalar(
        r#"SELECT "id" FROM "Mission" WHERE "status" = 'ACTIVE' ORDER BY "createdAt" DESC LIMIT 1"#,
    )
    .fetch_optional(&state.db)
    .await?;

    let latest_id: Option<i64> = sqlx::query_scalar(
        r#"SELECT "id" FROM "Mission" ORDER BY "createdAt" DESC LIMIT 1"#,
    )
    .fetch_optional(&state.db)
    .await?;

    let viewed_id = VIEWED_MISSION_ID.load(std::sync::atomic::Ordering::Relaxed);

    let mut targets: Vec<i64> = Vec::with_capacity(3);
    if viewed_id > 0 {
        targets.push(viewed_id);
    }
    if let Some(id) = active_id
        && !targets.contains(&id)
    {
        targets.push(id);
    }
    let fallback_id = latest_id.unwrap_or(1);
    if !targets.contains(&fallback_id) {
        targets.push(fallback_id);
    }

    // Also include up to 4 recent missions + any unsynced missions (0 FodGroups locally)
    // so missions 20, 19, 18, etc. stay synced even before the user clicks into them.
    // IMPORTANT: Never auto-fetch missions that were explicitly evicted locally (`localEvicted = 1`)
    // or cold-stored on ATC (`storageTier = 'COLD_STORED'`).
    if let Ok(recent_ids) = sqlx::query_scalar::<_, i64>(
        r#"SELECT "id" FROM "Mission"
           WHERE COALESCE("localEvicted", 0) = 0
             AND COALESCE("storageTier", 'HOT') != 'COLD_STORED'
           ORDER BY "id" DESC LIMIT 6"#,
    )
    .fetch_all(&state.db)
    .await
    {
        for rid in recent_ids {
            if !targets.contains(&rid) {
                targets.push(rid);
            }
        }
    }

    if let Ok(unsynced_ids) = sqlx::query_scalar::<_, i64>(
        r#"SELECT m."id" FROM "Mission" m
           LEFT JOIN "FodGroup" fg ON fg."missionId" = m."id"
           WHERE COALESCE(m."localEvicted", 0) = 0
             AND COALESCE(m."storageTier", 'HOT') != 'COLD_STORED'
           GROUP BY m."id" HAVING COUNT(fg."id") = 0
           ORDER BY m."id" DESC LIMIT 3"#,
    )
    .fetch_all(&state.db)
    .await
    {
        for uid in unsynced_ids {
            if !targets.contains(&uid) {
                targets.push(uid);
            }
        }
    }

    // Filter out any target that is locally evicted or cold-stored (unless ACTIVE)
    for mid in targets {
        let skip: bool = sqlx::query_scalar(
            r#"SELECT (COALESCE("localEvicted", 0) = 1 OR COALESCE("storageTier", 'HOT') = 'COLD_STORED') AND "status" != 'ACTIVE'
               FROM "Mission" WHERE "id" = $1"#,
        )
        .bind(mid)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .unwrap_or(false);
        if !skip {
            sync_fod(state, mid).await?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VvOrder {
    Equal,
    Greater,
    Less,
    Concurrent,
}

pub fn parse_vv_str(s: Option<&str>) -> std::collections::BTreeMap<String, i64> {
    let Some(s) = s.filter(|x| !x.is_empty()) else {
        return Default::default();
    };
    serde_json::from_str::<std::collections::BTreeMap<String, i64>>(s)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, v)| *v > 0)
        .collect()
}

pub fn parse_vv_json(v: Option<&Value>) -> std::collections::BTreeMap<String, i64> {
    let Some(v) = v else {
        return Default::default();
    };
    if let Some(s) = v.as_str() {
        return parse_vv_str(Some(s));
    }
    serde_json::from_value::<std::collections::BTreeMap<String, i64>>(v.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, val)| *val > 0)
        .collect()
}

pub fn compare_vv(
    a: &std::collections::BTreeMap<String, i64>,
    b: &std::collections::BTreeMap<String, i64>,
) -> VvOrder {
    let mut a_ahead = false;
    let mut b_ahead = false;
    for k in a.keys().chain(b.keys()) {
        let av = a.get(k).copied().unwrap_or(0);
        let bv = b.get(k).copied().unwrap_or(0);
        if av > bv {
            a_ahead = true;
        } else if bv > av {
            b_ahead = true;
        }
    }
    match (a_ahead, b_ahead) {
        (false, false) => VvOrder::Equal,
        (true, false) => VvOrder::Greater,
        (false, true) => VvOrder::Less,
        (true, true) => VvOrder::Concurrent,
    }
}

pub fn status_ordinal(s: &str) -> i32 {
    match s {
        "NEW" => 1,
        "ACCEPTED" => 2,
        "REJECTED" => 3,
        "CLEARED" => 4,
        _ => 0,
    }
}

/// Deterministic conflict resolution matching `zoid_replication::wins_conflict`.
pub fn incoming_wins_concurrent(
    inc_status: &str,
    inc_decided_at: i64,
    inc_by: &str,
    loc_status: &str,
    loc_decided_at: i64,
    loc_by: &str,
) -> bool {
    let inc_cl = inc_status == "CLEARED";
    let loc_cl = loc_status == "CLEARED";
    if inc_cl != loc_cl {
        return inc_cl;
    }
    if inc_decided_at != loc_decided_at {
        return inc_decided_at > loc_decided_at;
    }
    if inc_by != loc_by {
        return inc_by > loc_by;
    }
    status_ordinal(inc_status) >= status_ordinal(loc_status)
}

fn mission_sync_cursors(
) -> &'static std::sync::Mutex<std::collections::HashMap<(String, i64), i64>> {
    static CURSORS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<(String, i64), i64>>,
    > = std::sync::OnceLock::new();
    CURSORS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub fn clear_mission_sync_cursor(mission_id: i64) {
    if let Ok(mut map) = mission_sync_cursors().lock() {
        map.retain(|(_, mid), _| *mid != mission_id);
    }
}

pub fn current_viewed_mission_id() -> i64 {
    VIEWED_MISSION_ID.load(std::sync::atomic::Ordering::Relaxed)
}

async fn current_upstream_tag(state: &AppState) -> String {
    if crate::services::get_grpc_channel(&state.cfg.car_backend_url)
        .await
        .is_some()
    {
        state.cfg.car_backend_url.clone()
    } else {
        state.cfg.atc_backend_url.clone()
    }
}

static VIEWED_MISSION_ID: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(0);

pub fn set_viewed_mission(mission_id: i64) {
    if mission_id > 0 {
        VIEWED_MISSION_ID.store(mission_id, std::sync::atomic::Ordering::Relaxed);
    }
}

pub fn clear_viewed_mission_if(mission_id: i64) {
    let _ = VIEWED_MISSION_ID.compare_exchange(
        mission_id,
        0,
        std::sync::atomic::Ordering::Relaxed,
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub async fn is_mission_evicted_or_cold(state: &AppState, mission_id: i64) -> bool {
    sqlx::query_scalar::<_, bool>(
        r#"SELECT (COALESCE("localEvicted", 0) = 1 OR COALESCE("storageTier", 'HOT') = 'COLD_STORED') AND "status" != 'ACTIVE'
           FROM "Mission" WHERE "id" = $1"#,
    )
    .bind(mission_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .unwrap_or(false)
}

static SYNC_FOD_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

struct SyncFodGuard;
impl Drop for SyncFodGuard {
    fn drop(&mut self) {
        SYNC_FOD_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release);
    }
}

const FOD_SYNC_PAGE_LIMIT: i32 = 200;
const FOD_SYNC_PAGE_CONCURRENCY: usize = 4;
const FOD_SYNC_IMAGE_CONCURRENCY: usize = 16;

/// Returns `true` if every group in `groups` had its primary image ready and was persisted,
/// or `false` if any group was deferred (so the caller will retry on the next tick without
/// advancing the sync cursor past deferred items).
async fn apply_fod_groups_batch(
    state: &AppState,
    groups: Vec<proto_defination::fod_group::FodGroupEntity>,
    max_seen_updated_ms: &mut i64,
) -> anyhow::Result<bool> {
    use futures::stream::{self, StreamExt};

    if groups.is_empty() {
        return Ok(true);
    }

    // 1. Write inline JPEGs / fetch missing JPEGs concurrently BEFORE DB writes.
    //    Any group whose primary FOD image cannot be confirmed on disk is deferred
    //    so the desktop app NEVER displays metadata without its image.
    let prepared: Vec<(proto_defination::fod_group::FodGroupEntity, bool)> = stream::iter(groups)
        .map(|g| async move {
            let ready = match g.primary_fod.as_ref() {
                Some(pf) => crate::services::ensure_primary_fod_image(state, pf).await,
                None => false,
            };
            (g, ready)
        })
        .buffer_unordered(FOD_SYNC_IMAGE_CONCURRENCY)
        .collect()
        .await;

    let mut all_ready = true;
    let ready_groups: Vec<proto_defination::fod_group::FodGroupEntity> = prepared
        .into_iter()
        .filter_map(|(g, ready)| {
            if ready {
                Some(g)
            } else {
                all_ready = false;
                tracing::debug!(
                    "sync_fod: deferring group {} (mission {}) until primary FOD + image are ready",
                    g.group_id,
                    g.mission_id
                );
                None
            }
        })
        .collect();

    if ready_groups.is_empty() {
        return Ok(all_ready);
    }

    // 2. Apply all Fod + FodGroup upserts for ready groups inside a single SQLite transaction.
    let mut tx = state.db.begin().await?;
    let mut gui_events: Vec<(i32, i64, &'static str)> = Vec::new();
    let now = crate::services::now_naive();

    for g in ready_groups {
        if let Some(ref pf) = g.primary_fod {
            crate::services::upsert_primary_fod_exec(&mut *tx, pf).await;
        }

        let gid = g.group_id as i32;
        let st = crate::services::proto_group_status_str(g.status);
        let biggest_fod = g.biggest_fod.as_deref();
        let biggest_fod_size = g.biggest_fod_size.map(|s| s as i32);

        let id = uuid::Uuid::new_v4().to_string();
        let created = chrono::DateTime::from_timestamp_millis(g.created_at)
            .map(|dt| dt.naive_utc())
            .unwrap_or(now);
        let row_updated_ms = g.updated_at;
        if row_updated_ms > *max_seen_updated_ms {
            *max_seen_updated_ms = row_updated_ms;
        }

        let group_mission_id = g.mission_id;
        let incoming_ver = g.version;
        let incoming_vv: std::collections::BTreeMap<String, i64> = g
            .version_vector
            .into_iter()
            .filter(|(_, v)| *v > 0)
            .collect();
        let incoming_vv_str =
            serde_json::to_string(&incoming_vv).unwrap_or_else(|_| "{}".to_string());
        let incoming_decided_at = g.decided_at_ms;
        let incoming_updated_by = g.updated_by.as_str();

        let local: Option<FodGroup> = match sqlx::query_as::<_, FodGroup>(
            r#"SELECT * FROM "FodGroup" WHERE "groupId" = $1 AND "missionId" = $2"#,
        )
        .bind(gid)
        .bind(group_mission_id)
        .fetch_optional(&mut *tx)
        .await
        {
            Ok(opt) => opt,
            Err(e) => {
                tracing::warn!("sync_fod check local group error: {e}");
                None
            }
        };

        let mut should_emit = false;
        match local {
            None => {
                let insert_res = sqlx::query(
                    r#"INSERT INTO "FodGroup" ("id","groupId","missionId","dirty","status","version","versionVector","decidedAtMs","updatedBy","biggestFodId","biggestFodSize","createdAt","updatedAt")
                       VALUES ($1,$2,$3,false,$4,$5,$6,$7,$8,$9,$10,$11,$12)"#,
                )
                .bind(id)
                .bind(gid)
                .bind(group_mission_id)
                .bind(st)
                .bind(incoming_ver)
                .bind(&incoming_vv_str)
                .bind(incoming_decided_at)
                .bind(incoming_updated_by)
                .bind(biggest_fod)
                .bind(biggest_fod_size)
                .bind(created)
                .bind(now)
                .execute(&mut *tx)
                .await;

                if let Err(e) = insert_res {
                    tracing::warn!("sync_fod insert FodGroup {gid} error: {e}");
                } else {
                    should_emit = true;
                }
            }
            Some(local_g) => {
                let local_ver = local_g.version.unwrap_or(0);
                let local_vv = parse_vv_str(local_g.version_vector.as_deref());
                let local_decided_at = local_g.decided_at_ms.unwrap_or(0);
                let local_updated_by = local_g.updated_by.as_deref().unwrap_or("");
                let local_dirty = local_g.dirty.unwrap_or(false);
                let local_status_str = local_g.status.to_string();
                let incoming_is_cleared = st == "CLEARED";

                if incoming_is_cleared {
                    let _ = sqlx::query(
                        r#"UPDATE "FodGroup"
                           SET "status" = 'CLEARED',
                               "version" = $1,
                               "versionVector" = $5,
                               "decidedAtMs" = $6,
                               "updatedBy" = $7,
                               "dirty" = false,
                               "updatedAt" = $4
                           WHERE "groupId" = $2 AND "missionId" = $3"#,
                    )
                    .bind(incoming_ver)
                    .bind(gid)
                    .bind(group_mission_id)
                    .bind(now)
                    .bind(&incoming_vv_str)
                    .bind(incoming_decided_at)
                    .bind(incoming_updated_by)
                    .execute(&mut *tx)
                    .await;

                    if local_g.status != FodGroupStatus::Cleared {
                        should_emit = true;
                    }
                } else if local_g.status == FodGroupStatus::Cleared {
                    // CLEARED is terminal; never downgrade a locally CLEARED group.
                    if !local_dirty {
                        let _ = sqlx::query(
                            r#"UPDATE "FodGroup" SET "dirty" = true, "updatedAt" = $3 WHERE "groupId" = $1 AND "missionId" = $2"#,
                        )
                        .bind(gid)
                        .bind(group_mission_id)
                        .bind(now)
                        .execute(&mut *tx)
                        .await;
                    }
                } else if local_dirty {
                    // Local operator decision in progress; retain local until resolved with upstream.
                } else {
                    let vv_order = if !incoming_vv.is_empty() || !local_vv.is_empty() {
                        Some(compare_vv(&incoming_vv, &local_vv))
                    } else {
                        None
                    };

                    let take_incoming = match vv_order {
                        Some(VvOrder::Greater) => true,
                        Some(VvOrder::Less) => false,
                        Some(VvOrder::Equal) => {
                            local_status_str != st
                                && incoming_wins_concurrent(
                                    st,
                                    incoming_decided_at,
                                    incoming_updated_by,
                                    &local_status_str,
                                    local_decided_at,
                                    local_updated_by,
                                )
                        }
                        Some(VvOrder::Concurrent) => incoming_wins_concurrent(
                            st,
                            incoming_decided_at,
                            incoming_updated_by,
                            &local_status_str,
                            local_decided_at,
                            local_updated_by,
                        ),
                        None => {
                            incoming_ver > local_ver
                                || (incoming_ver == local_ver && local_status_str != st)
                        }
                    };

                    let local_ahead = matches!(vv_order, Some(VvOrder::Less))
                        || (matches!(vv_order, Some(VvOrder::Concurrent)) && !take_incoming)
                        || (vv_order.is_none() && local_ver > incoming_ver);

                    let biggest_changed =
                        biggest_fod.is_some() && local_g.biggest_fod_id.as_deref() != biggest_fod;

                    if take_incoming || (biggest_changed && !local_ahead) {
                        let final_st = if take_incoming { st } else { &local_status_str };
                        let status_changed = local_status_str != final_st;
                        let mark_dirty_for_merge = matches!(vv_order, Some(VvOrder::Concurrent));
                        let _ = sqlx::query(
                            r#"UPDATE "FodGroup" SET
                                "status" = $1,
                                "version" = $2,
                                "versionVector" = $8,
                                "decidedAtMs" = $9,
                                "updatedBy" = $10,
                                "dirty" = $11,
                                "biggestFodId" = COALESCE($3, "FodGroup"."biggestFodId"),
                                "biggestFodSize" = COALESCE($4, "FodGroup"."biggestFodSize"),
                                "updatedAt" = $7
                            WHERE "groupId" = $5 AND "missionId" = $6"#,
                        )
                        .bind(final_st)
                        .bind(incoming_ver)
                        .bind(biggest_fod)
                        .bind(biggest_fod_size)
                        .bind(gid)
                        .bind(group_mission_id)
                        .bind(now)
                        .bind(&incoming_vv_str)
                        .bind(incoming_decided_at)
                        .bind(incoming_updated_by)
                        .bind(mark_dirty_for_merge)
                        .execute(&mut *tx)
                        .await;

                        if status_changed {
                            should_emit = true;
                        }
                    } else if local_ahead {
                        // This desktop carries a newer or winning concurrent decision from another node
                        // (e.g. Car -> Desktop -> ATC or ATC -> Desktop -> Car); mark dirty so resolveFodGroup pushes it!
                        let _ = sqlx::query(
                            r#"UPDATE "FodGroup" SET "dirty" = true, "updatedAt" = $3 WHERE "groupId" = $1 AND "missionId" = $2 AND COALESCE("dirty", false) = false"#,
                        )
                        .bind(gid)
                        .bind(group_mission_id)
                        .bind(now)
                        .execute(&mut *tx)
                        .await;
                    }
                }
            }
        }

        if should_emit {
            gui_events.push((gid, group_mission_id, st));
        }
    }

    tx.commit().await?;

    if gui_events.len() > 10 {
        // Coalesce bulk sync bursts into a single summary event so the React UI stays responsive.
        if let Some(&(gid, group_mission_id, st)) = gui_events.last() {
            state.emit_gui(
                "update",
                &json!({
                    "type": "fodGroup",
                    "message": {
                        "groupId": gid,
                        "missionId": group_mission_id,
                        "status": st,
                        "bulk": true,
                        "count": gui_events.len()
                    }
                }),
            );
        }
    } else {
        for (gid, group_mission_id, st) in gui_events {
            state.emit_gui(
                "update",
                &json!({
                    "type": "fodGroup",
                    "message": {
                        "groupId": gid,
                        "missionId": group_mission_id,
                        "status": st
                    }
                }),
            );
        }
    }

    Ok(all_ready)
}

pub async fn sync_fod(state: &AppState, mission_id: i64) -> anyhow::Result<()> {
    use futures::stream::{self, StreamExt};

    if SYNC_FOD_IN_FLIGHT
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::Acquire,
            std::sync::atomic::Ordering::Relaxed,
        )
        .is_err()
    {
        return Ok(());
    }
    let _guard = SyncFodGuard;

    if is_mission_evicted_or_cold(state, mission_id).await {
        return Ok(());
    }

    let local_group_count: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*) FROM "FodGroup" WHERE "missionId" = $1"#)
            .bind(mission_id)
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);

    let local_fod_count: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Fod" WHERE "missionId" = $1"#)
            .bind(mission_id)
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);

    let upstream_tag = current_upstream_tag(state).await;
    let cursor_key = (upstream_tag.clone(), mission_id);
    let last_since_ms = if local_group_count == 0 || local_fod_count < local_group_count {
        0
    } else {
        mission_sync_cursors()
            .lock()
            .ok()
            .and_then(|m| m.get(&cursor_key).copied())
            .unwrap_or(0)
    };

    // 1. Fresh/healing data sync (when last_since_ms == 0)
    // 2. Delta-only sync for updated data (when last_since_ms > 0, with a 2s safety overlap)
    let query_since_ms = if last_since_ms > 2000 {
        Some(last_since_ms - 2000)
    } else {
        None
    };

    let mut max_seen_updated_ms = last_since_ms;
    let mut any_rows = false;
    let mut completed = true;

    // Fetch page 1 first to learn total_pages and deliver initial rows immediately.
    let Some(first_res) = crate::services::fetch_groups_page(
        state,
        mission_id,
        1,
        FOD_SYNC_PAGE_LIMIT,
        query_since_ms,
    )
    .await
    else {
        return Ok(());
    };

    let total_pages = first_res
        .pagination
        .as_ref()
        .map(|p| p.total_pages)
        .unwrap_or(1)
        .max(1);

    if !first_res.groups.is_empty() {
        any_rows = true;
        if !apply_fod_groups_batch(state, first_res.groups, &mut max_seen_updated_ms).await? {
            completed = false;
        }
    }

    // Fetch remaining pages in pipelined concurrent windows: overlap gRPC network
    // fetch of the next window with disk/SQLite persistence of the current window.
    if total_pages > 1 {
        let fetch_window = |start_p: i32, end_p: i32| {
            let st = state.clone();
            async move {
                let pages: Vec<i32> = (start_p..=end_p).collect();
                stream::iter(pages)
                    .map(|p| {
                        let st_inner = st.clone();
                        async move {
                            crate::services::fetch_groups_page(
                                &st_inner,
                                mission_id,
                                p,
                                FOD_SYNC_PAGE_LIMIT,
                                query_since_ms,
                            )
                            .await
                        }
                    })
                    .buffered(FOD_SYNC_PAGE_CONCURRENCY)
                    .collect::<Vec<_>>()
                    .await
            }
        };

        let mut next_page = 2i32;
        let first_end = (next_page + FOD_SYNC_PAGE_CONCURRENCY as i32 - 1).min(total_pages);
        let mut current_responses = fetch_window(next_page, first_end).await;
        next_page = first_end + 1;

        loop {
            let next_fut = if next_page <= total_pages {
                let end_p = (next_page + FOD_SYNC_PAGE_CONCURRENCY as i32 - 1).min(total_pages);
                let fut = fetch_window(next_page, end_p);
                next_page = end_p + 1;
                Some(fut)
            } else {
                None
            };

            let mut window_groups = Vec::new();
            for res_opt in current_responses {
                match res_opt {
                    Some(res) => window_groups.extend(res.groups),
                    None => {
                        completed = false;
                    }
                }
            }

            let apply_fut = async {
                if !window_groups.is_empty() {
                    any_rows = true;
                    if !apply_fod_groups_batch(state, window_groups, &mut max_seen_updated_ms).await?
                    {
                        completed = false;
                    }
                }
                Ok::<(), anyhow::Error>(())
            };

            match next_fut {
                Some(nf) => {
                    let (apply_res, next_responses) = tokio::join!(apply_fut, nf);
                    apply_res?;
                    if !completed {
                        break;
                    }
                    current_responses = next_responses;
                }
                None => {
                    apply_fut.await?;
                    break;
                }
            }
        }
    }

    if completed {
        if max_seen_updated_ms > 0 {
            if let Ok(mut map) = mission_sync_cursors().lock() {
                map.insert(cursor_key, max_seen_updated_ms);
            }
        } else if last_since_ms == 0 && any_rows {
            if let Ok(mut map) = mission_sync_cursors().lock() {
                map.insert(cursor_key, chrono::Utc::now().timestamp_millis());
            }
        }
    }

    Ok(())
}

// ──────────────────── sync("missionList") : syncMissionList ────────────────────

async fn sync_mission_list(state: &AppState) -> anyhow::Result<()> {
    let ids: Vec<i64> = sqlx::query_scalar(r#"SELECT "id" FROM "Mission""#)
        .fetch_all(&state.db)
        .await?;

    let Some((status, data)) =
        car_call(state, reqwest::Method::GET, "/api/mission/exclude", Some(json!({ "missionList": ids })))
            .await
    else {
        tracing::debug!("sync_mission_list: /api/mission/exclude unavailable; skipping");
        return Ok(());
    };
    if !is_2xx(status) {
        tracing::debug!("sync_mission_list: /api/mission/exclude returned {status}; skipping");
        return Ok(());
    }

    // ── activeMission reconciliation ──
    if let Err(e) = reconcile_active_mission(state, &data).await {
        tracing::warn!("activeMission reconciliation failed: {e}");
    }

    // ── upsert each mission: update status, timer, scanStatus, speed, pass, updatedAt on conflict ──
    if let Some(list) = data
        .get("allMissions")
        .or_else(|| data.get("missionList"))
        .and_then(Value::as_array)
    {
        for m in list {
            if let Err(e) = insert_mission_full(state, m).await {
                tracing::warn!("mission upsert failed: {e}");
            }
        }
    }
    // PARITY: Node's `if (newMissions?.MissionList?.length)` createMany is dead
    // code (the response key is `missionList`, lowercase m) — intentionally omitted.
    Ok(())
}

// ─────────────────────────── shared table helpers ───────────────────────────

/// Reconcile active mission state with the upstream car backend.
/// If upstream has no active mission (or the active mission was terminated),
/// any locally ACTIVE mission is immediately demoted to INACTIVE.
pub async fn reconcile_active_mission(state: &AppState, data: &Value) -> anyhow::Result<()> {
    let current_active_id: Option<i64> =
        sqlx::query_scalar(r#"SELECT "id" FROM "Mission" WHERE "status" = 'ACTIVE' LIMIT 1"#)
            .fetch_optional(&state.db)
            .await?;

    let upstream_active = data.get("activeMission").and_then(|v| v.as_object());
    let upstream_active_id = upstream_active.and_then(|am| am.get("id")).and_then(Value::as_i64);
    let upstream_status = upstream_active
        .and_then(|am| am.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("ACTIVE");

    let now = crate::services::now_naive();
    match (current_active_id, upstream_active_id) {
        (Some(cur), Some(aid)) if cur != aid || upstream_status != "ACTIVE" => {
            demote_local_active_mission(state, cur, now).await?;
        }
        (Some(cur), None) => {
            // Upstream has NO active mission (e.g. terminated from another instance),
            // demote any local active mission.
            demote_local_active_mission(state, cur, now).await?;
        }
        _ => {}
    }

    if let (Some(am), Some(aid)) = (upstream_active, upstream_active_id) {
        if upstream_status == "ACTIVE" {
            let created = am
                .get("createdAt")
                .and_then(crate::services::parse_js_date)
                .unwrap_or(now);
            let display_id = am.get("displayId").and_then(Value::as_i64);
            sqlx::query(
                r#"INSERT INTO "Mission" ("id","displayId","createdAt","updatedAt")
                   VALUES ($1, $2, $3, $4)
                   ON CONFLICT ("id") DO UPDATE SET
                     "status" = 'ACTIVE',
                     "displayId" = COALESCE(EXCLUDED."displayId", "Mission"."displayId"),
                     "updatedAt" = $4"#,
            )
            .bind(aid)
            .bind(display_id)
            .bind(created)
            .bind(now)
            .execute(&state.db)
            .await?;
        }
    }

    Ok(())
}

/// Demote a stale locally-ACTIVE mission to INACTIVE and backfill `timer` from
/// its last recorded activity timestamp if `timer` was still 0.
async fn demote_local_active_mission(
    state: &AppState,
    mission_id: i64,
    now: chrono::NaiveDateTime,
) -> anyhow::Result<()> {
    sqlx::query(
        r#"UPDATE "Mission"
           SET "status" = 'INACTIVE',
               "scanStatus" = 'PAUSE',
               "timer" = CASE WHEN "timer" > 0 THEN "timer" ELSE MAX(0.0, (julianday($2) - julianday("createdAt")) * 86400.0) END,
               "updatedAt" = $2
           WHERE "id" = $1"#,
    )
    .bind(mission_id)
    .bind(now)
    .execute(&state.db)
    .await?;
    state.emit_gui(
        "update",
        &json!({
            "type": "terminate",
            "missionNumber": mission_id,
            "missionId": mission_id,
            "message": { "missionId": mission_id }
        }),
    );
    Ok(())
}

/// Full mission row from car-backend JSON; updates timer/status/scanStatus/updatedAt on conflict.
async fn insert_mission_full(state: &AppState, m: &Value) -> anyhow::Result<()> {
    let Some(id) = m.get("id").and_then(Value::as_i64) else {
        return Ok(());
    };
    let now = crate::services::now_naive();
    let status = m.get("status").and_then(Value::as_str).unwrap_or("ACTIVE");
    let scan_status = m.get("scanStatus").and_then(Value::as_str).unwrap_or("PAUSE");
    let timer = m.get("timer").and_then(Value::as_f64).unwrap_or(0.0);
    let pass = m.get("pass").and_then(Value::as_i64).map(|v| v as i32);
    let speed = m.get("speed").and_then(Value::as_i64).map(|v| v as i32);
    let created_at = m
        .get("createdAt")
        .and_then(crate::services::parse_js_date)
        .unwrap_or(now);
    let updated_at = m
        .get("updatedAt")
        .and_then(crate::services::parse_js_date)
        .unwrap_or(now);
    let created_by = m.get("createdBy").and_then(Value::as_str);
    let updated_by = m.get("updatedBy").and_then(Value::as_str);
    let dirty = m.get("dirty").and_then(Value::as_bool).unwrap_or(false);
    let previous_time = m
        .get("previousTime")
        .and_then(crate::services::parse_js_date)
        .unwrap_or(now);
    let display_id = m.get("displayId").and_then(Value::as_i64);
    let incoming_tier = m
        .get("storageTier")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("HOT");
    let incoming_epoch = m
        .get("storageEpoch")
        .and_then(Value::as_i64)
        .filter(|&e| e > 0)
        .unwrap_or(1);
    let archive_size_bytes = m.get("archiveSizeBytes").and_then(Value::as_i64);
    let cold_stored_at = m
        .get("coldStoredAt")
        .and_then(crate::services::parse_js_date);

    let prev_storage: Option<(Option<String>, Option<i64>, bool)> = sqlx::query_as(
        r#"SELECT "storageTier", "storageEpoch", COALESCE("localEvicted", 0) FROM "Mission" WHERE "id" = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    // Cold-stored missions are archived exclusively on ATC and must be completely
    // dropped from Desktop devices (never inserted or retained in local SQLite).
    if incoming_tier == "COLD_STORED" && status != "ACTIVE" {
        if prev_storage.is_some() {
            if let Ok(freed) = drop_cold_stored_mission_locally(state, id).await {
                tracing::info!(
                    "Dropped cold-stored mission {id} completely from desktop ({freed} bytes freed)"
                );
            }
        }
        return Ok(());
    }

    // A mission restored from ATC cold storage (epoch > 1) that is not yet cached locally
    // joins the device list as `localEvicted = 1` so operators can re-import it on demand.
    let initial_evicted = prev_storage.is_none() && incoming_epoch > 1;

    sqlx::query(
        r#"INSERT INTO "Mission"
           ("id","displayId","status","timer","scanStatus","pass","speed","createdAt","updatedAt","createdBy","updatedBy","dirty","previousTime","localEvicted","storageTier","storageEpoch","archiveSizeBytes","coldStoredAt")
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)
           ON CONFLICT ("id") DO UPDATE SET
             "displayId" = COALESCE(EXCLUDED."displayId", "Mission"."displayId"),
             "status" = EXCLUDED."status",
             "timer" = CASE WHEN EXCLUDED."timer" > "Mission"."timer" THEN EXCLUDED."timer" ELSE "Mission"."timer" END,
             "scanStatus" = EXCLUDED."scanStatus",
             "pass" = COALESCE(EXCLUDED."pass", "Mission"."pass"),
             "speed" = COALESCE(EXCLUDED."speed", "Mission"."speed"),
             "storageTier" = CASE
               WHEN EXCLUDED."storageEpoch" > COALESCE("Mission"."storageEpoch", 1) THEN EXCLUDED."storageTier"
               WHEN EXCLUDED."storageEpoch" = COALESCE("Mission"."storageEpoch", 1) AND (COALESCE("Mission"."storageTier", 'HOT') = 'COLD_STORED' OR EXCLUDED."storageTier" = 'COLD_STORED') THEN 'COLD_STORED'
               ELSE COALESCE("Mission"."storageTier", 'HOT')
             END,
             "storageEpoch" = MAX(COALESCE("Mission"."storageEpoch", 1), EXCLUDED."storageEpoch"),
             "archiveSizeBytes" = CASE
               WHEN EXCLUDED."storageEpoch" >= COALESCE("Mission"."storageEpoch", 1) THEN COALESCE(EXCLUDED."archiveSizeBytes", "Mission"."archiveSizeBytes")
               ELSE "Mission"."archiveSizeBytes"
             END,
             "coldStoredAt" = CASE
               WHEN EXCLUDED."storageTier" = 'HOT' AND EXCLUDED."storageEpoch" > COALESCE("Mission"."storageEpoch", 1) THEN NULL
               WHEN EXCLUDED."storageEpoch" >= COALESCE("Mission"."storageEpoch", 1) THEN COALESCE(EXCLUDED."coldStoredAt", "Mission"."coldStoredAt")
               ELSE "Mission"."coldStoredAt"
             END,
             "updatedAt" = CASE WHEN EXCLUDED."updatedAt" > "Mission"."updatedAt" THEN EXCLUDED."updatedAt" ELSE "Mission"."updatedAt" END,
             "updatedBy" = COALESCE(EXCLUDED."updatedBy", "Mission"."updatedBy")"#,
    )
    .bind(id)
    .bind(display_id)
    .bind(status)
    .bind(timer)
    .bind(scan_status)
    .bind(pass)
    .bind(speed)
    .bind(created_at)
    .bind(updated_at)
    .bind(created_by)
    .bind(updated_by)
    .bind(dirty)
    .bind(previous_time)
    .bind(initial_evicted)
    .bind(incoming_tier)
    .bind(incoming_epoch)
    .bind(archive_size_bytes)
    .bind(cold_stored_at)
    .execute(&state.db)
    .await?;

    Ok(())
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DesktopStoragePolicy {
    pub enabled: bool,
    pub max_local_missions: u32,
    pub max_disk_percent: u32,
}

impl Default for DesktopStoragePolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            max_local_missions: 15,
            max_disk_percent: 85,
        }
    }
}

pub async fn get_desktop_storage_policy(state: &AppState) -> DesktopStoragePolicy {
    let raw: Option<String> =
        sqlx::query_scalar(r#"SELECT "policyJson" FROM "StoragePolicy" WHERE "key" = 'desktop'"#)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    raw.and_then(|s| serde_json::from_str::<DesktopStoragePolicy>(&s).ok())
        .unwrap_or_default()
}

pub async fn save_desktop_storage_policy(
    state: &AppState,
    policy: &DesktopStoragePolicy,
) -> anyhow::Result<()> {
    let json_str = serde_json::to_string(policy)?;
    let now = crate::services::now_naive();
    sqlx::query(
        r#"INSERT INTO "StoragePolicy" ("key", "policyJson", "updatedAt")
           VALUES ('desktop', $1, $2)
           ON CONFLICT ("key") DO UPDATE SET "policyJson" = EXCLUDED."policyJson", "updatedAt" = EXCLUDED."updatedAt""#,
    )
    .bind(json_str)
    .bind(now)
    .execute(&state.db)
    .await?;
    Ok(())
}

async fn collect_cleared_image_hashes(state: &AppState, mission_id: i64) -> Vec<String> {
    let Ok(rows) = sqlx::query_as::<_, (String, String)>(
        r#"SELECT COALESCE("beforeClearImg", '[]'), COALESCE("afterClearImg", '[]')
           FROM "ClearedFod" WHERE "missionId" = $1"#,
    )
    .bind(mission_id)
    .fetch_all(&state.db)
    .await
    else {
        return Vec::new();
    };

    let mut hashes = std::collections::BTreeSet::new();
    for (before_json, after_json) in rows {
        for raw in [before_json, after_json] {
            if let Ok(arr) = serde_json::from_str::<Vec<String>>(&raw) {
                for sha in arr {
                    let clean = sha.trim();
                    if !clean.is_empty() {
                        hashes.insert(clean.to_string());
                    }
                }
            }
        }
    }
    hashes.into_iter().collect()
}

async fn cleanup_unreferenced_cleared_images(state: &AppState, hashes: Vec<String>) -> u64 {
    let mut freed = 0u64;
    for sha in hashes {
        if sha.contains("..") || sha.contains('/') || sha.contains('\\') {
            continue;
        }
        let pattern = format!("%{sha}%");
        let refs: i64 = sqlx::query_scalar(
            r#"SELECT COUNT(*) FROM "ClearedFod"
               WHERE "beforeClearImg" LIKE $1 OR "afterClearImg" LIKE $1"#,
        )
        .bind(&pattern)
        .fetch_one(&state.db)
        .await
        .unwrap_or(1);
        if refs == 0 {
            let p = std::path::Path::new("fod-images/mission").join(format!("{sha}.jpg"));
            if let Ok(meta) = tokio::fs::metadata(&p).await {
                let sz = meta.len();
                if tokio::fs::remove_file(&p).await.is_ok() {
                    freed += sz;
                }
            }
        }
    }
    freed
}

/// Frees local SQLite FOD payloads (`Fod`, `FodGroup`, `ClearedFod`) and `fod-images/mission/<id>`
/// while keeping the `"Mission"` metadata row with `localEvicted = 1`.
/// Returns `(bytes_freed, rows_removed)`.
pub async fn purge_local_mission_data(
    state: &AppState,
    mission_id: i64,
    force_dirty: bool,
) -> anyhow::Result<(u64, u64)> {
    let status: Option<String> =
        sqlx::query_scalar(r#"SELECT "status" FROM "Mission" WHERE "id" = $1"#)
            .bind(mission_id)
            .fetch_optional(&state.db)
            .await?;
    if status.as_deref() == Some("ACTIVE") {
        anyhow::bail!("Cannot free storage for an ACTIVE mission — terminate it first");
    }

    if !force_dirty {
        let dirty_cnt: i64 = sqlx::query_scalar(
            r#"SELECT COUNT(*) FROM "FodGroup" WHERE "missionId" = $1 AND COALESCE("dirty", 0) = 1"#,
        )
        .bind(mission_id)
        .fetch_one(&state.db)
        .await
        .unwrap_or(0);
        if dirty_cnt > 0 {
            anyhow::bail!(
                "Mission {mission_id} has {dirty_cnt} unsynced local decision(s) — sync before freeing storage"
            );
        }
    }

    let cleared_hashes = collect_cleared_image_hashes(state, mission_id).await;

    let mut tx = state.db.begin().await?;
    let fods = sqlx::query(r#"DELETE FROM "Fod" WHERE "missionId" = $1"#)
        .bind(mission_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    let groups = sqlx::query(r#"DELETE FROM "FodGroup" WHERE "missionId" = $1"#)
        .bind(mission_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    let cleared = sqlx::query(r#"DELETE FROM "ClearedFod" WHERE "missionId" = $1"#)
        .bind(mission_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    sqlx::query(
        r#"UPDATE "Mission" SET "localEvicted" = 1, "updatedAt" = $2 WHERE "id" = $1"#,
    )
    .bind(mission_id)
    .bind(crate::services::now_naive())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&state.db)
        .await;

    clear_viewed_mission_if(mission_id);
    clear_mission_sync_cursor(mission_id);
    crate::realtime::sse::stop_retrive_streams_for_mission(state, mission_id).await;

    let image_dir = std::path::Path::new("fod-images/mission").join(mission_id.to_string());
    let mut dir_bytes = crate::archive::dir_size_bytes(&image_dir).await;
    if image_dir.exists() {
        let _ = tokio::fs::remove_dir_all(&image_dir).await;
    }
    dir_bytes += cleanup_unreferenced_cleared_images(state, cleared_hashes).await;

    state.emit_gui(
        "update",
        &json!({
            "type": "mission_freed",
            "missionId": mission_id,
        }),
    );

    Ok((dir_bytes, fods + groups + cleared))
}

/// Completely drops a cold-stored mission from Desktop SQLite (`Fod`, `FodGroup`,
/// `ClearedFod`, AND the `"Mission"` row itself) plus its local image cache.
/// Returns bytes freed on disk.
pub async fn drop_cold_stored_mission_locally(
    state: &AppState,
    mission_id: i64,
) -> anyhow::Result<u64> {
    let status: Option<String> =
        sqlx::query_scalar(r#"SELECT "status" FROM "Mission" WHERE "id" = $1"#)
            .bind(mission_id)
            .fetch_optional(&state.db)
            .await?;
    if status.as_deref() == Some("ACTIVE") {
        anyhow::bail!("Cannot drop an ACTIVE mission");
    }

    let dirty_cnt: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM "FodGroup" WHERE "missionId" = $1 AND COALESCE("dirty", 0) = 1"#,
    )
    .bind(mission_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);
    if dirty_cnt > 0 {
        anyhow::bail!("Mission {mission_id} has {dirty_cnt} unsynced local decision(s)");
    }

    let cleared_hashes = collect_cleared_image_hashes(state, mission_id).await;

    let mut tx = state.db.begin().await?;
    sqlx::query(r#"DELETE FROM "Fod" WHERE "missionId" = $1"#)
        .bind(mission_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"DELETE FROM "FodGroup" WHERE "missionId" = $1"#)
        .bind(mission_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"DELETE FROM "ClearedFod" WHERE "missionId" = $1"#)
        .bind(mission_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"DELETE FROM "Mission" WHERE "id" = $1"#)
        .bind(mission_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&state.db)
        .await;

    clear_viewed_mission_if(mission_id);
    clear_mission_sync_cursor(mission_id);
    crate::realtime::sse::stop_retrive_streams_for_mission(state, mission_id).await;

    let image_dir = std::path::Path::new("fod-images/mission").join(mission_id.to_string());
    let mut dir_bytes = crate::archive::dir_size_bytes(&image_dir).await;
    if image_dir.exists() {
        let _ = tokio::fs::remove_dir_all(&image_dir).await;
    }
    dir_bytes += cleanup_unreferenced_cleared_images(state, cleared_hashes).await;

    state.emit_gui(
        "update",
        &json!({
            "type": "mission_freed",
            "missionId": mission_id,
        }),
    );

    Ok(dir_bytes)
}

/// Ensures any mission marked `localEvicted = 1` (not ACTIVE) has zero stray SQLite rows
/// or cached frame images on startup (e.g. if an earlier sync populated them before the fix).
pub async fn cleanup_evicted_missions_on_startup(state: &AppState) {
    let Ok(evicted_ids) = sqlx::query_scalar::<_, i64>(
        r#"SELECT "id" FROM "Mission" WHERE COALESCE("localEvicted", 0) = 1 AND "status" != 'ACTIVE'"#,
    )
    .fetch_all(&state.db)
    .await
    else {
        return;
    };

    for mid in evicted_ids {
        let hashes = collect_cleared_image_hashes(state, mid).await;
        let _ = sqlx::query(r#"DELETE FROM "Fod" WHERE "missionId" = $1"#)
            .bind(mid)
            .execute(&state.db)
            .await;
        let _ = sqlx::query(r#"DELETE FROM "FodGroup" WHERE "missionId" = $1"#)
            .bind(mid)
            .execute(&state.db)
            .await;
        let _ = sqlx::query(r#"DELETE FROM "ClearedFod" WHERE "missionId" = $1"#)
            .bind(mid)
            .execute(&state.db)
            .await;
        let image_dir = std::path::Path::new("fod-images/mission").join(mid.to_string());
        if image_dir.exists() {
            let _ = tokio::fs::remove_dir_all(&image_dir).await;
        }
        let _ = cleanup_unreferenced_cleared_images(state, hashes).await;
    }
}

pub fn spawn_desktop_auto_storage_daemon(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let policy = get_desktop_storage_policy(&state).await;
            if !policy.enabled {
                continue;
            }
            let (_, _, _, usage_pct) =
                crate::archive::disk_usage_for_path(std::path::Path::new("fod-images/mission")).await;
            let viewed = current_viewed_mission_id();

            let local_missions: Vec<(i64,)> = sqlx::query_as(
                r#"SELECT "id" FROM "Mission"
                   WHERE COALESCE("localEvicted", 0) = 0
                     AND "status" != 'ACTIVE'
                     AND "id" != $1
                   ORDER BY "createdAt" ASC, "id" ASC"#,
            )
            .bind(viewed)
            .fetch_all(&state.db)
            .await
            .unwrap_or_default();

            let total_local = local_missions.len() as u32;
            let over_disk = usage_pct >= policy.max_disk_percent as f64;
            let mut excess = total_local.saturating_sub(policy.max_local_missions);

            for (mid,) in local_missions {
                if !over_disk && excess == 0 {
                    break;
                }
                if let Ok((freed, _)) = purge_local_mission_data(&state, mid, false).await {
                    tracing::info!(
                        "Desktop auto-free evicted mission {mid} ({freed} bytes freed)"
                    );
                    excess = excess.saturating_sub(1);
                    if over_disk {
                        break;
                    }
                }
            }
        }
    });
}

/// Prisma `clearedFod.findFirst({where:{missionId, groupId}})` serialized to JSON
/// (camelCase + iso millis, via the ClearedFod Serialize impl), or null.
async fn fetch_cleared_fod_json(
    state: &AppState,
    mission_id: i64,
    group_id: i32,
) -> anyhow::Result<Value> {
    let row = sqlx::query_as::<_, ClearedFod>(
        r#"SELECT * FROM "ClearedFod" WHERE "missionId" = $1 AND "groupId" = $2 LIMIT 1"#,
    )
    .bind(mission_id)
    .bind(group_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(match row {
        Some(c) => serde_json::to_value(c)?,
        None => Value::Null,
    })
}

/// Prisma `clearedFod.upsert({where:{groupId_missionId}, create: <json>, update: {}})`.
/// Defensive insert from a car-backend ClearedFod object; ON CONFLICT DO NOTHING.
async fn upsert_cleared_fod(state: &AppState, cf: &Value) -> anyhow::Result<()> {
    let (Some(gid), Some(mid)) = (
        cf.get("groupId").and_then(Value::as_i64),
        cf.get("missionId").and_then(Value::as_i64),
    ) else {
        return Ok(()); // missing keys → nothing to key on
    };
    let id = cf
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let status = cf.get("status").and_then(Value::as_str).unwrap_or("found");
    let location = cf
        .get("location")
        .cloned()
        .unwrap_or(Value::Object(Default::default()));
    let before: Vec<String> = str_array(cf.get("beforeClearImg"));
    let after: Vec<String> = str_array(cf.get("afterClearImg"));
    let now = crate::services::now_naive();
    let created_at = cf
        .get("createdAt")
        .and_then(crate::services::parse_js_date)
        .unwrap_or(now);
    let created_by = cf.get("createdBy").and_then(Value::as_str);
    let updated_by = cf.get("updatedBy").and_then(Value::as_str);

    sqlx::query(
        r#"INSERT INTO "ClearedFod"
           ("id","status","beforeClearImg","afterClearImg","location","groupId","missionId","createdAt","updatedAt","createdBy","updatedBy","dirty")
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, false)
           ON CONFLICT ("groupId","missionId") DO NOTHING"#,
    )
    .bind(id)
    .bind(status)
    .bind(sqlx::types::Json(&before))
    .bind(sqlx::types::Json(&after))
    .bind(location)
    .bind(gid as i32)
    .bind(mid)
    .bind(created_at)
    .bind(now)
    .bind(created_by)
    .bind(updated_by)
    .execute(&state.db)
    .await?;
    Ok(())
}

fn str_array(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

pub fn spawn_user_sync_service(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(3));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut cycle: u64 = 0;
        loop {
            ticker.tick().await;
            cycle = cycle.wrapping_add(1);
            let full_reconcile = cycle == 1 || (cycle % 5) == 0;
            if let Err(e) = sync_users_cycle(&state, full_reconcile).await {
                tracing::debug!("User sync cycle warning: {e}");
            }
            if let Err(e) = sync_mission_templates_cycle(&state, full_reconcile).await {
                tracing::debug!("MissionTemplate sync cycle warning: {e}");
            }
        }
    });
}

async fn sync_users_cycle(state: &AppState, full_reconcile: bool) -> anyhow::Result<()> {
    // 1. Push any dirty users in zoid_client to upstream Car/ATC
    let dirty_users = sqlx::query_as::<_, crate::models::User>(
        r#"SELECT * FROM "User" WHERE "dirty" = true"#,
    )
    .fetch_all(&state.db)
    .await?;

    for user in dirty_users {
        if crate::services::push_user_to_upstream(state, &user).await {
            let _ = sqlx::query(r#"UPDATE "User" SET "dirty" = false WHERE "id" = $1"#)
                .bind(&user.id)
                .execute(&state.db)
                .await;
        }
    }

    // 2. Pull users from upstream Car/ATC
    let latest_ts: Option<sqlx::types::chrono::NaiveDateTime> = sqlx::query_scalar(
        r#"SELECT MAX("updatedAt") FROM "User""#,
    )
    .fetch_one(&state.db)
    .await?;

    let since_ms = latest_ts
        .map(|dt| dt.and_utc().timestamp_millis())
        .unwrap_or(0);

    let incoming = crate::services::pull_users_from_upstream(state, since_ms, full_reconcile).await;

    // Prune users identified as deleted in delta sync
    for del in incoming.deleted_usernames {
        let _ = sqlx::query(
            r#"DELETE FROM "User" WHERE ("username" = $1 OR LOWER("username") = LOWER($1)) AND COALESCE("dirty", false) = false"#,
        )
        .bind(&del)
        .execute(&state.db)
        .await;
    }

    // Full reconciliation: prune any local non-dirty user missing from upstream active users
    if let Some(active_names) = incoming.all_active_usernames.filter(|names| !names.is_empty()) {
        let local_users = sqlx::query_as::<_, (String, String)>(
            r#"SELECT "id", "username" FROM "User" WHERE COALESCE("dirty", false) = false"#,
        )
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

        for (local_id, local_name) in local_users {
            let exists_upstream = active_names.iter().any(|a| a.eq_ignore_ascii_case(&local_name));
            if !exists_upstream {
                tracing::info!("User '{}' ({}) deleted upstream; removing locally", local_name, local_id);
                let _ = sqlx::query(r#"DELETE FROM "User" WHERE "id" = $1"#)
                    .bind(&local_id)
                    .execute(&state.db)
                    .await;
            }
        }
    }

    for u in incoming.users {
        let role = match proto_defination::user::UserRole::try_from(u.role).unwrap_or(proto_defination::user::UserRole::Collector) {
            proto_defination::user::UserRole::SuperAdmin => "SUPER_ADMIN",
            proto_defination::user::UserRole::Admin => "ADMIN",
            proto_defination::user::UserRole::Operator => "OPERATOR",
            proto_defination::user::UserRole::Collector => "COLLECTOR",
            _ => "COLLECTOR",
        };

        let created_at = if u.created_at_ms > 0 {
            chrono::DateTime::from_timestamp_millis(u.created_at_ms)
                .map(|dt| dt.naive_utc())
                .unwrap_or_else(|| chrono::Utc::now().naive_utc())
        } else {
            chrono::Utc::now().naive_utc()
        };
        let updated_at = if u.updated_at_ms > 0 {
            chrono::DateTime::from_timestamp_millis(u.updated_at_ms)
                .map(|dt| dt.naive_utc())
                .unwrap_or_else(|| chrono::Utc::now().naive_utc())
        } else {
            chrono::Utc::now().naive_utc()
        };

        let id = if u.id.is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            u.id
        };

        let _ = sqlx::query(
            r#"
            INSERT INTO "User" ("id", "username", "firstName", "lastName", "password", "isActive", "role", "dirty", "createdAt", "updatedAt")
            VALUES ($1, $2, $3, $4, $5, $6, $7, false, $8, $9)
            ON CONFLICT ("username") DO UPDATE
            SET "firstName" = EXCLUDED."firstName",
                "lastName" = EXCLUDED."lastName",
                "password" = CASE WHEN EXCLUDED."password" != '' THEN EXCLUDED."password" ELSE "User"."password" END,
                "isActive" = EXCLUDED."isActive",
                "role" = EXCLUDED."role",
                "updatedAt" = EXCLUDED."updatedAt"
            WHERE "User"."updatedAt" <= EXCLUDED."updatedAt" AND COALESCE("User"."dirty", false) = false
            "#,
        )
        .bind(id)
        .bind(&u.username)
        .bind(&u.first_name)
        .bind(&u.last_name)
        .bind(&u.password_hash)
        .bind(u.is_active)
        .bind(role)
        .bind(created_at)
        .bind(updated_at)
        .execute(&state.db)
        .await;
    }

    Ok(())
}

async fn sync_mission_templates_cycle(state: &AppState, full_reconcile: bool) -> anyhow::Result<()> {
    // 1. Push any dirty mission templates in local SQLite to upstream Car/ATC
    let dirty_templates = sqlx::query_as::<_, crate::models::MissionTemplate>(
        r#"SELECT * FROM "MissionTemplate" WHERE "dirty" = true"#,
    )
    .fetch_all(&state.db)
    .await?;

    for tmpl in dirty_templates {
        if crate::services::push_mission_template_to_upstream(state, &tmpl).await {
            let _ = sqlx::query(r#"UPDATE "MissionTemplate" SET "dirty" = false WHERE "id" = $1"#)
                .bind(&tmpl.id)
                .execute(&state.db)
                .await;
        }
    }

    // 2. Pull mission templates from upstream Car/ATC
    let latest_ts: Option<sqlx::types::chrono::NaiveDateTime> = sqlx::query_scalar(
        r#"SELECT MAX("updatedAt") FROM "MissionTemplate""#,
    )
    .fetch_one(&state.db)
    .await?;

    let since_ms = latest_ts
        .map(|dt| dt.and_utc().timestamp_millis())
        .unwrap_or(0);

    let incoming =
        crate::services::pull_mission_templates_from_upstream(state, since_ms, full_reconcile)
            .await;

    for t in incoming {
        let created_at = if t.created_at_ms > 0 {
            chrono::DateTime::from_timestamp_millis(t.created_at_ms)
                .map(|dt| dt.naive_utc())
                .unwrap_or_else(|| chrono::Utc::now().naive_utc())
        } else {
            chrono::Utc::now().naive_utc()
        };
        let updated_at = if t.updated_at_ms > 0 {
            chrono::DateTime::from_timestamp_millis(t.updated_at_ms)
                .map(|dt| dt.naive_utc())
                .unwrap_or_else(|| chrono::Utc::now().naive_utc())
        } else {
            chrono::Utc::now().naive_utc()
        };

        let _ = sqlx::query(
            r#"
            INSERT INTO "MissionTemplate" (
                "id", "name", "description", "type", "speed", "pass", "overlap",
                "direction", "reverse", "boundaryPoints", "isCustom", "isDeleted",
                "dirty", "createdAt", "updatedAt"
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, false, $13, $14)
            ON CONFLICT ("id") DO UPDATE
            SET "name" = EXCLUDED."name",
                "description" = EXCLUDED."description",
                "type" = EXCLUDED."type",
                "speed" = EXCLUDED."speed",
                "pass" = EXCLUDED."pass",
                "overlap" = EXCLUDED."overlap",
                "direction" = EXCLUDED."direction",
                "reverse" = EXCLUDED."reverse",
                "boundaryPoints" = EXCLUDED."boundaryPoints",
                "isCustom" = EXCLUDED."isCustom",
                "isDeleted" = EXCLUDED."isDeleted",
                "updatedAt" = EXCLUDED."updatedAt"
            WHERE "MissionTemplate"."updatedAt" <= EXCLUDED."updatedAt"
              AND COALESCE("MissionTemplate"."dirty", false) = false
            "#,
        )
        .bind(&t.id)
        .bind(&t.name)
        .bind(&t.description)
        .bind(&t.template_type)
        .bind(t.speed)
        .bind(t.pass)
        .bind(t.overlap)
        .bind(&t.direction)
        .bind(t.reverse)
        .bind(&t.boundary_points_json)
        .bind(t.is_custom)
        .bind(t.is_deleted)
        .bind(created_at)
        .bind(updated_at)
        .execute(&state.db)
        .await;
    }

    Ok(())
}

// ─────────────────────────── coverage sync ───────────────────────────

/// Pull merged mission coverage from Car (or ATC fallback) into local SQLite
/// when `last_updated_ms` has advanced, then notify the frontend via `gui:coverage_updated`.
pub async fn sync_mission_coverage_once(state: &AppState, mission_id: i64) -> anyhow::Result<bool> {
    if mission_id <= 0 {
        return Ok(false);
    }

    let since_updated_ms: i64 = sqlx::query_scalar(
        r#"SELECT COALESCE("lastUpdatedMs", 0) FROM "MissionCoverage" WHERE "missionId" = ?1"#,
    )
    .bind(mission_id)
    .fetch_optional(&state.db)
    .await
    .unwrap_or(None)
    .unwrap_or(0);

    let mut ch = crate::services::get_grpc_channel(&state.cfg.car_backend_url).await;
    if ch.is_none() && state.cfg.atc_backend_url != state.cfg.car_backend_url {
        ch = crate::services::get_grpc_channel(&state.cfg.atc_backend_url).await;
    }
    let Some(channel) = ch else {
        return Ok(false);
    };

    let mut client =
        proto_defination::mission::mission_service_client::MissionServiceClient::new(channel);
    let resp = tokio::time::timeout(
        Duration::from_millis(2500),
        client.get_mission_coverage(tonic::Request::new(
            proto_defination::mission::GetMissionCoverageRequest {
                mission_id,
                since_updated_ms,
            },
        )),
    )
    .await
    .map_err(|_| anyhow::anyhow!("get_mission_coverage timed out"))??
    .into_inner();

    if !resp.has_coverage || resp.unchanged || resp.coverage_geojson.is_empty() {
        return Ok(false);
    }

    let geom_val: Value = serde_json::from_str(&resp.coverage_geojson).unwrap_or(Value::Null);
    if geom_val.is_null() {
        return Ok(false);
    }

    sqlx::query(
        r#"
        INSERT INTO "MissionCoverage" ("missionId", "coverageGeoJson", "coveredAreaSqM", "processedFrames", "lastUpdatedMs", "updatedAt")
        VALUES (?1, ?2, ?3, ?4, ?5, strftime('%Y-%m-%d %H:%M:%f', 'now'))
        ON CONFLICT("missionId") DO UPDATE SET
            "coverageGeoJson" = excluded."coverageGeoJson",
            "coveredAreaSqM" = excluded."coveredAreaSqM",
            "processedFrames" = excluded."processedFrames",
            "lastUpdatedMs" = excluded."lastUpdatedMs",
            "updatedAt" = excluded."updatedAt"
        "#,
    )
    .bind(mission_id)
    .bind(&resp.coverage_geojson)
    .bind(resp.covered_area_sq_m)
    .bind(resp.processed_frames)
    .bind(resp.last_updated_ms)
    .execute(&state.db)
    .await?;

    state.emit_gui(
        "coverage_updated",
        &json!({
            "missionId": mission_id.to_string(),
            "coverageGeometry": geom_val,
            "coveredAreaSqM": resp.covered_area_sq_m,
            "processedFrames": resp.processed_frames,
            "lastUpdated": resp.last_updated_ms,
        }),
    );

    Ok(true)
}

/// Periodically syncs merged coverage polygons for the active mission from
/// Car/ATC into local SQLite at a gentle 2s cadence.
pub fn spawn_coverage_sync_service(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(2000));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let active_id: Option<i64> = sqlx::query_scalar(
                r#"SELECT "id" FROM "Mission" WHERE "status" = 'ACTIVE' ORDER BY "id" DESC LIMIT 1"#,
            )
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);

            if let Some(mid) = active_id {
                if let Err(e) = sync_mission_coverage_once(&state, mid).await {
                    tracing::debug!("coverage sync tick skipped: {e}");
                }
            }
        }
    });
}

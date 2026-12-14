use crate::Db;
use crate::models::{
    AppliedCommandRow, ChangeLogRow, ClearedFodRow, FleetStoragePolicy, FodGroupActionRow,
    FodGroupRow, FodGroupStatus, FodRow, GroupWrite, MissionCoverageRow, MissionRow,
    MissionScanStatus, MissionStatus, MissionTemplateRow, UserRole, UserRow,
};
use uuid::Uuid;
use zoid_core::{Result, ZoidError};

fn db_err(e: sqlx::Error) -> ZoidError {
    ZoidError::Database(e.to_string())
}

impl Db {
    // ----------------- Mission Queries -----------------

    pub async fn get_mission(&self, id: i64) -> Result<Option<MissionRow>> {
        sqlx::query_as::<_, MissionRow>("SELECT * FROM missions WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_active_mission(&self) -> Result<Option<MissionRow>> {
        sqlx::query_as::<_, MissionRow>(
            "SELECT * FROM missions WHERE status = 'ACTIVE' ORDER BY created_at DESC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn create_mission(
        &self,
        id: i64,
        speed: Option<i32>,
        pass: Option<i32>,
    ) -> Result<MissionRow> {
        sqlx::query_as::<_, MissionRow>(
            r#"
            INSERT INTO missions (id, status, scan_status, speed, pass, display_id)
            VALUES ($1, 'ACTIVE', 'PAUSE', $2, $3, COALESCE((SELECT MAX(display_id) FROM missions), 0) + 1)
            RETURNING *
            "#,
        )
        .bind(id)
        .bind(speed)
        .bind(pass)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn update_mission(
        &self,
        mission_id: i64,
        status: Option<MissionStatus>,
        scan_status: Option<MissionScanStatus>,
        timer: Option<i64>,
        speed: Option<i32>,
        pass: Option<i32>,
    ) -> Result<MissionRow> {
        sqlx::query_as::<_, MissionRow>(
            r#"
            UPDATE missions
            SET
                status = COALESCE($2, status),
                scan_status = COALESCE($3, scan_status),
                timer = COALESCE($4, timer),
                speed = COALESCE($5, speed),
                pass = COALESCE($6, pass),
                updated_at = now()
            WHERE id = $1
            RETURNING *
            "#,
        )
        .bind(mission_id)
        .bind(status)
        .bind(scan_status)
        .bind(timer)
        .bind(speed)
        .bind(pass)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn update_scan_status(
        &self,
        mission_id: i64,
        status: MissionScanStatus,
    ) -> Result<()> {
        sqlx::query("UPDATE missions SET scan_status = $1, updated_at = now() WHERE id = $2")
            .bind(status)
            .bind(mission_id)
            .execute(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn increment_mission_timer(&self, mission_id: i64, delta_seconds: i64) -> Result<()> {
        if delta_seconds <= 0 {
            return Ok(());
        }
        sqlx::query(
            "UPDATE missions SET timer = timer + $2, updated_at = now() WHERE id = $1 AND status = 'ACTIVE'",
        )
        .bind(mission_id)
        .bind(delta_seconds)
        .execute(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn terminate_mission(&self, mission_id: i64) -> Result<()> {
        sqlx::query(
            "UPDATE missions SET status = 'TERMINATED', scan_status = 'PAUSE', updated_at = now() WHERE id = $1",
        )
        .bind(mission_id)
        .execute(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn list_missions(&self, limit: i64, offset: i64) -> Result<(Vec<MissionRow>, i64)> {
        let total: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM missions")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))?;

        let rows = sqlx::query_as::<_, MissionRow>(
            "SELECT * FROM missions ORDER BY created_at DESC LIMIT $1 OFFSET $2",
        )
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok((rows, total.0))
    }

    pub async fn get_mission_stats(&self, mission_id: i64) -> Result<(i64, i64)> {
        let group_count: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM fod_groups WHERE mission_id = $1")
                .bind(mission_id)
                .fetch_one(&self.pool)
                .await
                .map_err(|e| ZoidError::Database(e.to_string()))?;

        let fod_count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM fods WHERE mission_id = $1")
            .bind(mission_id)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok((group_count.0, fod_count.0))
    }

    // ----------------- FOD Group Queries -----------------

    pub async fn get_fod_group(
        &self,
        mission_id: i64,
        group_id: i64,
    ) -> Result<Option<FodGroupRow>> {
        sqlx::query_as::<_, FodGroupRow>(
            "SELECT * FROM fod_groups WHERE mission_id = $1 AND group_id = $2",
        )
        .bind(mission_id)
        .bind(group_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_group_count(&self, mission_id: i64) -> Result<i64> {
        let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM fod_groups WHERE mission_id = $1")
            .bind(mission_id)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))?;
        Ok(count.0)
    }

    pub async fn list_fod_groups(
        &self,
        mission_id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<FodGroupRow>, i64)> {
        self.list_fod_groups_since(mission_id, limit, offset, None).await
    }

    pub async fn list_fod_groups_since(
        &self,
        mission_id: i64,
        limit: i64,
        offset: i64,
        updated_since: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(Vec<FodGroupRow>, i64)> {
        if let Some(since) = updated_since {
            let total: (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM fod_groups WHERE mission_id = $1 AND updated_at > $2",
            )
            .bind(mission_id)
            .bind(since)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))?;

            let rows = sqlx::query_as::<_, FodGroupRow>(
                "SELECT * FROM fod_groups WHERE mission_id = $1 AND updated_at > $2 ORDER BY updated_at ASC, group_id ASC LIMIT $3 OFFSET $4",
            )
            .bind(mission_id)
            .bind(since)
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))?;

            Ok((rows, total.0))
        } else {
            let total: (i64,) =
                sqlx::query_as("SELECT COUNT(*) FROM fod_groups WHERE mission_id = $1")
                    .bind(mission_id)
                    .fetch_one(&self.pool)
                    .await
                    .map_err(|e| ZoidError::Database(e.to_string()))?;

            let rows = sqlx::query_as::<_, FodGroupRow>(
                "SELECT * FROM fod_groups WHERE mission_id = $1 ORDER BY group_id ASC LIMIT $2 OFFSET $3",
            )
            .bind(mission_id)
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))?;

            Ok((rows, total.0))
        }
    }

    pub async fn upsert_fod_group(
        &self,
        mission_id: i64,
        group_id: i64,
        biggest_fod: Option<Uuid>,
        biggest_fod_size: Option<f64>,
    ) -> Result<FodGroupRow> {
        sqlx::query_as::<_, FodGroupRow>(
            r#"
            INSERT INTO fod_groups (mission_id, group_id, status, version, biggest_fod, biggest_fod_size)
            VALUES ($1, $2, 'NEW', 0, $3, $4)
            ON CONFLICT (mission_id, group_id) DO UPDATE
            SET
                biggest_fod = CASE
                    WHEN EXCLUDED.biggest_fod_size > COALESCE(fod_groups.biggest_fod_size, 0)
                    THEN EXCLUDED.biggest_fod
                    ELSE fod_groups.biggest_fod
                END,
                biggest_fod_size = CASE
                    WHEN EXCLUDED.biggest_fod_size > COALESCE(fod_groups.biggest_fod_size, 0)
                    THEN EXCLUDED.biggest_fod_size
                    ELSE fod_groups.biggest_fod_size
                END,
                updated_at = now()
            RETURNING *
            "#,
        )
        .bind(mission_id)
        .bind(group_id)
        .bind(biggest_fod)
        .bind(biggest_fod_size)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    /// Atomically read → decide → write one group's versioned status.
    ///
    /// The row is locked (`SELECT … FOR UPDATE`) while `decide` runs, so two
    /// concurrent writers (operator UI + replication) can never both build on
    /// the same base vector. `decide` returns the state to persist (or None to
    /// leave the row untouched) plus any value the caller wants back.
    ///
    /// Returns None if the group does not exist, otherwise
    /// `(before, after_if_written, extra)`.
    pub async fn mutate_fod_group<T, F>(
        &self,
        mission_id: i64,
        group_id: i64,
        decide: F,
    ) -> Result<Option<(FodGroupRow, Option<FodGroupRow>, T)>>
    where
        F: FnOnce(&FodGroupRow) -> (Option<GroupWrite>, T),
    {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let current = sqlx::query_as::<_, FodGroupRow>(
            "SELECT * FROM fod_groups WHERE mission_id = $1 AND group_id = $2 FOR UPDATE",
        )
        .bind(mission_id)
        .bind(group_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;

        let Some(current) = current else {
            tx.rollback().await.map_err(db_err)?;
            return Ok(None);
        };

        let (write, extra) = decide(&current);
        let after = match write {
            None => None,
            Some(w) => {
                let status = FodGroupStatus::from(w.state.status);
                let row = sqlx::query_as::<_, FodGroupRow>(
                    r#"
                    UPDATE fod_groups
                    SET status = $1, vv = $2, version = $3, decided_at_ms = $4,
                        updated_by = $5, dirty = $6, updated_at = now()
                    WHERE mission_id = $7 AND group_id = $8
                    RETURNING *
                    "#,
                )
                .bind(status)
                .bind(sqlx::types::Json(&w.state.vv))
                .bind(zoid_replication::vv_sum(&w.state.vv))
                .bind(w.state.decided_at_ms)
                .bind(&w.state.updated_by)
                .bind(w.dirty)
                .bind(mission_id)
                .bind(group_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?;
                Some(row)
            }
        };
        tx.commit().await.map_err(db_err)?;
        Ok(Some((current, after, extra)))
    }

    /// Record a user/operator action that changed a FOD group's status (Car & ATC audit trail).
    pub async fn record_group_action(
        &self,
        mission_id: i64,
        group_id: i64,
        from_status: &str,
        to_status: &str,
        actor: &str,
        decided_at_ms: i64,
        command_id: &str,
    ) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO fod_group_actions
                (mission_id, group_id, from_status, to_status, actor, decided_at_ms, command_id)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            "#,
        )
        .bind(mission_id)
        .bind(group_id)
        .bind(from_status)
        .bind(to_status)
        .bind(actor)
        .bind(decided_at_ms)
        .bind(command_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    /// Replica-side groups whose local decision has not yet been acknowledged
    /// by the primary.
    pub async fn list_dirty_fod_groups(&self, limit: i64) -> Result<Vec<FodGroupRow>> {
        sqlx::query_as::<_, FodGroupRow>(
            "SELECT * FROM fod_groups WHERE dirty ORDER BY updated_at LIMIT $1",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Insert a group received from another node with its full versioned
    /// state. No-op if the group already exists. Returns true if inserted.
    pub async fn insert_replicated_group_if_absent(
        &self,
        g: &proto_defination::fod_group::FodGroupEntity,
        dirty: bool,
    ) -> Result<bool> {
        let v = crate::models::versioned_from_proto(g);
        let biggest_fod = g.biggest_fod.as_ref().and_then(|u| Uuid::parse_str(u).ok());
        let inserted = sqlx::query_scalar::<_, i64>(
            r#"
            INSERT INTO fod_groups (mission_id, group_id, status, version, vv, decided_at_ms,
                                    updated_by, dirty, biggest_fod, biggest_fod_size)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
            ON CONFLICT (mission_id, group_id) DO NOTHING
            RETURNING id
            "#,
        )
        .bind(g.mission_id)
        .bind(g.group_id)
        .bind(FodGroupStatus::from(v.status))
        .bind(zoid_replication::vv_sum(&v.vv))
        .bind(sqlx::types::Json(&v.vv))
        .bind(v.decided_at_ms)
        .bind(&v.updated_by)
        .bind(dirty)
        .bind(biggest_fod)
        .bind(g.biggest_fod_size)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(inserted.is_some())
    }

    /// Biggest-FOD metadata is ingest-owned (car) and independent of the
    /// operator status, so it is merged separately: keep the larger one.
    pub async fn merge_group_biggest_fod(
        &self,
        mission_id: i64,
        group_id: i64,
        biggest_fod: Option<&str>,
        biggest_fod_size: Option<f64>,
    ) -> Result<()> {
        let (Some(fod), Some(size)) = (
            biggest_fod.and_then(|u| Uuid::parse_str(u).ok()),
            biggest_fod_size,
        ) else {
            return Ok(());
        };
        sqlx::query(
            r#"
            UPDATE fod_groups SET biggest_fod = $3, biggest_fod_size = $4
            WHERE mission_id = $1 AND group_id = $2
              AND (biggest_fod_size IS NULL OR biggest_fod_size < $4)
            "#,
        )
        .bind(mission_id)
        .bind(group_id)
        .bind(fod)
        .bind(size)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    // ----------------- FOD Queries -----------------

    pub async fn get_fod(&self, id: Uuid) -> Result<Option<FodRow>> {
        sqlx::query_as::<_, FodRow>("SELECT * FROM fods WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_fods_by_ids(&self, ids: &[Uuid]) -> Result<Vec<FodRow>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        sqlx::query_as::<_, FodRow>("SELECT * FROM fods WHERE id = ANY($1)")
            .bind(ids)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_biggest_fod_for_group(
        &self,
        mission_id: i64,
        group_id: i64,
    ) -> Result<Option<FodRow>> {
        sqlx::query_as::<_, FodRow>(
            "SELECT * FROM fods WHERE mission_id = $1 AND group_id = $2 ORDER BY size DESC, captured_at ASC LIMIT 1",
        )
        .bind(mission_id)
        .bind(group_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_fods_for_group(
        &self,
        mission_id: i64,
        group_id: i64,
        excluded_ids: &[Uuid],
    ) -> Result<Vec<FodRow>> {
        if excluded_ids.is_empty() {
            sqlx::query_as::<_, FodRow>(
                "SELECT * FROM fods WHERE mission_id = $1 AND group_id = $2 ORDER BY captured_at ASC",
            )
            .bind(mission_id)
            .bind(group_id)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))
        } else {
            sqlx::query_as::<_, FodRow>(
                "SELECT * FROM fods WHERE mission_id = $1 AND group_id = $2 AND id != ALL($3) ORDER BY captured_at ASC",
            )
            .bind(mission_id)
            .bind(group_id)
            .bind(excluded_ids)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))
        }
    }

    pub async fn get_biggest_fods_for_mission(&self, mission_id: i64) -> Result<Vec<FodRow>> {
        sqlx::query_as::<_, FodRow>(
            r#"
            SELECT DISTINCT ON (group_id) *
            FROM fods
            WHERE mission_id = $1
            ORDER BY group_id, size DESC, captured_at ASC
            "#,
        )
        .bind(mission_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn insert_fod(&self, fod: &FodRow) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO fods (
                id, mission_id, group_id, sysid, cam_id,
                lat, lon, sd, confidence, class,
                velocity, size, image_sha256, image_size,
                frame_missing, captured_at, created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(fod.id)
        .bind(fod.mission_id)
        .bind(fod.group_id)
        .bind(&fod.sysid)
        .bind(&fod.cam_id)
        .bind(fod.lat)
        .bind(fod.lon)
        .bind(fod.sd)
        .bind(fod.confidence)
        .bind(&fod.class)
        .bind(fod.velocity)
        .bind(fod.size)
        .bind(&fod.image_sha256)
        .bind(fod.image_size)
        .bind(fod.frame_missing)
        .bind(fod.captured_at)
        .bind(fod.created_at)
        .execute(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(())
    }

    /// Inserts a batch of FOD detections and updates their corresponding groups inside a single
    /// database transaction for high-throughput ingest (e.g. 1800 FOD/s).
    pub async fn ingest_fod_batch(
        &self,
        mission_id: i64,
        fods: &[FodRow],
    ) -> Result<(u32, u32, Vec<FodGroupRow>)> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let mut accepted = 0u32;
        let mut duplicates = 0u32;
        let mut group_biggest: std::collections::BTreeMap<i64, (Uuid, f64)> =
            std::collections::BTreeMap::new();

        for fod in fods {
            let res = sqlx::query(
                r#"
                INSERT INTO fods (
                    id, mission_id, group_id, sysid, cam_id,
                    lat, lon, sd, confidence, class,
                    velocity, size, image_sha256, image_size,
                    frame_missing, captured_at, created_at
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
                ON CONFLICT (id) DO NOTHING
                "#,
            )
            .bind(fod.id)
            .bind(fod.mission_id)
            .bind(fod.group_id)
            .bind(&fod.sysid)
            .bind(&fod.cam_id)
            .bind(fod.lat)
            .bind(fod.lon)
            .bind(fod.sd)
            .bind(fod.confidence)
            .bind(&fod.class)
            .bind(fod.velocity)
            .bind(fod.size)
            .bind(&fod.image_sha256)
            .bind(fod.image_size)
            .bind(fod.frame_missing)
            .bind(fod.captured_at)
            .bind(fod.created_at)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

            if res.rows_affected() == 0 {
                duplicates += 1;
                continue;
            }

            accepted += 1;
            let entry = group_biggest
                .entry(fod.group_id)
                .or_insert((fod.id, fod.size));
            if fod.size > entry.1 {
                *entry = (fod.id, fod.size);
            }
        }

        let mut updated_groups = Vec::with_capacity(group_biggest.len());
        for (group_id, (biggest_fod, biggest_size)) in group_biggest {
            let group_row = sqlx::query_as::<_, FodGroupRow>(
                r#"
                INSERT INTO fod_groups (mission_id, group_id, status, version, biggest_fod, biggest_fod_size)
                VALUES ($1, $2, 'NEW', 0, $3, $4)
                ON CONFLICT (mission_id, group_id) DO UPDATE
                SET
                    biggest_fod = CASE
                        WHEN EXCLUDED.biggest_fod_size > COALESCE(fod_groups.biggest_fod_size, 0)
                        THEN EXCLUDED.biggest_fod
                        ELSE fod_groups.biggest_fod
                    END,
                    biggest_fod_size = CASE
                        WHEN EXCLUDED.biggest_fod_size > COALESCE(fod_groups.biggest_fod_size, 0)
                        THEN EXCLUDED.biggest_fod_size
                        ELSE fod_groups.biggest_fod_size
                    END,
                    updated_at = now()
                RETURNING *
                "#,
            )
            .bind(mission_id)
            .bind(group_id)
            .bind(Some(biggest_fod))
            .bind(Some(biggest_size))
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;

            let rep_fod_id = group_row.biggest_fod.unwrap_or(biggest_fod);
            let _ = sqlx::query(
                "INSERT INTO change_log (seq, entity, entity_key) VALUES (nextval('change_seq'), 3, $1)",
            )
            .bind(format!("{}:{}", mission_id, rep_fod_id))
            .execute(&mut *tx)
            .await;

            let _ = sqlx::query(
                "INSERT INTO change_log (seq, entity, entity_key) VALUES (nextval('change_seq'), 2, $1)",
            )
            .bind(format!("{}:{}", mission_id, group_id))
            .execute(&mut *tx)
            .await;

            updated_groups.push(group_row);
        }

        tx.commit().await.map_err(db_err)?;
        Ok((accepted, duplicates, updated_groups))
    }

    // ----------------- Cleared FOD Queries -----------------

    pub async fn get_cleared_fod(
        &self,
        mission_id: i64,
        group_id: i64,
    ) -> Result<Option<ClearedFodRow>> {
        sqlx::query_as::<_, ClearedFodRow>(
            "SELECT * FROM cleared_fods WHERE mission_id = $1 AND group_id = $2 ORDER BY created_at DESC LIMIT 1",
        )
        .bind(mission_id)
        .bind(group_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn list_cleared_fods_for_mission(
        &self,
        mission_id: i64,
    ) -> Result<Vec<ClearedFodRow>> {
        sqlx::query_as::<_, ClearedFodRow>(
            "SELECT * FROM cleared_fods WHERE mission_id = $1 ORDER BY created_at DESC",
        )
        .bind(mission_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn insert_cleared_fod(&self, cleared: &ClearedFodRow) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO cleared_fods (
                id, mission_id, group_id, status,
                before_image_sha256, after_image_sha256,
                lat, lon, sd, created_at, created_by
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
            ON CONFLICT (id) DO UPDATE SET
                status = EXCLUDED.status,
                before_image_sha256 = CASE
                    WHEN array_length(EXCLUDED.before_image_sha256, 1) > 0 THEN EXCLUDED.before_image_sha256
                    ELSE cleared_fods.before_image_sha256
                END,
                after_image_sha256 = CASE
                    WHEN array_length(EXCLUDED.after_image_sha256, 1) > 0 THEN EXCLUDED.after_image_sha256
                    ELSE cleared_fods.after_image_sha256
                END,
                lat = EXCLUDED.lat,
                lon = EXCLUDED.lon,
                sd = EXCLUDED.sd,
                created_by = COALESCE(EXCLUDED.created_by, cleared_fods.created_by)
            "#,
        )
        .bind(cleared.id)
        .bind(cleared.mission_id)
        .bind(cleared.group_id)
        .bind(&cleared.status)
        .bind(&cleared.before_image_sha256)
        .bind(&cleared.after_image_sha256)
        .bind(cleared.lat)
        .bind(cleared.lon)
        .bind(cleared.sd)
        .bind(cleared.created_at)
        .bind(&cleared.created_by)
        .execute(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(())
    }

    // ----------------- Replication & Change Log -----------------

    pub async fn append_change(&self, entity: i16, entity_key: &str) -> Result<i64> {
        let row: (i64,) = sqlx::query_as(
            r#"
            INSERT INTO change_log (seq, entity, entity_key)
            VALUES (nextval('change_seq'), $1, $2)
            RETURNING seq
            "#,
        )
        .bind(entity)
        .bind(entity_key)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(row.0)
    }

    pub async fn get_changes_since(&self, since_seq: i64, limit: i64) -> Result<Vec<ChangeLogRow>> {
        sqlx::query_as::<_, ChangeLogRow>(
            "SELECT * FROM change_log WHERE seq > $1 ORDER BY seq ASC LIMIT $2",
        )
        .bind(since_seq)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_head_seq(&self) -> Result<i64> {
        let row: Option<(Option<i64>,)> = sqlx::query_as("SELECT MAX(seq) FROM change_log")
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(row.and_then(|r| r.0).unwrap_or(0))
    }

    pub async fn record_applied_command(
        &self,
        cmd_id: Uuid,
        outcome: i16,
        group_version: i64,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO applied_commands (command_id, outcome, group_version) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
        )
        .bind(cmd_id)
        .bind(outcome)
        .bind(group_version)
        .execute(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(())
    }

    pub async fn get_applied_command(&self, cmd_id: Uuid) -> Result<Option<AppliedCommandRow>> {
        sqlx::query_as::<_, AppliedCommandRow>(
            "SELECT * FROM applied_commands WHERE command_id = $1",
        )
        .bind(cmd_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    // ----------------- Replica Helpers -----------------

    pub async fn get_upstream_cursor(&self, node_id: &str) -> Result<i64> {
        let row: Option<(i64,)> =
            sqlx::query_as("SELECT cursor FROM upstream_cursor WHERE upstream_node_id = $1")
                .bind(node_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(row.map(|r| r.0).unwrap_or(0))
    }

    pub async fn update_upstream_cursor(&self, node_id: &str, cursor: i64) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO upstream_cursor (upstream_node_id, cursor, updated_at)
            VALUES ($1, $2, now())
            ON CONFLICT (upstream_node_id) DO UPDATE
            SET cursor = EXCLUDED.cursor, updated_at = now()
            "#,
        )
        .bind(node_id)
        .bind(cursor)
        .execute(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(())
    }

    pub async fn upsert_replicated_mission(
        &self,
        m: &proto_defination::mission::MissionDetail,
    ) -> Result<()> {
        let status = proto_defination::common::MissionStatus::try_from(m.status)
            .map(MissionStatus::from)
            .unwrap_or(MissionStatus::Active);
        let scan = proto_defination::common::MissionScanStatus::try_from(m.scan_status)
            .map(MissionScanStatus::from)
            .unwrap_or(MissionScanStatus::Pause);
        let storage_tier = if m.storage_tier.is_empty() {
            "HOT"
        } else {
            m.storage_tier.as_str()
        };
        let storage_epoch = if m.storage_epoch <= 0 {
            1
        } else {
            m.storage_epoch
        };
        let cold_stored_at = m
            .cold_stored_at_ms
            .filter(|&ms| ms > 0)
            .and_then(chrono::DateTime::from_timestamp_millis);

        sqlx::query(
            r#"
            INSERT INTO missions (id, status, scan_status, timer, speed, pass, display_id,
                                  storage_tier, storage_epoch, archive_size_bytes, cold_stored_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
            ON CONFLICT (id) DO UPDATE
            SET status = EXCLUDED.status, scan_status = EXCLUDED.scan_status,
                timer = EXCLUDED.timer, speed = EXCLUDED.speed, pass = EXCLUDED.pass,
                display_id = COALESCE(EXCLUDED.display_id, missions.display_id),
                storage_tier = CASE
                    WHEN EXCLUDED.storage_epoch > missions.storage_epoch THEN EXCLUDED.storage_tier
                    WHEN EXCLUDED.storage_epoch = missions.storage_epoch AND missions.storage_tier = 'COLD_STORED' THEN 'COLD_STORED'
                    WHEN EXCLUDED.storage_epoch = missions.storage_epoch AND EXCLUDED.storage_tier = 'COLD_STORED' THEN 'COLD_STORED'
                    ELSE missions.storage_tier
                END,
                storage_epoch = GREATEST(missions.storage_epoch, EXCLUDED.storage_epoch),
                archive_size_bytes = CASE
                    WHEN EXCLUDED.storage_epoch >= missions.storage_epoch THEN COALESCE(EXCLUDED.archive_size_bytes, missions.archive_size_bytes)
                    ELSE missions.archive_size_bytes
                END,
                cold_stored_at = CASE
                    WHEN EXCLUDED.storage_epoch >= missions.storage_epoch THEN COALESCE(EXCLUDED.cold_stored_at, missions.cold_stored_at)
                    ELSE missions.cold_stored_at
                END,
                updated_at = now()
            "#,
        )
        .bind(m.id)
        .bind(status)
        .bind(scan)
        .bind(m.timer)
        .bind(m.speed)
        .bind(m.pass)
        .bind(m.display_id)
        .bind(storage_tier)
        .bind(storage_epoch)
        .bind(m.archive_size_bytes)
        .bind(cold_stored_at)
        .execute(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(())
    }

    pub async fn ensure_mission_exists(&self, id: i64) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO missions (id, status, scan_status, timer, speed, pass, display_id)
            VALUES ($1, 'ACTIVE', 'PAUSE', 0, 20, 1, COALESCE((SELECT MAX(display_id) FROM missions), 0) + 1)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(())
    }

    pub async fn upsert_replicated_fod(&self, f: &proto_defination::fod::FodEntity) -> Result<()> {
        let id = Uuid::parse_str(&f.id).unwrap_or_else(|_| Uuid::new_v4());
        let (lat, lon, sd) = f
            .location
            .as_ref()
            .map(|l| (l.lat, l.lon, l.sd))
            .unwrap_or((0.0, 0.0, 0.0));
        let captured_at =
            chrono::DateTime::from_timestamp_millis(f.timestamp).unwrap_or_else(chrono::Utc::now);

        sqlx::query(
            r#"
            INSERT INTO fods (
                id, mission_id, group_id, sysid,
                lat, lon, sd, confidence, class,
                velocity, size, image_sha256, image_size,
                frame_missing, captured_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(id)
        .bind(f.mission_id)
        .bind(f.group_id)
        .bind(&f.sysid)
        .bind(lat)
        .bind(lon)
        .bind(sd)
        .bind(f.confidence)
        .bind(&f.class_name)
        .bind(f.velocity)
        .bind(f.size)
        .bind(&f.image_sha256)
        .bind(f.image_size as i32)
        .bind(f.frame_missing)
        .bind(captured_at)
        .execute(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        Ok(())
    }

    // ----------------- User Queries & Sync -----------------

    pub async fn get_user(&self, id: Uuid) -> Result<Option<UserRow>> {
        sqlx::query_as::<_, UserRow>("SELECT * FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_user_by_username(&self, username: &str) -> Result<Option<UserRow>> {
        sqlx::query_as::<_, UserRow>("SELECT * FROM users WHERE username = $1")
            .bind(username)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_all_users(&self) -> Result<Vec<UserRow>> {
        sqlx::query_as::<_, UserRow>("SELECT * FROM users ORDER BY created_at ASC")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_users_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<UserRow>> {
        sqlx::query_as::<_, UserRow>(
            "SELECT * FROM users WHERE updated_at >= $1 ORDER BY updated_at ASC",
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_deleted_usernames_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<String>> {
        sqlx::query_scalar::<_, String>(
            r#"
            SELECT DISTINCT cl.entity_key
            FROM change_log cl
            LEFT JOIN users u ON cl.entity_key = u.username
            WHERE cl.entity = 5 AND cl.committed_at >= $1 AND u.username IS NULL
            "#,
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn upsert_replicated_user(
        &self,
        u: &proto_defination::user::UserEntity,
    ) -> Result<UserRow> {
        let id = Uuid::parse_str(&u.id).unwrap_or_else(|_| Uuid::new_v4());
        let role = match proto_defination::user::UserRole::try_from(u.role)
            .unwrap_or(proto_defination::user::UserRole::Collector)
        {
            proto_defination::user::UserRole::SuperAdmin => UserRole::SuperAdmin,
            proto_defination::user::UserRole::Admin => UserRole::Admin,
            proto_defination::user::UserRole::Operator => UserRole::Operator,
            proto_defination::user::UserRole::Collector => UserRole::Collector,
            _ => UserRole::Collector,
        };
        let created_at = if u.created_at_ms > 0 {
            chrono::DateTime::from_timestamp_millis(u.created_at_ms)
                .unwrap_or_else(chrono::Utc::now)
        } else {
            chrono::Utc::now()
        };
        let updated_at = if u.updated_at_ms > 0 {
            chrono::DateTime::from_timestamp_millis(u.updated_at_ms)
                .unwrap_or_else(chrono::Utc::now)
        } else {
            chrono::Utc::now()
        };

        let row = sqlx::query_as::<_, UserRow>(
            r#"
            INSERT INTO users (id, username, first_name, last_name, password_hash, is_active, role, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (username) DO UPDATE
            SET first_name = EXCLUDED.first_name,
                last_name = EXCLUDED.last_name,
                password_hash = CASE WHEN EXCLUDED.password_hash != '' THEN EXCLUDED.password_hash ELSE users.password_hash END,
                is_active = EXCLUDED.is_active,
                role = EXCLUDED.role,
                updated_at = EXCLUDED.updated_at
            WHERE users.updated_at <= EXCLUDED.updated_at
            RETURNING *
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
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        if let Some(r) = row {
            Ok(r)
        } else {
            // Already newer in DB
            self.get_user_by_username(&u.username)
                .await?
                .ok_or_else(|| ZoidError::Database("User not found after upsert".to_string()))
        }
    }

    // ----------------- Mission Template Queries -----------------

    pub async fn get_mission_template_by_id(&self, id: &str) -> Result<Option<MissionTemplateRow>> {
        sqlx::query_as::<_, MissionTemplateRow>("SELECT * FROM mission_templates WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_all_mission_templates(&self) -> Result<Vec<MissionTemplateRow>> {
        sqlx::query_as::<_, MissionTemplateRow>(
            "SELECT * FROM mission_templates ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn get_mission_templates_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<MissionTemplateRow>> {
        sqlx::query_as::<_, MissionTemplateRow>(
            "SELECT * FROM mission_templates WHERE updated_at >= $1 ORDER BY updated_at ASC",
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))
    }

    pub async fn upsert_replicated_mission_template(
        &self,
        t: &proto_defination::mission::MissionTemplateEntity,
    ) -> Result<MissionTemplateRow> {
        let created_at = if t.created_at_ms > 0 {
            chrono::DateTime::from_timestamp_millis(t.created_at_ms)
                .unwrap_or_else(chrono::Utc::now)
        } else {
            chrono::Utc::now()
        };
        let updated_at = if t.updated_at_ms > 0 {
            chrono::DateTime::from_timestamp_millis(t.updated_at_ms)
                .unwrap_or_else(chrono::Utc::now)
        } else {
            chrono::Utc::now()
        };

        let row = sqlx::query_as::<_, MissionTemplateRow>(
            r#"
            INSERT INTO mission_templates (
                id, name, description, template_type, speed, pass, overlap,
                direction, reverse, boundary_points_json, is_custom, is_deleted,
                created_at, updated_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
            ON CONFLICT (id) DO UPDATE
            SET name = EXCLUDED.name,
                description = EXCLUDED.description,
                template_type = EXCLUDED.template_type,
                speed = EXCLUDED.speed,
                pass = EXCLUDED.pass,
                overlap = EXCLUDED.overlap,
                direction = EXCLUDED.direction,
                reverse = EXCLUDED.reverse,
                boundary_points_json = EXCLUDED.boundary_points_json,
                is_custom = EXCLUDED.is_custom,
                is_deleted = EXCLUDED.is_deleted,
                updated_at = EXCLUDED.updated_at
            WHERE mission_templates.updated_at <= EXCLUDED.updated_at
            RETURNING *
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
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| ZoidError::Database(e.to_string()))?;

        if let Some(r) = row {
            Ok(r)
        } else {
            self.get_mission_template_by_id(&t.id)
                .await?
                .ok_or_else(|| {
                    ZoidError::Database("Mission template not found after upsert".to_string())
                })
        }
    }

    pub async fn delete_user_by_username(&self, username: &str) -> Result<bool> {
        let res =
            sqlx::query("DELETE FROM users WHERE username = $1 OR LOWER(username) = LOWER($1)")
                .bind(username)
                .execute(&self.pool)
                .await
                .map_err(|e| ZoidError::Database(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    // ----------------- Mission Storage Lifecycle & Backup -----------------

    pub async fn is_mission_cold_stored(&self, mission_id: i64) -> Result<bool> {
        let tier: Option<String> =
            sqlx::query_scalar("SELECT storage_tier FROM missions WHERE id = $1")
                .bind(mission_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        Ok(tier.as_deref() == Some("COLD_STORED"))
    }

    pub async fn count_dirty_groups_for_mission(&self, mission_id: i64) -> Result<i64> {
        let cnt: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM fod_groups WHERE mission_id = $1 AND dirty = true",
        )
        .bind(mission_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(cnt.0)
    }

    /// Returns `(group_count, fod_count, cleared_count, dirty_group_count, hot_image_bytes)`.
    pub async fn get_mission_storage_summary(
        &self,
        mission_id: i64,
    ) -> Result<(i64, i64, i64, i64, i64)> {
        let (group_count, dirty_count): (i64, i64) = sqlx::query_as(
            r#"
            SELECT COUNT(*),
                   COALESCE(SUM(CASE WHEN dirty THEN 1 ELSE 0 END), 0)
            FROM fod_groups WHERE mission_id = $1
            "#,
        )
        .bind(mission_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let (fod_count, fod_bytes): (i64, i64) = sqlx::query_as(
            r#"
            SELECT COUNT(*),
                   COALESCE(SUM(COALESCE(image_size, 0)::BIGINT), 0)
            FROM fods WHERE mission_id = $1
            "#,
        )
        .bind(mission_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let cleared_count: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM cleared_fods WHERE mission_id = $1")
                .bind(mission_id)
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;

        Ok((group_count, fod_count, cleared_count.0, dirty_count, fod_bytes))
    }

    pub async fn list_all_fod_groups_for_mission(
        &self,
        mission_id: i64,
    ) -> Result<Vec<FodGroupRow>> {
        sqlx::query_as::<_, FodGroupRow>(
            "SELECT * FROM fod_groups WHERE mission_id = $1 ORDER BY group_id ASC",
        )
        .bind(mission_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn list_all_fods_for_mission(&self, mission_id: i64) -> Result<Vec<FodRow>> {
        sqlx::query_as::<_, FodRow>(
            "SELECT * FROM fods WHERE mission_id = $1 ORDER BY captured_at ASC",
        )
        .bind(mission_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn list_group_actions_for_mission(
        &self,
        mission_id: i64,
    ) -> Result<Vec<FodGroupActionRow>> {
        sqlx::query_as::<_, FodGroupActionRow>(
            "SELECT * FROM fod_group_actions WHERE mission_id = $1 ORDER BY id ASC",
        )
        .bind(mission_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn collect_mission_frame_shas(&self, mission_id: i64) -> Result<Vec<String>> {
        let fod_shas: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT image_sha256 FROM fods WHERE mission_id = $1 AND image_sha256 IS NOT NULL AND image_sha256 != ''",
        )
        .bind(mission_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let cleared_rows = self.list_cleared_fods_for_mission(mission_id).await?;
        let mut set: std::collections::BTreeSet<String> = fod_shas.into_iter().collect();
        for c in cleared_rows {
            for s in c
                .before_image_sha256
                .into_iter()
                .chain(c.after_image_sha256.into_iter())
            {
                if !s.is_empty() {
                    set.insert(s);
                }
            }
        }
        Ok(set.into_iter().collect())
    }

    /// Purges hot DB rows (`fods`, `fod_groups`, `cleared_fods`, `fod_group_actions`) for `mission_id`,
    /// updates `missions` storage metadata, and returns frame SHA-256 hashes that are NO LONGER
    /// referenced by any remaining mission (safe to delete from `FrameStorage`).
    #[allow(clippy::too_many_arguments)]
    pub async fn purge_mission_hot_data(
        &self,
        mission_id: i64,
        new_tier: &str,
        new_epoch: i64,
        archive_path: Option<&str>,
        archive_size: Option<i64>,
        archive_sha256: Option<&str>,
        cold_stored_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(MissionRow, Vec<String>)> {
        let candidate_shas = self.collect_mission_frame_shas(mission_id).await?;

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM fods WHERE mission_id = $1")
            .bind(mission_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("DELETE FROM fod_groups WHERE mission_id = $1")
            .bind(mission_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("DELETE FROM cleared_fods WHERE mission_id = $1")
            .bind(mission_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("DELETE FROM fod_group_actions WHERE mission_id = $1")
            .bind(mission_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

        let updated_mission = sqlx::query_as::<_, MissionRow>(
            r#"
            UPDATE missions
            SET storage_tier = $2,
                storage_epoch = $3,
                archive_path = COALESCE($4, archive_path),
                archive_size_bytes = COALESCE($5, archive_size_bytes),
                archive_sha256 = COALESCE($6, archive_sha256),
                cold_stored_at = COALESCE($7, cold_stored_at),
                updated_at = now()
            WHERE id = $1
            RETURNING *
            "#,
        )
        .bind(mission_id)
        .bind(new_tier)
        .bind(new_epoch)
        .bind(archive_path)
        .bind(archive_size)
        .bind(archive_sha256)
        .bind(cold_stored_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;

        // Reference-checked GC: only delete frames not referenced by any remaining mission.
        let mut safe_to_delete = Vec::new();
        if !candidate_shas.is_empty() {
            let still_in_fods: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT image_sha256 FROM fods WHERE image_sha256 = ANY($1)",
            )
            .bind(&candidate_shas)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;

            let still_in_cleared: Vec<String> = sqlx::query_scalar(
                r#"
                SELECT DISTINCT sha FROM (
                    SELECT unnest(before_image_sha256) AS sha FROM cleared_fods
                    UNION
                    SELECT unnest(after_image_sha256) AS sha FROM cleared_fods
                ) sub WHERE sha = ANY($1)
                "#,
            )
            .bind(&candidate_shas)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;

            let kept: std::collections::HashSet<String> = still_in_fods
                .into_iter()
                .chain(still_in_cleared.into_iter())
                .collect();

            for sha in candidate_shas {
                if !kept.contains(&sha) {
                    safe_to_delete.push(sha);
                }
            }
        }

        tx.commit().await.map_err(db_err)?;
        Ok((updated_mission, safe_to_delete))
    }

    pub async fn update_mission_storage_state(
        &self,
        mission_id: i64,
        new_tier: &str,
        new_epoch: i64,
    ) -> Result<MissionRow> {
        sqlx::query_as::<_, MissionRow>(
            r#"
            UPDATE missions
            SET storage_tier = $2,
                storage_epoch = $3,
                cold_stored_at = CASE WHEN $2 = 'HOT' THEN NULL ELSE cold_stored_at END,
                updated_at = now()
            WHERE id = $1
            RETURNING *
            "#,
        )
        .bind(mission_id)
        .bind(new_tier)
        .bind(new_epoch)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn restore_mission_bundle(
        &self,
        mission: &MissionRow,
        groups: &[FodGroupRow],
        fods: &[FodRow],
        cleared: &[ClearedFodRow],
        actions: &[FodGroupActionRow],
        new_epoch: i64,
    ) -> Result<MissionRow> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;

        // Never restore an archived mission as ACTIVE
        let restored_status = if mission.status == MissionStatus::Active {
            MissionStatus::Terminated
        } else {
            mission.status.clone()
        };

        let restored_mission = sqlx::query_as::<_, MissionRow>(
            r#"
            INSERT INTO missions (
                id, status, timer, scan_status, speed, pass,
                created_at, updated_at, created_by, updated_by, display_id,
                storage_tier, storage_epoch, archive_path, archive_size_bytes, archive_sha256, cold_stored_at
            )
            VALUES ($1, $2, $3, 'PAUSE', $4, $5, $6, now(), $7, $8, $9, 'HOT', $10, $11, $12, $13, NULL)
            ON CONFLICT (id) DO UPDATE SET
                status = CASE WHEN missions.status = 'ACTIVE' THEN 'ACTIVE'::mission_status ELSE EXCLUDED.status END,
                timer = GREATEST(missions.timer, EXCLUDED.timer),
                speed = COALESCE(EXCLUDED.speed, missions.speed),
                pass = COALESCE(EXCLUDED.pass, missions.pass),
                display_id = COALESCE(EXCLUDED.display_id, missions.display_id),
                storage_tier = 'HOT',
                storage_epoch = GREATEST(missions.storage_epoch + 1, EXCLUDED.storage_epoch),
                cold_stored_at = NULL,
                updated_at = now()
            RETURNING *
            "#,
        )
        .bind(mission.id)
        .bind(restored_status)
        .bind(mission.timer)
        .bind(mission.speed)
        .bind(mission.pass)
        .bind(mission.created_at)
        .bind(&mission.created_by)
        .bind(&mission.updated_by)
        .bind(mission.display_id)
        .bind(new_epoch)
        .bind(&mission.archive_path)
        .bind(mission.archive_size_bytes)
        .bind(&mission.archive_sha256)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;

        for g in groups {
            sqlx::query(
                r#"
                INSERT INTO fod_groups (
                    mission_id, group_id, status, version, biggest_fod, biggest_fod_size,
                    created_at, updated_at, vv, decided_at_ms, updated_by, dirty
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, false)
                ON CONFLICT (mission_id, group_id) DO NOTHING
                "#,
            )
            .bind(mission.id)
            .bind(g.group_id)
            .bind(&g.status)
            .bind(g.version)
            .bind(g.biggest_fod)
            .bind(g.biggest_fod_size)
            .bind(g.created_at)
            .bind(g.updated_at)
            .bind(sqlx::types::Json(&g.vv.0))
            .bind(g.decided_at_ms)
            .bind(&g.updated_by)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }

        for f in fods {
            sqlx::query(
                r#"
                INSERT INTO fods (
                    id, mission_id, group_id, sysid, cam_id,
                    lat, lon, sd, confidence, class,
                    velocity, size, image_sha256, image_size,
                    frame_missing, captured_at, created_at
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
                ON CONFLICT (id) DO NOTHING
                "#,
            )
            .bind(f.id)
            .bind(mission.id)
            .bind(f.group_id)
            .bind(&f.sysid)
            .bind(&f.cam_id)
            .bind(f.lat)
            .bind(f.lon)
            .bind(f.sd)
            .bind(f.confidence)
            .bind(&f.class)
            .bind(f.velocity)
            .bind(f.size)
            .bind(&f.image_sha256)
            .bind(f.image_size)
            .bind(f.frame_missing)
            .bind(f.captured_at)
            .bind(f.created_at)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }

        for c in cleared {
            sqlx::query(
                r#"
                INSERT INTO cleared_fods (
                    id, mission_id, group_id, status,
                    before_image_sha256, after_image_sha256,
                    lat, lon, sd, created_at, created_by
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
                ON CONFLICT (id) DO NOTHING
                "#,
            )
            .bind(c.id)
            .bind(mission.id)
            .bind(c.group_id)
            .bind(&c.status)
            .bind(&c.before_image_sha256)
            .bind(&c.after_image_sha256)
            .bind(c.lat)
            .bind(c.lon)
            .bind(c.sd)
            .bind(c.created_at)
            .bind(&c.created_by)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }

        for a in actions {
            sqlx::query(
                r#"
                INSERT INTO fod_group_actions (
                    mission_id, group_id, from_status, to_status,
                    actor, decided_at_ms, command_id, created_at
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                "#,
            )
            .bind(mission.id)
            .bind(a.group_id)
            .bind(&a.from_status)
            .bind(&a.to_status)
            .bind(&a.actor)
            .bind(a.decided_at_ms)
            .bind(&a.command_id)
            .bind(a.created_at)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }

        tx.commit().await.map_err(db_err)?;
        Ok(restored_mission)
    }

    pub async fn list_missions_with_non_default_storage(&self) -> Result<Vec<MissionRow>> {
        sqlx::query_as::<_, MissionRow>(
            "SELECT * FROM missions WHERE storage_tier != 'HOT' OR storage_epoch > 1 ORDER BY id DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn list_all_missions_unpaginated(&self) -> Result<Vec<MissionRow>> {
        sqlx::query_as::<_, MissionRow>("SELECT * FROM missions ORDER BY created_at DESC, id DESC")
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn get_storage_policy(&self, key: &str) -> Result<FleetStoragePolicy> {
        let json_val: Option<sqlx::types::Json<FleetStoragePolicy>> =
            sqlx::query_scalar("SELECT policy_json FROM storage_policies WHERE key = $1")
                .bind(key)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        Ok(json_val.map(|j| j.0).unwrap_or_default())
    }

    pub async fn save_storage_policy(&self, key: &str, policy: &FleetStoragePolicy) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO storage_policies (key, policy_json, updated_at)
            VALUES ($1, $2, now())
            ON CONFLICT (key) DO UPDATE
            SET policy_json = EXCLUDED.policy_json, updated_at = now()
            "#,
        )
        .bind(key)
        .bind(sqlx::types::Json(policy))
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn build_mission_archive_bundle(
        &self,
        storage: &zoid_storage::FrameStorage,
        mission_id: i64,
        origin_node: &str,
    ) -> Result<zoid_storage::archive::MissionArchiveBundle> {
        let mission = self
            .get_mission(mission_id)
            .await?
            .ok_or_else(|| ZoidError::NotFound(format!("Mission {mission_id} not found")))?;
        let groups = self.list_all_fod_groups_for_mission(mission_id).await?;
        let fods = self.list_all_fods_for_mission(mission_id).await?;
        let cleared = self.list_cleared_fods_for_mission(mission_id).await?;
        let actions = self.list_group_actions_for_mission(mission_id).await?;
        let shas = self.collect_mission_frame_shas(mission_id).await?;

        let mut frames = std::collections::BTreeMap::new();
        let mut frame_bytes = 0u64;
        for sha in shas {
            if let Ok(bytes) = storage.read_frame(&sha, false).await {
                frame_bytes += bytes.len() as u64;
                frames.insert(sha, bytes);
            }
        }

        let mission_json = serde_json::to_vec_pretty(&mission)
            .map_err(|e| ZoidError::Storage(e.to_string()))?;
        let fod_groups_json = serde_json::to_vec_pretty(&groups)
            .map_err(|e| ZoidError::Storage(e.to_string()))?;
        let fods_json = serde_json::to_vec_pretty(&fods)
            .map_err(|e| ZoidError::Storage(e.to_string()))?;
        let cleared_fods_json = serde_json::to_vec_pretty(&cleared)
            .map_err(|e| ZoidError::Storage(e.to_string()))?;
        let group_actions_json = serde_json::to_vec_pretty(&actions)
            .map_err(|e| ZoidError::Storage(e.to_string()))?;

        let bundle_sha256 = zoid_storage::archive::compute_bundle_sha256(
            &mission_json,
            &fod_groups_json,
            &fods_json,
            &cleared_fods_json,
            &group_actions_json,
            &frames,
        );

        let manifest = zoid_storage::archive::ArchiveManifest {
            format_version: zoid_storage::archive::ARCHIVE_FORMAT_VERSION,
            mission_id: mission.id,
            display_id: mission.display_id,
            exported_at_ms: chrono::Utc::now().timestamp_millis(),
            origin_node: origin_node.to_string(),
            group_count: groups.len(),
            fod_count: fods.len(),
            cleared_count: cleared.len(),
            action_count: actions.len(),
            frame_count: frames.len(),
            frame_bytes,
            bundle_sha256,
        };

        Ok(zoid_storage::archive::MissionArchiveBundle {
            manifest,
            mission_json,
            fod_groups_json,
            fods_json,
            cleared_fods_json,
            group_actions_json,
            frames,
        })
    }

    pub async fn restore_mission_archive_bundle(
        &self,
        storage: &zoid_storage::FrameStorage,
        bundle: &zoid_storage::archive::MissionArchiveBundle,
        new_epoch: i64,
    ) -> Result<(MissionRow, usize, usize, usize)> {
        let mission: MissionRow = serde_json::from_slice(&bundle.mission_json)
            .map_err(|e| ZoidError::Storage(format!("Invalid mission.json: {e}")))?;
        let groups: Vec<FodGroupRow> = serde_json::from_slice(&bundle.fod_groups_json)
            .map_err(|e| ZoidError::Storage(format!("Invalid fod_groups.json: {e}")))?;
        let fods: Vec<FodRow> = serde_json::from_slice(&bundle.fods_json)
            .map_err(|e| ZoidError::Storage(format!("Invalid fods.json: {e}")))?;
        let cleared: Vec<ClearedFodRow> = serde_json::from_slice(&bundle.cleared_fods_json)
            .map_err(|e| ZoidError::Storage(format!("Invalid cleared_fods.json: {e}")))?;
        let actions: Vec<FodGroupActionRow> = serde_json::from_slice(&bundle.group_actions_json)
            .unwrap_or_default();

        let mut restored_frames = 0usize;
        for bytes in bundle.frames.values() {
            if storage.save_frame(bytes).await.is_ok() {
                restored_frames += 1;
            }
        }

        let restored_mission = self
            .restore_mission_bundle(&mission, &groups, &fods, &cleared, &actions, new_epoch)
            .await?;

        Ok((restored_mission, groups.len(), fods.len(), restored_frames))
    }

    // ----------------- Mission Coverage Queries -----------------

    pub async fn get_mission_coverage(&self, mission_id: i64) -> Result<Option<MissionCoverageRow>> {
        sqlx::query_as::<_, MissionCoverageRow>(
            "SELECT * FROM mission_coverage WHERE mission_id = $1",
        )
        .bind(mission_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn insert_coverage_frame_ids(
        &self,
        mission_id: i64,
        frames: &[(String, Option<String>, i64)],
    ) -> Result<std::collections::HashSet<String>> {
        let mut inserted = std::collections::HashSet::with_capacity(frames.len());
        if frames.is_empty() {
            return Ok(inserted);
        }

        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for (frame_id, cam_id, captured_at_ms) in frames {
            let row: Option<String> = sqlx::query_scalar(
                r#"
                INSERT INTO coverage_frame_footprints (mission_id, frame_id, cam_id, captured_at_ms)
                VALUES ($1, $2, $3, $4)
                ON CONFLICT (mission_id, frame_id) DO NOTHING
                RETURNING frame_id
                "#,
            )
            .bind(mission_id)
            .bind(frame_id)
            .bind(cam_id)
            .bind(*captured_at_ms)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;

            if let Some(id) = row {
                inserted.insert(id);
            }
        }
        tx.commit().await.map_err(db_err)?;
        Ok(inserted)
    }

    pub async fn upsert_mission_coverage(&self, row: &MissionCoverageRow) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO mission_coverage (
                mission_id, coverage_geojson, covered_area_sq_m, processed_frames,
                origin_lat, origin_lon, cell_size_m, cells_json, last_updated_ms, updated_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now())
            ON CONFLICT (mission_id) DO UPDATE SET
                coverage_geojson = EXCLUDED.coverage_geojson,
                covered_area_sq_m = EXCLUDED.covered_area_sq_m,
                processed_frames = EXCLUDED.processed_frames,
                origin_lat = EXCLUDED.origin_lat,
                origin_lon = EXCLUDED.origin_lon,
                cell_size_m = EXCLUDED.cell_size_m,
                cells_json = EXCLUDED.cells_json,
                last_updated_ms = EXCLUDED.last_updated_ms,
                updated_at = now()
            "#,
        )
        .bind(row.mission_id)
        .bind(&row.coverage_geojson)
        .bind(row.covered_area_sq_m)
        .bind(row.processed_frames)
        .bind(row.origin_lat)
        .bind(row.origin_lon)
        .bind(row.cell_size_m)
        .bind(&row.cells_json)
        .bind(row.last_updated_ms)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }
}

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "mission_status", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MissionStatus {
    Active,
    Inactive,
    Terminated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "mission_scan_status", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MissionScanStatus {
    Play,
    Pause,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "fod_group_status", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FodGroupStatus {
    New,
    Accepted,
    Rejected,
    Cleared,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "cleared_fod_status", rename_all = "snake_case")]
pub enum ClearedFodStatus {
    Found,
    NotFound,
    FalsePositive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "user_role", rename_all = "snake_case")]
pub enum UserRole {
    SuperAdmin,
    Admin,
    Operator,
    Collector,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct MissionRow {
    pub id: i64,
    pub status: MissionStatus,
    pub timer: i64,
    pub scan_status: MissionScanStatus,
    pub speed: Option<i32>,
    pub pass: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub created_by: Option<String>,
    pub updated_by: Option<String>,
    pub display_id: Option<i64>,
    #[sqlx(default)]
    pub storage_tier: String,
    #[sqlx(default)]
    pub storage_epoch: i64,
    #[sqlx(default)]
    pub archive_path: Option<String>,
    #[sqlx(default)]
    pub archive_size_bytes: Option<i64>,
    #[sqlx(default)]
    pub archive_sha256: Option<String>,
    #[sqlx(default)]
    pub cold_stored_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct FodGroupActionRow {
    pub id: i64,
    pub mission_id: i64,
    pub group_id: i64,
    pub from_status: String,
    pub to_status: String,
    pub actor: String,
    pub decided_at_ms: i64,
    pub command_id: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FleetStoragePolicy {
    pub auto_cold_store_enabled: bool,
    pub atc_keep_hot_missions: u32,
    pub atc_max_disk_percent: u32,
    pub auto_drop_car_on_cold_store: bool,
    pub auto_drop_car_when_backed_up: bool,
    pub car_keep_hot_missions: u32,
    pub car_max_disk_percent: u32,
}

impl Default for FleetStoragePolicy {
    fn default() -> Self {
        Self {
            auto_cold_store_enabled: false,
            atc_keep_hot_missions: 30,
            atc_max_disk_percent: 85,
            auto_drop_car_on_cold_store: true,
            auto_drop_car_when_backed_up: false,
            car_keep_hot_missions: 15,
            car_max_disk_percent: 80,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct FodGroupRow {
    pub id: i64,
    pub mission_id: i64,
    pub group_id: i64,
    pub status: FodGroupStatus,
    pub version: i64,
    pub biggest_fod: Option<Uuid>,
    pub biggest_fod_size: Option<f64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Per-node version vector; `version` == sum(vv).
    pub vv: sqlx::types::Json<zoid_replication::VersionVector>,
    pub decided_at_ms: i64,
    pub updated_by: String,
    /// Replica-only: local change not yet acknowledged by the primary.
    pub dirty: bool,
}

/// A versioned state to persist for a group (see `Db::mutate_fod_group`).
#[derive(Debug, Clone)]
pub struct GroupWrite {
    pub state: zoid_replication::VersionedGroup,
    pub dirty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct FodRow {
    pub id: Uuid,
    pub mission_id: i64,
    pub group_id: i64,
    pub sysid: Option<String>,
    pub cam_id: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub sd: f64,
    pub confidence: Option<f64>,
    pub class: Option<String>,
    pub velocity: f64,
    pub size: f64,
    pub image_sha256: Option<String>,
    pub image_size: Option<i32>,
    pub frame_missing: bool,
    pub captured_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct ClearedFodRow {
    pub id: Uuid,
    pub mission_id: i64,
    pub group_id: i64,
    pub status: ClearedFodStatus,
    pub before_image_sha256: Vec<String>,
    pub after_image_sha256: Vec<String>,
    pub lat: f64,
    pub lon: f64,
    pub sd: f64,
    pub created_at: DateTime<Utc>,
    pub created_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct ChangeLogRow {
    pub seq: i64,
    pub entity: i16,
    pub entity_key: String,
    pub committed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct AppliedCommandRow {
    pub command_id: Uuid,
    pub outcome: i16,
    pub group_version: i64,
    pub applied_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct PendingCommandRow {
    pub command_id: Uuid,
    pub mission_id: i64,
    pub group_id: i64,
    pub desired_status: FodGroupStatus,
    pub base_version: i64,
    pub operator_id: String,
    pub payload: Option<Vec<u8>>,
    pub state: i16,
    pub created_at: DateTime<Utc>,
}

// ----------------- Proto Conversion Implementations -----------------

impl From<MissionStatus> for proto_defination::common::MissionStatus {
    fn from(s: MissionStatus) -> Self {
        match s {
            MissionStatus::Active => proto_defination::common::MissionStatus::Active,
            MissionStatus::Inactive => proto_defination::common::MissionStatus::Inactive,
            MissionStatus::Terminated => proto_defination::common::MissionStatus::Terminated,
        }
    }
}

impl From<proto_defination::common::MissionStatus> for MissionStatus {
    fn from(s: proto_defination::common::MissionStatus) -> Self {
        match s {
            proto_defination::common::MissionStatus::Active => MissionStatus::Active,
            proto_defination::common::MissionStatus::Inactive => MissionStatus::Inactive,
            proto_defination::common::MissionStatus::Terminated => MissionStatus::Terminated,
            proto_defination::common::MissionStatus::Unspecified => MissionStatus::Active,
        }
    }
}

impl From<MissionScanStatus> for proto_defination::common::MissionScanStatus {
    fn from(s: MissionScanStatus) -> Self {
        match s {
            MissionScanStatus::Play => proto_defination::common::MissionScanStatus::Play,
            MissionScanStatus::Pause => proto_defination::common::MissionScanStatus::Pause,
        }
    }
}

impl From<proto_defination::common::MissionScanStatus> for MissionScanStatus {
    fn from(s: proto_defination::common::MissionScanStatus) -> Self {
        match s {
            proto_defination::common::MissionScanStatus::Play => MissionScanStatus::Play,
            proto_defination::common::MissionScanStatus::Pause => MissionScanStatus::Pause,
            proto_defination::common::MissionScanStatus::ScanStatusUnspecified => MissionScanStatus::Pause,
        }
    }
}

impl From<FodGroupStatus> for proto_defination::common::FodGroupStatus {
    fn from(s: FodGroupStatus) -> Self {
        match s {
            FodGroupStatus::New => proto_defination::common::FodGroupStatus::New,
            FodGroupStatus::Accepted => proto_defination::common::FodGroupStatus::Accepted,
            FodGroupStatus::Rejected => proto_defination::common::FodGroupStatus::Rejected,
            FodGroupStatus::Cleared => proto_defination::common::FodGroupStatus::Cleared,
        }
    }
}

impl From<proto_defination::common::FodGroupStatus> for FodGroupStatus {
    fn from(s: proto_defination::common::FodGroupStatus) -> Self {
        match s {
            proto_defination::common::FodGroupStatus::New => FodGroupStatus::New,
            proto_defination::common::FodGroupStatus::Accepted => FodGroupStatus::Accepted,
            proto_defination::common::FodGroupStatus::Rejected => FodGroupStatus::Rejected,
            proto_defination::common::FodGroupStatus::Cleared => FodGroupStatus::Cleared,
            proto_defination::common::FodGroupStatus::GroupStatusUnspecified => FodGroupStatus::New,
        }
    }
}

impl From<ClearedFodStatus> for proto_defination::common::ClearedFodStatus {
    fn from(s: ClearedFodStatus) -> Self {
        match s {
            ClearedFodStatus::Found => proto_defination::common::ClearedFodStatus::Found,
            ClearedFodStatus::NotFound => proto_defination::common::ClearedFodStatus::NotFound,
            ClearedFodStatus::FalsePositive => proto_defination::common::ClearedFodStatus::FalsePositive,
        }
    }
}

impl From<proto_defination::common::ClearedFodStatus> for ClearedFodStatus {
    fn from(s: proto_defination::common::ClearedFodStatus) -> Self {
        match s {
            proto_defination::common::ClearedFodStatus::Found => ClearedFodStatus::Found,
            proto_defination::common::ClearedFodStatus::NotFound => ClearedFodStatus::NotFound,
            proto_defination::common::ClearedFodStatus::FalsePositive => ClearedFodStatus::FalsePositive,
            proto_defination::common::ClearedFodStatus::ClearedStatusUnspecified => ClearedFodStatus::Found,
        }
    }
}

impl MissionRow {
    pub fn to_proto(&self) -> proto_defination::mission::MissionDetail {
        let storage_tier = if self.storage_tier.is_empty() {
            "HOT".to_string()
        } else {
            self.storage_tier.clone()
        };
        let storage_epoch = if self.storage_epoch <= 0 {
            1
        } else {
            self.storage_epoch
        };
        proto_defination::mission::MissionDetail {
            id: self.id,
            status: proto_defination::common::MissionStatus::from(self.status.clone()) as i32,
            timer: self.timer,
            scan_status: proto_defination::common::MissionScanStatus::from(self.scan_status.clone()) as i32,
            speed: self.speed,
            pass: self.pass,
            created_at: self.created_at.timestamp_millis(),
            updated_at: self.updated_at.timestamp_millis(),
            created_by: self.created_by.clone(),
            updated_by: self.updated_by.clone(),
            display_id: self.display_id,
            storage_tier,
            storage_epoch,
            archive_size_bytes: self.archive_size_bytes,
            cold_stored_at_ms: self.cold_stored_at.map(|dt| dt.timestamp_millis()),
            storage_bytes: None,
        }
    }
}

impl FodGroupRow {
    pub fn to_proto(&self) -> proto_defination::fod_group::FodGroupEntity {
        proto_defination::fod_group::FodGroupEntity {
            id: self.id,
            group_id: self.group_id,
            mission_id: self.mission_id,
            status: proto_defination::common::FodGroupStatus::from(self.status.clone()) as i32,
            biggest_fod: self.biggest_fod.map(|u| u.to_string()),
            biggest_fod_size: self.biggest_fod_size,
            version: self.version,
            created_at: self.created_at.timestamp_millis(),
            updated_at: self.updated_at.timestamp_millis(),
            pending_command_id: None,
            version_vector: zoid_replication::vv_to_map(&self.vv.0),
            decided_at_ms: self.decided_at_ms,
            updated_by: self.updated_by.clone(),
            primary_fod: None,
        }
    }

    pub fn versioned(&self) -> zoid_replication::VersionedGroup {
        zoid_replication::VersionedGroup {
            status: proto_defination::common::FodGroupStatus::from(self.status.clone()),
            vv: self.vv.0.clone(),
            decided_at_ms: self.decided_at_ms,
            updated_by: self.updated_by.clone(),
        }
    }
}

/// Versioned view of a group received over the wire.
pub fn versioned_from_proto(
    g: &proto_defination::fod_group::FodGroupEntity,
) -> zoid_replication::VersionedGroup {
    let mut vv = zoid_replication::vv_from_map(&g.version_vector);
    // Peer still on the old (scalar-only) protocol: file it under "legacy".
    if vv.is_empty() && g.version > 0 {
        vv.insert("legacy".to_string(), g.version);
    }
    zoid_replication::VersionedGroup {
        status: proto_defination::common::FodGroupStatus::try_from(g.status)
            .unwrap_or(proto_defination::common::FodGroupStatus::New),
        vv,
        decided_at_ms: g.decided_at_ms,
        updated_by: g.updated_by.clone(),
    }
}

impl FodRow {
    pub fn to_proto(&self) -> proto_defination::fod::FodEntity {
        proto_defination::fod::FodEntity {
            id: self.id.to_string(),
            mission_id: self.mission_id,
            group_id: self.group_id,
            sysid: self.sysid.clone().unwrap_or_default(),
            location: Some(proto_defination::common::LatLon {
                lat: self.lat,
                lon: self.lon,
                sd: self.sd,
            }),
            confidence: self.confidence.unwrap_or(0.0),
            class_name: self.class.clone().unwrap_or_default(),
            velocity: self.velocity,
            size: self.size,
            timestamp: self.captured_at.timestamp_millis(),
            image_sha256: self.image_sha256.clone().unwrap_or_default(),
            image_size: self.image_size.map(|s| s as i64).unwrap_or(0),
            frame_missing: self.frame_missing,
            created_at: self.created_at.timestamp_millis(),
            frame_jpeg: Vec::new(),
        }
    }
}

impl ClearedFodRow {
    pub fn to_proto(&self) -> proto_defination::cleared_fod::ClearedFodEntity {
        proto_defination::cleared_fod::ClearedFodEntity {
            id: self.id.to_string(),
            mission_id: self.mission_id,
            group_id: self.group_id,
            status: proto_defination::common::ClearedFodStatus::from(self.status.clone()) as i32,
            before_image_sha256: self.before_image_sha256.clone(),
            after_image_sha256: self.after_image_sha256.clone(),
            location: Some(proto_defination::common::LatLon {
                lat: self.lat,
                lon: self.lon,
                sd: self.sd,
            }),
            created_at: self.created_at.timestamp_millis(),
            created_by: self.created_by.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct UserRow {
    pub id: Uuid,
    pub username: String,
    pub first_name: String,
    pub last_name: String,
    pub password_hash: String,
    pub is_active: bool,
    pub role: UserRole,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl UserRow {
    pub fn to_proto(&self) -> proto_defination::user::UserEntity {
        let role = match self.role {
            UserRole::SuperAdmin => proto_defination::user::UserRole::SuperAdmin as i32,
            UserRole::Admin => proto_defination::user::UserRole::Admin as i32,
            UserRole::Operator => proto_defination::user::UserRole::Operator as i32,
            UserRole::Collector => proto_defination::user::UserRole::Collector as i32,
        };
        proto_defination::user::UserEntity {
            id: self.id.to_string(),
            username: self.username.clone(),
            first_name: self.first_name.clone(),
            last_name: self.last_name.clone(),
            password_hash: self.password_hash.clone(),
            is_active: self.is_active,
            role,
            created_at_ms: self.created_at.timestamp_millis(),
            updated_at_ms: self.updated_at.timestamp_millis(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct MissionTemplateRow {
    pub id: String,
    pub name: String,
    pub description: String,
    pub template_type: String,
    pub speed: i32,
    pub pass: i32,
    pub overlap: i32,
    pub direction: String,
    pub reverse: bool,
    pub boundary_points_json: String,
    pub is_custom: bool,
    pub is_deleted: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl MissionTemplateRow {
    pub fn to_proto(&self) -> proto_defination::mission::MissionTemplateEntity {
        proto_defination::mission::MissionTemplateEntity {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            template_type: self.template_type.clone(),
            speed: self.speed,
            pass: self.pass,
            overlap: self.overlap,
            direction: self.direction.clone(),
            reverse: self.reverse,
            boundary_points_json: self.boundary_points_json.clone(),
            is_custom: self.is_custom,
            is_deleted: self.is_deleted,
            created_at_ms: self.created_at.timestamp_millis(),
            updated_at_ms: self.updated_at.timestamp_millis(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct MissionCoverageRow {
    pub mission_id: i64,
    pub coverage_geojson: String,
    pub covered_area_sq_m: f64,
    pub processed_frames: i64,
    pub origin_lat: Option<f64>,
    pub origin_lon: Option<f64>,
    pub cell_size_m: f64,
    pub cells_json: String,
    pub last_updated_ms: i64,
    pub updated_at: DateTime<Utc>,
}

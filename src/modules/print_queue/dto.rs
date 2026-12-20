use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use validator::Validate;

pub const STATUS_PENDING: &str = "pending";
pub const STATUS_PRINTING: &str = "printing";
pub const STATUS_COMPLETED: &str = "completed";

pub fn is_valid_status(status: &str) -> bool {
    matches!(status, STATUS_PENDING | STATUS_PRINTING | STATUS_COMPLETED)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintFileResponse {
    pub id: Uuid,
    pub job_id: Uuid,
    pub original_name: String,
    pub mime_type: String,
    pub file_category: String,
    pub size_bytes: i64,
    pub is_previewable: bool,
    pub preview_url: String,
    pub download_url: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintJobResponse {
    pub id: Uuid,
    pub queue_number: i32,
    pub queue_code: String,
    pub customer_name: String,
    pub status: String,
    pub client_ip: Option<String>,
    pub total_files: i32,
    pub total_size_bytes: i64,
    pub files: Vec<PrintFileResponse>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueueStatsResponse {
    pub pending_count: i64,
    pub printing_count: i64,
    pub completed_count: i64,
    pub today_jobs_count: i64,
    pub total_files_count: i64,
    pub total_size_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintQueueListResponse {
    pub jobs: Vec<PrintJobResponse>,
    pub stats: QueueStatsResponse,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct UpdateJobStatusRequest {
    #[validate(length(min = 1, max = 20, message = "Status is required"))]
    pub status: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CleanupOldRequest {
    pub hours: Option<i64>,
    pub include_pending: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupResultResponse {
    pub deleted_jobs: usize,
    pub deleted_files: usize,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicConfigResponse {
    pub shop_name: String,
    pub max_file_size_mb: u64,
    pub max_files_per_upload: usize,
    pub local_url: String,
    pub local_ip: String,
    pub port: u16,
    pub auto_cleanup_enabled: bool,
    pub auto_cleanup_hours: i64,
    pub requires_access_code: bool,
    pub public_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MikrotikGuideResponse {
    pub server_ip: String,
    pub port: u16,
    pub local_url: String,
    pub walled_garden_cmd: String,
    pub dns_static_cmd: String,
    pub login_html: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ListJobsQuery {
    pub status: Option<String>,
    pub q: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "payload", rename_all = "snake_case")]
pub enum RealtimeQueueEvent {
    JobCreated {
        job: PrintJobResponse,
    },
    JobUpdated {
        job: PrintJobResponse,
    },
    JobDeleted {
        job_id: Uuid,
    },
    CleanupCompleted {
        deleted_jobs: usize,
        deleted_files: usize,
        freed_bytes: u64,
    },
    TunnelStatusChanged {
        state: String,
        public_url: Option<String>,
    },
}

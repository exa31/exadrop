use chrono::{Duration, Local, Utc};
use sqlx::SqlitePool;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{
    config::AppConfig,
    constants::codes::{
        CODE_INVALID_JOB_STATUS, CODE_NO_FILES_UPLOADED, CODE_PRINT_FILE_NOT_FOUND,
        CODE_STORAGE_ERROR,
    },
    modules::print_queue::{
        dto::{
            is_valid_status, CleanupResultResponse, MikrotikGuideResponse, PrintFileResponse,
            PrintJobResponse, PrintQueueListResponse, PublicConfigResponse, RealtimeQueueEvent,
            STATUS_COMPLETED, STATUS_PENDING,
        },
        repository::{PrintFileRow, PrintJobRow, PrintQueueRepository, SqlitePrintQueueRepository},
        storage::{detect_local_ipv4, is_safe_inline_mime, StorageManager},
    },
    pkg::{errors::AppError, realtime::RealtimeHub},
};

#[derive(Debug, Clone)]
pub struct StagedFile {
    pub id: Uuid,
    pub original_name: String,
    pub stored_name: String,
    pub temp_path: PathBuf,
    pub mime_type: String,
    pub file_category: String,
    pub size_bytes: i64,
}

pub struct PrintQueueService {
    pool: SqlitePool,
    repo: Arc<dyn PrintQueueRepository>,
    storage: Arc<StorageManager>,
    hub: Arc<RealtimeHub>,
    config: AppConfig,
    /// Serializes daily queue-number allocation across concurrent uploads on SQLite.
    queue_lock: Mutex<()>,
}

impl PrintQueueService {
    pub fn new(
        pool: SqlitePool,
        repo: Arc<dyn PrintQueueRepository>,
        storage: Arc<StorageManager>,
        hub: Arc<RealtimeHub>,
        config: AppConfig,
    ) -> Self {
        Self {
            pool,
            repo,
            storage,
            hub,
            config,
            queue_lock: Mutex::new(()),
        }
    }

    pub fn with_default_repo(
        pool: SqlitePool,
        storage: Arc<StorageManager>,
        hub: Arc<RealtimeHub>,
        config: AppConfig,
    ) -> Self {
        let repo = Arc::new(SqlitePrintQueueRepository::new(pool.clone()));
        Self::new(pool, repo, storage, hub, config)
    }

    pub fn storage(&self) -> &Arc<StorageManager> {
        &self.storage
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub async fn create_job_from_staged_files(
        &self,
        customer_name: String,
        client_ip: Option<String>,
        staged_files: Vec<StagedFile>,
    ) -> Result<PrintJobResponse, AppError> {
        if staged_files.is_empty() {
            return Err(AppError::bad_request(
                "At least one file is required",
                CODE_NO_FILES_UPLOADED,
            ));
        }

        let _guard = self.queue_lock.lock().await;

        let now_utc = Utc::now();
        let today_local = Local::now().date_naive();
        let date_str = today_local.format("%Y-%m-%d").to_string();
        let job_id = Uuid::new_v4();

        let mut tx = self.pool.begin().await?;

        let queue_number = self
            .repo
            .allocate_next_queue_number(&mut tx, today_local)
            .await?;
        let queue_code = format!("#{:02}", queue_number);

        let session_rel_dir = StorageManager::build_session_rel_dir(&date_str, &queue_code, job_id);
        let session_abs_dir = self.storage.base_dir().join(&session_rel_dir);

        if let Err(e) = tokio::fs::create_dir_all(&session_abs_dir).await {
            tracing::error!(
                error = %e,
                path = %session_abs_dir.display(),
                "Failed to create session upload directory"
            );
            return Err(AppError::internal(format!(
                "Failed to prepare upload directory: {}",
                e
            )));
        }

        let mut moved_rel_paths: Vec<String> = Vec::with_capacity(staged_files.len());
        let mut file_rows: Vec<PrintFileRow> = Vec::with_capacity(staged_files.len());
        let mut total_size_bytes: i64 = 0;

        for staged in staged_files {
            let rel_path_buf = session_rel_dir.join(&staged.stored_name);
            let rel_path = rel_path_buf.to_string_lossy().replace('\\', "/");
            let dest_path = session_abs_dir.join(&staged.stored_name);

            if let Err(move_err) = move_file_cross_device(&staged.temp_path, &dest_path).await {
                tracing::error!(
                    error = %move_err,
                    from = %staged.temp_path.display(),
                    to = %dest_path.display(),
                    "Failed to move staged file to session directory"
                );
                self.storage.delete_relative_files(&moved_rel_paths).await;
                return Err(AppError::bad_request(
                    "Failed to persist uploaded file",
                    CODE_STORAGE_ERROR,
                ));
            }

            moved_rel_paths.push(rel_path.clone());
            total_size_bytes += staged.size_bytes;

            file_rows.push(PrintFileRow {
                id: staged.id,
                job_id,
                original_name: staged.original_name,
                stored_name: staged.stored_name,
                relative_path: rel_path,
                mime_type: staged.mime_type,
                file_category: staged.file_category,
                size_bytes: staged.size_bytes,
                created_at: now_utc,
            });
        }

        let job_row = PrintJobRow {
            id: job_id,
            queue_date: today_local,
            queue_number,
            queue_code,
            customer_name,
            status: STATUS_PENDING.to_string(),
            client_ip,
            total_files: file_rows.len() as i32,
            total_size_bytes,
            created_at: now_utc,
            updated_at: now_utc,
            completed_at: None,
        };

        let insert_result: Result<(), AppError> = async {
            self.repo.insert_job(&mut tx, &job_row).await?;
            for f in &file_rows {
                self.repo.insert_file(&mut tx, f).await?;
            }
            tx.commit().await.map_err(AppError::Database)?;
            Ok(())
        }
        .await;

        drop(_guard);

        if let Err(err) = insert_result {
            self.storage.delete_relative_files(&moved_rel_paths).await;
            return Err(err);
        }

        let response = map_job_response(job_row, file_rows);

        tracing::info!(
            job_id = %response.id,
            queue_code = %response.queue_code,
            total_files = response.total_files,
            total_size_bytes = response.total_size_bytes,
            "New print job created"
        );

        self.broadcast_event(&RealtimeQueueEvent::JobCreated {
            job: response.clone(),
        })
        .await;

        Ok(response)
    }

    pub async fn list_jobs(
        &self,
        status: Option<&str>,
        search: Option<&str>,
        limit: Option<i64>,
    ) -> Result<PrintQueueListResponse, AppError> {
        let normalized_status = match status.map(|s| s.trim().to_ascii_lowercase()) {
            Some(s) if !s.is_empty() && s != "all" => {
                if !is_valid_status(&s) {
                    return Err(AppError::bad_request(
                        format!("Invalid status filter '{}'", s),
                        CODE_INVALID_JOB_STATUS,
                    ));
                }
                Some(s)
            }
            _ => None,
        };

        let today = Local::now().date_naive();
        let rows = self
            .repo
            .list_jobs(normalized_status.as_deref(), search, limit.unwrap_or(200))
            .await?;
        let stats = self.repo.get_stats(today).await?;

        let jobs = rows
            .into_iter()
            .map(|(job, files)| map_job_response(job, files))
            .collect();

        Ok(PrintQueueListResponse { jobs, stats })
    }

    pub async fn get_job(&self, job_id: Uuid) -> Result<PrintJobResponse, AppError> {
        let Some((job, files)) = self.repo.find_job_by_id(job_id).await? else {
            return Err(AppError::print_job_not_found());
        };

        Ok(map_job_response(job, files))
    }

    pub async fn update_status(
        &self,
        job_id: Uuid,
        raw_status: &str,
    ) -> Result<PrintJobResponse, AppError> {
        let status = raw_status.trim().to_ascii_lowercase();
        if !is_valid_status(&status) {
            return Err(AppError::bad_request(
                format!(
                    "Invalid status '{}'. Allowed values: pending, printing, completed",
                    raw_status
                ),
                CODE_INVALID_JOB_STATUS,
            ));
        }

        let completed_at = if status == STATUS_COMPLETED {
            Some(Utc::now())
        } else {
            None
        };

        let mut tx = self.pool.begin().await?;
        let updated = self
            .repo
            .update_job_status(&mut tx, job_id, &status, completed_at)
            .await?;
        let Some(job_row) = updated else {
            return Err(AppError::print_job_not_found());
        };
        tx.commit().await?;

        let (_, files) = self
            .repo
            .find_job_by_id(job_row.id)
            .await?
            .unwrap_or_else(|| (job_row.clone(), Vec::new()));

        let response = map_job_response(job_row, files);

        tracing::info!(
            job_id = %response.id,
            queue_code = %response.queue_code,
            status = %response.status,
            "Print job status updated"
        );

        self.broadcast_event(&RealtimeQueueEvent::JobUpdated {
            job: response.clone(),
        })
        .await;

        Ok(response)
    }

    pub async fn delete_job(&self, job_id: Uuid) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await?;
        let deleted_files = self.repo.delete_job(&mut tx, job_id).await?;
        let Some(files) = deleted_files else {
            return Err(AppError::print_job_not_found());
        };
        tx.commit().await?;

        let rel_paths: Vec<String> = files.into_iter().map(|f| f.relative_path).collect();
        self.storage.delete_relative_files(&rel_paths).await;

        tracing::info!(job_id = %job_id, "Print job deleted");

        self.broadcast_event(&RealtimeQueueEvent::JobDeleted { job_id })
            .await;

        Ok(())
    }

    pub async fn get_file_for_serving(
        &self,
        file_id: Uuid,
    ) -> Result<(PrintFileRow, PathBuf), AppError> {
        let Some(file) = self.repo.find_file_by_id(file_id).await? else {
            return Err(AppError::print_file_not_found());
        };

        let path = self.storage.resolve_safe_path(&file.relative_path)?;
        if !path.is_file() {
            return Err(AppError::not_found(
                "Stored file is no longer available on disk",
                CODE_PRINT_FILE_NOT_FOUND,
            ));
        }

        Ok((file, path))
    }

    pub async fn open_job_folder(&self, job_id: Uuid) -> Result<(), AppError> {
        let Some((_job, files)) = self.repo.find_job_by_id(job_id).await? else {
            return Err(AppError::print_job_not_found());
        };

        let first = files.first().ok_or_else(|| {
            AppError::not_found("Job has no files to open", CODE_PRINT_FILE_NOT_FOUND)
        })?;

        let file_path = self.storage.resolve_safe_path(&first.relative_path)?;
        let dir_path = file_path.parent().ok_or_else(|| {
            AppError::bad_request("Cannot determine job folder path", CODE_STORAGE_ERROR)
        })?;

        self.storage.open_path_in_explorer(dir_path, false).await
    }

    pub async fn reveal_file(&self, file_id: Uuid) -> Result<(), AppError> {
        let (_file, path) = self.get_file_for_serving(file_id).await?;
        self.storage.open_path_in_explorer(&path, true).await
    }

    pub async fn cleanup_completed(&self) -> Result<CleanupResultResponse, AppError> {
        let targets = self.repo.find_jobs_for_completed_cleanup().await?;
        self.cleanup_targets(targets).await
    }

    pub async fn cleanup_old(
        &self,
        hours: Option<i64>,
        include_pending: bool,
    ) -> Result<CleanupResultResponse, AppError> {
        let max_age_hours = hours
            .filter(|&h| h > 0)
            .unwrap_or(self.config.auto_cleanup_hours);
        let cutoff = Utc::now() - Duration::hours(max_age_hours);
        let targets = self
            .repo
            .find_jobs_older_than(cutoff, include_pending)
            .await?;
        self.cleanup_targets(targets).await
    }

    async fn cleanup_targets(
        &self,
        targets: Vec<(Uuid, Vec<PrintFileRow>)>,
    ) -> Result<CleanupResultResponse, AppError> {
        if targets.is_empty() {
            return Ok(CleanupResultResponse {
                deleted_jobs: 0,
                deleted_files: 0,
                freed_bytes: 0,
            });
        }

        let ids: Vec<Uuid> = targets.iter().map(|(id, _)| *id).collect();
        let mut rel_paths = Vec::new();
        let mut freed_bytes: u64 = 0;

        for (_, files) in &targets {
            for f in files {
                rel_paths.push(f.relative_path.clone());
                if f.size_bytes > 0 {
                    freed_bytes += f.size_bytes as u64;
                }
            }
        }

        let mut tx = self.pool.begin().await?;
        let deleted_jobs = self.repo.delete_jobs_by_ids(&mut tx, &ids).await? as usize;
        tx.commit().await?;

        let deleted_files = rel_paths.len();
        self.storage.delete_relative_files(&rel_paths).await;

        tracing::info!(
            deleted_jobs = deleted_jobs,
            deleted_files = deleted_files,
            freed_bytes = freed_bytes,
            "Print queue cleanup completed"
        );

        self.broadcast_event(&RealtimeQueueEvent::CleanupCompleted {
            deleted_jobs,
            deleted_files,
            freed_bytes,
        })
        .await;

        Ok(CleanupResultResponse {
            deleted_jobs,
            deleted_files,
            freed_bytes,
        })
    }

    pub fn resolve_public_endpoint(&self) -> (String, String) {
        if let Some(hint) = &self.config.public_host_hint {
            let url = if hint.starts_with("http://") || hint.starts_with("https://") {
                hint.clone()
            } else {
                format!("http://{}", hint)
            };
            let ip = hint
                .trim_start_matches("http://")
                .trim_start_matches("https://")
                .split('/')
                .next()
                .unwrap_or(hint)
                .split(':')
                .next()
                .unwrap_or(hint)
                .to_string();
            return (ip, url);
        }

        let ip = detect_local_ipv4().unwrap_or_else(|| "127.0.0.1".to_string());
        let url = format!("http://{}:{}", ip, self.config.port);
        (ip, url)
    }

    pub fn get_public_config(&self) -> PublicConfigResponse {
        let (local_ip, local_url) = self.resolve_public_endpoint();
        PublicConfigResponse {
            shop_name: self.config.shop_name.clone(),
            max_file_size_mb: self.config.max_file_size_mb,
            max_files_per_upload: self.config.max_files_per_upload,
            local_url,
            local_ip,
            port: self.config.port,
            auto_cleanup_enabled: self.config.auto_cleanup_enabled,
            auto_cleanup_hours: self.config.auto_cleanup_hours,
            requires_access_code: false,
            public_url: None,
        }
    }

    pub fn get_mikrotik_guide(&self) -> MikrotikGuideResponse {
        let (server_ip, local_url) = self.resolve_public_endpoint();
        let walled_garden_cmd = format!(
            "/ip hotspot walled-garden ip add action=accept disabled=no dst-address={} comment=\"ExaDrop Print Server\"",
            server_ip
        );
        let dns_static_cmd = format!(
            "/ip dns static add name=print.lokal address={} comment=\"ExaDrop Portal Alias\"",
            server_ip
        );
        let login_html = format!(
            r#"<!DOCTYPE html>
<html lang="id">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <meta http-equiv="refresh" content="0;url={url}/">
  <title>ExaDrop — Mengarahkan ke Upload Print...</title>
  <script>window.location.replace("{url}/");</script>
</head>
<body style="font-family:sans-serif;text-align:center;padding:40px 20px;">
  <h2>Membuka ExaDrop Upload Print...</h2>
  <p>Jika tidak terbuka otomatis, tekan tombol di bawah:</p>
  <a href="{url}/" style="display:inline-block;padding:16px 28px;background:#1d4ed8;color:#fff;border-radius:12px;text-decoration:none;font-weight:bold;font-size:18px;">Buka Upload File</a>
  <p style="margin-top:20px;color:#475569;font-size:14px;">Alamat lokal: <strong>{url}</strong></p>
</body>
</html>"#,
            url = local_url
        );

        MikrotikGuideResponse {
            server_ip,
            port: self.config.port,
            local_url,
            walled_garden_cmd,
            dns_static_cmd,
            login_html,
        }
    }

    async fn broadcast_event(&self, event: &RealtimeQueueEvent) {
        if let Ok(payload) = serde_json::to_string(event) {
            self.hub.broadcast(payload).await;
        }
    }
}

fn map_job_response(job: PrintJobRow, files: Vec<PrintFileRow>) -> PrintJobResponse {
    let mapped_files = files
        .into_iter()
        .map(|f| PrintFileResponse {
            id: f.id,
            job_id: f.job_id,
            original_name: f.original_name,
            is_previewable: is_safe_inline_mime(&f.mime_type),
            mime_type: f.mime_type,
            file_category: f.file_category,
            size_bytes: f.size_bytes,
            preview_url: format!("/api/v1/print-queue/files/{}/preview", f.id),
            download_url: format!("/api/v1/print-queue/files/{}/download", f.id),
            created_at: f.created_at,
        })
        .collect();

    PrintJobResponse {
        id: job.id,
        queue_number: job.queue_number,
        queue_code: job.queue_code,
        customer_name: job.customer_name,
        status: job.status,
        client_ip: job.client_ip,
        total_files: job.total_files,
        total_size_bytes: job.total_size_bytes,
        files: mapped_files,
        created_at: job.created_at,
        updated_at: job.updated_at,
        completed_at: job.completed_at,
    }
}

async fn move_file_cross_device(from: &PathBuf, to: &PathBuf) -> std::io::Result<()> {
    match tokio::fs::rename(from, to).await {
        Ok(()) => Ok(()),
        Err(_) => {
            tokio::fs::copy(from, to).await?;
            let _ = tokio::fs::remove_file(from).await;
            Ok(())
        }
    }
}

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{QueryBuilder, Sqlite, SqlitePool, Transaction};
use std::collections::HashMap;
use uuid::Uuid;

use crate::{modules::print_queue::dto::QueueStatsResponse, pkg::errors::AppError};

#[derive(Debug, Clone)]
pub struct PrintJobRow {
    pub id: Uuid,
    pub queue_date: NaiveDate,
    pub queue_number: i32,
    pub queue_code: String,
    pub customer_name: String,
    pub status: String,
    pub client_ip: Option<String>,
    pub total_files: i32,
    pub total_size_bytes: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct PrintFileRow {
    pub id: Uuid,
    pub job_id: Uuid,
    pub original_name: String,
    pub stored_name: String,
    pub relative_path: String,
    pub mime_type: String,
    pub file_category: String,
    pub size_bytes: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, sqlx::FromRow)]
struct PrintJobDbRow {
    id: String,
    queue_date: String,
    queue_number: i64,
    queue_code: String,
    customer_name: String,
    status: String,
    client_ip: Option<String>,
    total_files: i64,
    total_size_bytes: i64,
    created_at: String,
    updated_at: String,
    completed_at: Option<String>,
}

impl TryFrom<PrintJobDbRow> for PrintJobRow {
    type Error = AppError;

    fn try_from(r: PrintJobDbRow) -> Result<Self, Self::Error> {
        let id = Uuid::parse_str(&r.id)
            .map_err(|e| AppError::internal(format!("Invalid job UUID '{}': {}", r.id, e)))?;
        let queue_date = NaiveDate::parse_from_str(&r.queue_date, "%Y-%m-%d").map_err(|e| {
            AppError::internal(format!("Invalid queue_date '{}': {}", r.queue_date, e))
        })?;
        let created_at = parse_rfc3339(&r.created_at, "created_at")?;
        let updated_at = parse_rfc3339(&r.updated_at, "updated_at")?;
        let completed_at = match r.completed_at {
            Some(ref s) => Some(parse_rfc3339(s, "completed_at")?),
            None => None,
        };

        Ok(Self {
            id,
            queue_date,
            queue_number: r.queue_number as i32,
            queue_code: r.queue_code,
            customer_name: r.customer_name,
            status: r.status,
            client_ip: r.client_ip,
            total_files: r.total_files as i32,
            total_size_bytes: r.total_size_bytes,
            created_at,
            updated_at,
            completed_at,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct PrintFileDbRow {
    id: String,
    job_id: String,
    original_name: String,
    stored_name: String,
    relative_path: String,
    mime_type: String,
    file_category: String,
    size_bytes: i64,
    created_at: String,
}

impl TryFrom<PrintFileDbRow> for PrintFileRow {
    type Error = AppError;

    fn try_from(r: PrintFileDbRow) -> Result<Self, Self::Error> {
        let id = Uuid::parse_str(&r.id)
            .map_err(|e| AppError::internal(format!("Invalid file UUID '{}': {}", r.id, e)))?;
        let job_id = Uuid::parse_str(&r.job_id).map_err(|e| {
            AppError::internal(format!("Invalid file job_id '{}': {}", r.job_id, e))
        })?;
        let created_at = parse_rfc3339(&r.created_at, "created_at")?;

        Ok(Self {
            id,
            job_id,
            original_name: r.original_name,
            stored_name: r.stored_name,
            relative_path: r.relative_path,
            mime_type: r.mime_type,
            file_category: r.file_category,
            size_bytes: r.size_bytes,
            created_at,
        })
    }
}

fn parse_rfc3339(raw: &str, field: &str) -> Result<DateTime<Utc>, AppError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| AppError::internal(format!("Invalid {} timestamp '{}': {}", field, raw, e)))
}

#[async_trait]
pub trait PrintQueueRepository: Send + Sync {
    async fn allocate_next_queue_number(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        queue_date: NaiveDate,
    ) -> Result<i32, AppError>;

    async fn insert_job(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        job: &PrintJobRow,
    ) -> Result<(), AppError>;

    async fn insert_file(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        file: &PrintFileRow,
    ) -> Result<(), AppError>;

    async fn list_jobs(
        &self,
        status: Option<&str>,
        search: Option<&str>,
        limit: i64,
    ) -> Result<Vec<(PrintJobRow, Vec<PrintFileRow>)>, AppError>;

    async fn find_job_by_id(
        &self,
        job_id: Uuid,
    ) -> Result<Option<(PrintJobRow, Vec<PrintFileRow>)>, AppError>;

    async fn find_file_by_id(&self, file_id: Uuid) -> Result<Option<PrintFileRow>, AppError>;

    async fn update_job_status(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        job_id: Uuid,
        status: &str,
        completed_at: Option<DateTime<Utc>>,
    ) -> Result<Option<PrintJobRow>, AppError>;

    async fn delete_job(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        job_id: Uuid,
    ) -> Result<Option<Vec<PrintFileRow>>, AppError>;

    async fn find_jobs_for_completed_cleanup(
        &self,
    ) -> Result<Vec<(Uuid, Vec<PrintFileRow>)>, AppError>;

    async fn find_jobs_older_than(
        &self,
        cutoff: DateTime<Utc>,
        include_pending: bool,
    ) -> Result<Vec<(Uuid, Vec<PrintFileRow>)>, AppError>;

    async fn delete_jobs_by_ids(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        ids: &[Uuid],
    ) -> Result<u64, AppError>;

    async fn get_stats(&self, today: NaiveDate) -> Result<QueueStatsResponse, AppError>;
}

pub struct SqlitePrintQueueRepository {
    pool: SqlitePool,
}

impl SqlitePrintQueueRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    async fn fetch_files_for_jobs(
        &self,
        job_ids: &[Uuid],
    ) -> Result<HashMap<Uuid, Vec<PrintFileRow>>, AppError> {
        if job_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
            "SELECT id, job_id, original_name, stored_name, relative_path, mime_type, file_category, size_bytes, created_at FROM print_files WHERE job_id IN (",
        );
        let mut separated = qb.separated(", ");
        for id in job_ids {
            separated.push_bind(id.to_string());
        }
        separated.push_unseparated(") ORDER BY created_at ASC, original_name ASC");

        let rows: Vec<PrintFileDbRow> = qb.build_query_as().fetch_all(&self.pool).await?;

        let mut grouped: HashMap<Uuid, Vec<PrintFileRow>> = HashMap::new();
        for db_row in rows {
            let file = PrintFileRow::try_from(db_row)?;
            grouped.entry(file.job_id).or_default().push(file);
        }
        Ok(grouped)
    }
}

#[async_trait]
impl PrintQueueRepository for SqlitePrintQueueRepository {
    async fn allocate_next_queue_number(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        queue_date: NaiveDate,
    ) -> Result<i32, AppError> {
        let next_num: (i64,) = sqlx::query_as(
            "SELECT COALESCE(MAX(queue_number), 0) + 1 FROM print_jobs WHERE queue_date = ?",
        )
        .bind(queue_date.format("%Y-%m-%d").to_string())
        .fetch_one(&mut **tx)
        .await?;

        Ok(next_num.0 as i32)
    }

    async fn insert_job(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        job: &PrintJobRow,
    ) -> Result<(), AppError> {
        sqlx::query(
            r#"
            INSERT INTO print_jobs (
                id, queue_date, queue_number, queue_code, customer_name,
                status, client_ip, total_files, total_size_bytes,
                created_at, updated_at, completed_at
            )
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(job.id.to_string())
        .bind(job.queue_date.format("%Y-%m-%d").to_string())
        .bind(job.queue_number as i64)
        .bind(&job.queue_code)
        .bind(&job.customer_name)
        .bind(&job.status)
        .bind(&job.client_ip)
        .bind(job.total_files as i64)
        .bind(job.total_size_bytes)
        .bind(job.created_at.to_rfc3339())
        .bind(job.updated_at.to_rfc3339())
        .bind(job.completed_at.map(|d| d.to_rfc3339()))
        .execute(&mut **tx)
        .await?;

        Ok(())
    }

    async fn insert_file(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        file: &PrintFileRow,
    ) -> Result<(), AppError> {
        sqlx::query(
            r#"
            INSERT INTO print_files (
                id, job_id, original_name, stored_name, relative_path,
                mime_type, file_category, size_bytes, created_at
            )
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(file.id.to_string())
        .bind(file.job_id.to_string())
        .bind(&file.original_name)
        .bind(&file.stored_name)
        .bind(&file.relative_path)
        .bind(&file.mime_type)
        .bind(&file.file_category)
        .bind(file.size_bytes)
        .bind(file.created_at.to_rfc3339())
        .execute(&mut **tx)
        .await?;

        Ok(())
    }

    async fn list_jobs(
        &self,
        status: Option<&str>,
        search: Option<&str>,
        limit: i64,
    ) -> Result<Vec<(PrintJobRow, Vec<PrintFileRow>)>, AppError> {
        let clamped_limit = limit.clamp(1, 500);
        let search_pattern = search
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", s.to_lowercase()));

        let db_rows: Vec<PrintJobDbRow> = sqlx::query_as(
            r#"
            SELECT j.id, j.queue_date, j.queue_number, j.queue_code, j.customer_name,
                   j.status, j.client_ip, j.total_files, j.total_size_bytes,
                   j.created_at, j.updated_at, j.completed_at
            FROM print_jobs j
            WHERE (?1 IS NULL OR j.status = ?1)
              AND (
                    ?2 IS NULL
                    OR LOWER(j.queue_code) LIKE ?2
                    OR LOWER(j.customer_name) LIKE ?2
                    OR EXISTS (
                        SELECT 1 FROM print_files f
                        WHERE f.job_id = j.id AND LOWER(f.original_name) LIKE ?2
                    )
                  )
            ORDER BY
                CASE j.status
                    WHEN 'pending' THEN 0
                    WHEN 'printing' THEN 1
                    ELSE 2
                END,
                j.created_at DESC
            LIMIT ?3
            "#,
        )
        .bind(status)
        .bind(search_pattern)
        .bind(clamped_limit)
        .fetch_all(&self.pool)
        .await?;

        let mut jobs = Vec::with_capacity(db_rows.len());
        let mut job_ids = Vec::with_capacity(db_rows.len());
        for row in db_rows {
            let job = PrintJobRow::try_from(row)?;
            job_ids.push(job.id);
            jobs.push(job);
        }

        let mut grouped = self.fetch_files_for_jobs(&job_ids).await?;
        Ok(jobs
            .into_iter()
            .map(|j| {
                let files = grouped.remove(&j.id).unwrap_or_default();
                (j, files)
            })
            .collect())
    }

    async fn find_job_by_id(
        &self,
        job_id: Uuid,
    ) -> Result<Option<(PrintJobRow, Vec<PrintFileRow>)>, AppError> {
        let db_row: Option<PrintJobDbRow> = sqlx::query_as(
            r#"
            SELECT id, queue_date, queue_number, queue_code, customer_name,
                   status, client_ip, total_files, total_size_bytes,
                   created_at, updated_at, completed_at
            FROM print_jobs
            WHERE id = ?
            "#,
        )
        .bind(job_id.to_string())
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = db_row else {
            return Ok(None);
        };

        let job = PrintJobRow::try_from(row)?;
        let mut grouped = self.fetch_files_for_jobs(&[job.id]).await?;
        let files = grouped.remove(&job.id).unwrap_or_default();
        Ok(Some((job, files)))
    }

    async fn find_file_by_id(&self, file_id: Uuid) -> Result<Option<PrintFileRow>, AppError> {
        let db_row: Option<PrintFileDbRow> = sqlx::query_as(
            r#"
            SELECT id, job_id, original_name, stored_name, relative_path,
                   mime_type, file_category, size_bytes, created_at
            FROM print_files
            WHERE id = ?
            "#,
        )
        .bind(file_id.to_string())
        .fetch_optional(&self.pool)
        .await?;

        match db_row {
            Some(row) => Ok(Some(PrintFileRow::try_from(row)?)),
            None => Ok(None),
        }
    }

    async fn update_job_status(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        job_id: Uuid,
        status: &str,
        completed_at: Option<DateTime<Utc>>,
    ) -> Result<Option<PrintJobRow>, AppError> {
        let updated_at = Utc::now().to_rfc3339();
        let res = sqlx::query(
            r#"
            UPDATE print_jobs
            SET status = ?,
                updated_at = ?,
                completed_at = ?
            WHERE id = ?
            "#,
        )
        .bind(status)
        .bind(&updated_at)
        .bind(completed_at.map(|d| d.to_rfc3339()))
        .bind(job_id.to_string())
        .execute(&mut **tx)
        .await?;

        if res.rows_affected() == 0 {
            return Ok(None);
        }

        let db_row: Option<PrintJobDbRow> = sqlx::query_as(
            r#"
            SELECT id, queue_date, queue_number, queue_code, customer_name,
                   status, client_ip, total_files, total_size_bytes,
                   created_at, updated_at, completed_at
            FROM print_jobs
            WHERE id = ?
            "#,
        )
        .bind(job_id.to_string())
        .fetch_optional(&mut **tx)
        .await?;

        match db_row {
            Some(row) => Ok(Some(PrintJobRow::try_from(row)?)),
            None => Ok(None),
        }
    }

    async fn delete_job(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        job_id: Uuid,
    ) -> Result<Option<Vec<PrintFileRow>>, AppError> {
        let existing: Option<(String,)> = sqlx::query_as("SELECT id FROM print_jobs WHERE id = ?")
            .bind(job_id.to_string())
            .fetch_optional(&mut **tx)
            .await?;

        if existing.is_none() {
            return Ok(None);
        }

        let db_files: Vec<PrintFileDbRow> = sqlx::query_as(
            r#"
            SELECT id, job_id, original_name, stored_name, relative_path,
                   mime_type, file_category, size_bytes, created_at
            FROM print_files
            WHERE job_id = ?
            "#,
        )
        .bind(job_id.to_string())
        .fetch_all(&mut **tx)
        .await?;

        sqlx::query("DELETE FROM print_jobs WHERE id = ?")
            .bind(job_id.to_string())
            .execute(&mut **tx)
            .await?;

        let mut files = Vec::with_capacity(db_files.len());
        for f in db_files {
            files.push(PrintFileRow::try_from(f)?);
        }
        Ok(Some(files))
    }

    async fn find_jobs_for_completed_cleanup(
        &self,
    ) -> Result<Vec<(Uuid, Vec<PrintFileRow>)>, AppError> {
        let raw_ids: Vec<(String,)> =
            sqlx::query_as("SELECT id FROM print_jobs WHERE status = 'completed'")
                .fetch_all(&self.pool)
                .await?;

        let mut job_ids = Vec::with_capacity(raw_ids.len());
        for (id_str,) in raw_ids {
            job_ids.push(
                Uuid::parse_str(&id_str)
                    .map_err(|e| AppError::internal(format!("Invalid job UUID: {}", e)))?,
            );
        }

        let mut grouped = self.fetch_files_for_jobs(&job_ids).await?;
        Ok(job_ids
            .into_iter()
            .map(|id| {
                let files = grouped.remove(&id).unwrap_or_default();
                (id, files)
            })
            .collect())
    }

    async fn find_jobs_older_than(
        &self,
        cutoff: DateTime<Utc>,
        include_pending: bool,
    ) -> Result<Vec<(Uuid, Vec<PrintFileRow>)>, AppError> {
        let cutoff_str = cutoff.to_rfc3339();
        let raw_ids: Vec<(String,)> = if include_pending {
            sqlx::query_as("SELECT id FROM print_jobs WHERE created_at < ?")
                .bind(cutoff_str)
                .fetch_all(&self.pool)
                .await?
        } else {
            sqlx::query_as(
                "SELECT id FROM print_jobs WHERE status = 'completed' AND created_at < ?",
            )
            .bind(cutoff_str)
            .fetch_all(&self.pool)
            .await?
        };

        let mut job_ids = Vec::with_capacity(raw_ids.len());
        for (id_str,) in raw_ids {
            job_ids.push(
                Uuid::parse_str(&id_str)
                    .map_err(|e| AppError::internal(format!("Invalid job UUID: {}", e)))?,
            );
        }

        let mut grouped = self.fetch_files_for_jobs(&job_ids).await?;
        Ok(job_ids
            .into_iter()
            .map(|id| {
                let files = grouped.remove(&id).unwrap_or_default();
                (id, files)
            })
            .collect())
    }

    async fn delete_jobs_by_ids(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        ids: &[Uuid],
    ) -> Result<u64, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }

        let mut qb: QueryBuilder<Sqlite> =
            QueryBuilder::new("DELETE FROM print_jobs WHERE id IN (");
        let mut separated = qb.separated(", ");
        for id in ids {
            separated.push_bind(id.to_string());
        }
        separated.push_unseparated(")");

        let res = qb.build().execute(&mut **tx).await?;
        Ok(res.rows_affected())
    }

    async fn get_stats(&self, today: NaiveDate) -> Result<QueueStatsResponse, AppError> {
        let row: (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
            r#"
            SELECT
                COALESCE(SUM(CASE WHEN status = 'pending' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status = 'printing' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status = 'completed' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN queue_date = ? THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(total_files), 0),
                COALESCE(SUM(total_size_bytes), 0)
            FROM print_jobs
            "#,
        )
        .bind(today.format("%Y-%m-%d").to_string())
        .fetch_one(&self.pool)
        .await?;

        Ok(QueueStatsResponse {
            pending_count: row.0,
            printing_count: row.1,
            completed_count: row.2,
            today_jobs_count: row.3,
            total_files_count: row.4,
            total_size_bytes: row.5,
        })
    }
}

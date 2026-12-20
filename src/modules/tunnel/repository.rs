use async_trait::async_trait;
use chrono::Utc;
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::collections::HashMap;

use crate::pkg::errors::AppError;

#[async_trait]
pub trait SettingsRepository: Send + Sync {
    async fn get_all(&self) -> Result<HashMap<String, String>, AppError>;

    async fn upsert_many(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        pairs: &[(String, String)],
    ) -> Result<(), AppError>;
}

pub struct SqliteSettingsRepository {
    pool: SqlitePool,
}

impl SqliteSettingsRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SettingsRepository for SqliteSettingsRepository {
    async fn get_all(&self) -> Result<HashMap<String, String>, AppError> {
        let rows: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM app_settings")
            .fetch_all(&self.pool)
            .await?;

        Ok(rows.into_iter().collect())
    }

    async fn upsert_many(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        pairs: &[(String, String)],
    ) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        for (key, value) in pairs {
            sqlx::query(
                r#"
                INSERT INTO app_settings (key, value, updated_at)
                VALUES (?, ?, ?)
                ON CONFLICT(key) DO UPDATE
                SET value = excluded.value,
                    updated_at = excluded.updated_at
                "#,
            )
            .bind(key)
            .bind(value)
            .bind(&now)
            .execute(&mut **tx)
            .await?;
        }
        Ok(())
    }
}

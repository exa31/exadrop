use chrono::Utc;
use exadrop::{
    config::AppConfig,
    database::sqlite::{
        create_sqlite_pool, revert_last_migration, revert_migration, run_migrations,
    },
    pkg::logging::init_logger,
};
use std::{env, fs, path::Path};
use tracing::info;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = AppConfig::from_env();
    init_logger(&config);

    let args: Vec<String> = env::args().collect();
    let action = args.get(1).map(|s| s.as_str()).unwrap_or("help");

    match action {
        "up" => {
            info!("Running pending SQLite migrations...");
            let pool = create_sqlite_pool(&config.database_url).await?;
            run_migrations(&pool).await?;
            info!("SQLite migrations applied successfully");
        }
        "down" | "rollback" | "revert" => {
            info!("Rolling back latest SQLite migration...");
            let pool = create_sqlite_pool(&config.database_url).await?;
            revert_last_migration(&pool).await?;
            info!("Rollback executed successfully");
        }
        "revert-to" => {
            let target_version = args.get(2).and_then(|v| v.parse::<i64>().ok()).expect(
                "Please provide target version: cargo run --bin migrate -- revert-to <version>",
            );
            info!(target_version, "Rolling back to target version...");
            let pool = create_sqlite_pool(&config.database_url).await?;
            revert_migration(&pool, target_version).await?;
            info!(target_version, "Rollback executed successfully");
        }
        "create" => {
            let name = args
                .get(2)
                .expect("Please specify migration name: cargo run --bin migrate -- create <name>");

            let timestamp = Utc::now().format("%Y%m%d%H%M%S");
            let clean_name = name.replace(' ', "_").to_lowercase();

            let up_filename = format!("{}_{}.up.sql", timestamp, clean_name);
            let down_filename = format!("{}_{}.down.sql", timestamp, clean_name);

            let migrations_dir = Path::new("migrations");
            fs::create_dir_all(migrations_dir)?;

            fs::write(
                migrations_dir.join(&up_filename),
                format!("-- Migration UP: {}\n", clean_name),
            )?;
            fs::write(
                migrations_dir.join(&down_filename),
                format!("-- Migration DOWN (Rollback): {}\n", clean_name),
            )?;

            info!(up = %up_filename, down = %down_filename, "Created reversible migration pair");
        }
        "status" => {
            let pool = create_sqlite_pool(&config.database_url).await?;
            let applied_rows: Vec<(i64, String, String)> = sqlx::query_as(
                "SELECT version, description, installed_on FROM _sqlx_migrations ORDER BY version ASC",
            )
            .fetch_all(&pool)
            .await
            .unwrap_or_default();

            if applied_rows.is_empty() {
                info!("No applied migrations recorded yet");
            } else {
                for (ver, desc, installed_on) in applied_rows {
                    info!(version = ver, description = %desc, installed_on = %installed_on, "Applied migration");
                }
            }
        }
        _ => {
            info!("Usage: migrate <up|down|revert-to <ver>|create <name>|status>");
        }
    }

    Ok(())
}

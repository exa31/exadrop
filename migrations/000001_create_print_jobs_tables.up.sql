-- Migration UP: create print_jobs and print_files tables (SQLite)
CREATE TABLE IF NOT EXISTS print_jobs (
    id TEXT PRIMARY KEY,
    queue_date TEXT NOT NULL,
    queue_number INTEGER NOT NULL,
    queue_code TEXT NOT NULL,
    customer_name TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'printing', 'completed')),
    client_ip TEXT,
    total_files INTEGER NOT NULL DEFAULT 0,
    total_size_bytes INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT NULL,
    UNIQUE (queue_date, queue_number)
);

CREATE INDEX IF NOT EXISTS idx_print_jobs_status_created
    ON print_jobs (status, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_print_jobs_queue_date
    ON print_jobs (queue_date, queue_number DESC);

CREATE TABLE IF NOT EXISTS print_files (
    id TEXT PRIMARY KEY,
    job_id TEXT NOT NULL REFERENCES print_jobs(id) ON DELETE CASCADE,
    original_name TEXT NOT NULL,
    stored_name TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    file_category TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_print_files_job_id
    ON print_files (job_id);

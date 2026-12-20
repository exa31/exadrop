-- Migration DOWN: drop print_files and print_jobs tables (SQLite)
DROP TABLE IF EXISTS print_files;
DROP TABLE IF EXISTS print_jobs;

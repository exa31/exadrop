//! Centralized machine-readable semantic response and error codes.
//! Adheres strictly to AGENTS.md error handling guidelines.

pub const CODE_SUCCESS: &str = "SUCCESS";
pub const CODE_CREATED: &str = "CREATED";

pub const CODE_BAD_REQUEST: &str = "BAD_REQUEST";
pub const CODE_VALIDATION_ERROR: &str = "VALIDATION_ERROR";
pub const CODE_UNAUTHORIZED: &str = "UNAUTHORIZED";
pub const CODE_FORBIDDEN: &str = "FORBIDDEN";
pub const CODE_NOT_FOUND: &str = "NOT_FOUND";
pub const CODE_CONFLICT: &str = "CONFLICT";
pub const CODE_UNPROCESSABLE_ENTITY: &str = "UNPROCESSABLE_ENTITY";

// Domain-specific Print Queue Codes
pub const CODE_PRINT_JOB_NOT_FOUND: &str = "PRINT_JOB_NOT_FOUND";
pub const CODE_PRINT_FILE_NOT_FOUND: &str = "PRINT_FILE_NOT_FOUND";
pub const CODE_NO_FILES_UPLOADED: &str = "NO_FILES_UPLOADED";
pub const CODE_TOO_MANY_FILES: &str = "TOO_MANY_FILES";
pub const CODE_FILE_TOO_LARGE: &str = "FILE_TOO_LARGE";
pub const CODE_INVALID_FILE_NAME: &str = "INVALID_FILE_NAME";
pub const CODE_INVALID_JOB_STATUS: &str = "INVALID_JOB_STATUS";
pub const CODE_STORAGE_ERROR: &str = "STORAGE_ERROR";
pub const CODE_EXPLORER_OPEN_FAILED: &str = "EXPLORER_OPEN_FAILED";

// Domain-specific Tunnel & Security Codes
pub const CODE_TUNNEL_BINARY_MISSING: &str = "TUNNEL_BINARY_MISSING";
pub const CODE_TUNNEL_ALREADY_RUNNING: &str = "TUNNEL_ALREADY_RUNNING";
pub const CODE_TUNNEL_START_FAILED: &str = "TUNNEL_START_FAILED";
pub const CODE_TUNNEL_INVALID_CONFIG: &str = "TUNNEL_INVALID_CONFIG";
pub const CODE_RATE_LIMITED: &str = "RATE_LIMITED";
pub const CODE_INVALID_UPLOAD_CODE: &str = "INVALID_UPLOAD_CODE";
pub const CODE_LOCAL_ACCESS_ONLY: &str = "LOCAL_ACCESS_ONLY";
pub const CODE_INVALID_CASHIER_PIN: &str = "INVALID_CASHIER_PIN";

// System Codes
pub const CODE_INTERNAL_ERROR: &str = "INTERNAL_SERVER_ERROR";
pub const CODE_DATABASE_ERROR: &str = "DATABASE_ERROR";
pub const CODE_SERVICE_ERROR: &str = "SERVICE_ERROR";
pub const CODE_IDEMPOTENCY_IN_FLIGHT: &str = "IDEMPOTENCY_IN_FLIGHT";
pub const CODE_IDEMPOTENCY_KEY_REQUIRED: &str = "IDEMPOTENCY_KEY_REQUIRED";

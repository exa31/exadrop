use exadrop::modules::print_queue::storage::{
    build_content_disposition, classify_file, is_safe_inline_mime, sanitize_filename,
    StorageManager,
};
use tempfile::TempDir;
use uuid::Uuid;

#[test]
fn test_sanitize_filename_removes_traversal_and_illegal_chars() {
    assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
    assert_eq!(sanitize_filename(r"C:\Windows\System32\cmd.exe"), "cmd.exe");
    assert_eq!(
        sanitize_filename(r"C:\Users\Budi\skripsi:final?.pdf"),
        "skripsi_final.pdf"
    );
    assert_eq!(
        sanitize_filename("file<with>pipes|name*.docx"),
        "file_with_pipes_name.docx"
    );
    assert_eq!(
        sanitize_filename("tab\there\nline.txt"),
        "tab_here_line.txt"
    );
}

#[test]
fn test_sanitize_filename_windows_reserved_and_fallbacks() {
    assert_eq!(sanitize_filename("CON.txt"), "file_CON.txt");
    assert_eq!(sanitize_filename("prn"), "file_prn");
    assert_eq!(sanitize_filename("nul"), "file_nul");
    assert_eq!(sanitize_filename("COM1.pdf"), "file_COM1.pdf");
    assert_eq!(sanitize_filename("LPT9.xlsx"), "file_LPT9.xlsx");
    assert_eq!(sanitize_filename("   ...___   "), "document");
    assert_eq!(sanitize_filename(""), "document");
}

#[test]
fn test_sanitize_filename_preserves_unicode_and_extension_on_long_names() {
    assert_eq!(
        sanitize_filename("Laporan Keuangan 2026 — Final.xlsx"),
        "Laporan Keuangan 2026 — Final.xlsx"
    );

    let long_name = format!("{}.pdf", "a".repeat(220));
    let sanitized = sanitize_filename(&long_name);
    assert!(sanitized.ends_with(".pdf"));
    assert!(sanitized.chars().count() <= 130);
}

#[test]
fn test_classify_file_categories_and_xss_protection() {
    let (mime, cat, prev) = classify_file("foto.JPG", None);
    assert_eq!(mime, "image/jpeg");
    assert_eq!(cat, "image");
    assert!(prev);

    let (mime, cat, prev) = classify_file("scan.png", None);
    assert_eq!(mime, "image/png");
    assert_eq!(cat, "image");
    assert!(prev);

    let (mime, cat, prev) = classify_file("tugas.pdf", None);
    assert_eq!(mime, "application/pdf");
    assert_eq!(cat, "pdf");
    assert!(prev);

    let (_, cat, prev) = classify_file("surat.docx", None);
    assert_eq!(cat, "word");
    assert!(!prev);

    let (mime, cat, prev) = classify_file("rekap.xlsx", None);
    assert_eq!(cat, "excel");
    assert!(!prev);
    assert!(!is_safe_inline_mime(&mime));

    let (_, cat, prev) = classify_file("presentasi.pptx", None);
    assert_eq!(cat, "powerpoint");
    assert!(!prev);

    let (mime, cat, prev) = classify_file("catatan.txt", None);
    assert_eq!(cat, "document");
    assert!(prev);
    assert!(is_safe_inline_mime(&mime));

    // Security: active web content must NEVER be previewed inline
    for dangerous in [
        "evil.svg",
        "evil.svgz",
        "page.html",
        "page.htm",
        "feed.xml",
        "app.js",
    ] {
        let (dmime, _, dprev) = classify_file(dangerous, Some("text/html"));
        assert!(!dprev, "{} must not be inline-previewable", dangerous);
        assert!(
            !is_safe_inline_mime(&dmime),
            "{} MIME '{}' must not be safe inline",
            dangerous,
            dmime
        );
    }

    // Unknown extension falls back to safe declared image/pdf MIME
    let (mime, cat, prev) = classify_file("photo_without_ext", Some("image/webp; charset=binary"));
    assert_eq!(mime, "image/webp");
    assert_eq!(cat, "image");
    assert!(prev);
}

#[test]
fn test_build_content_disposition_sanitizes_quotes_and_non_ascii() {
    assert_eq!(
        build_content_disposition("attachment", "laporan.pdf"),
        "attachment; filename=\"laporan.pdf\""
    );
    assert_eq!(
        build_content_disposition("inline", "a\"b\\c.png"),
        "inline; filename=\"a_b_c.png\""
    );
    assert_eq!(
        build_content_disposition("attachment", ""),
        "attachment; filename=\"document\""
    );
}

#[tokio::test]
async fn test_storage_manager_session_dir_traversal_and_cleanup() {
    let tmp = TempDir::new().expect("create temp dir");
    let storage = StorageManager::new(tmp.path()).expect("init storage");

    let job_id = Uuid::parse_str("a1b2c3d4-e5f6-4789-8012-3456789abcde").unwrap();
    let rel_dir = StorageManager::build_session_rel_dir("2026-12-20", "#04", job_id);
    assert_eq!(
        rel_dir.to_string_lossy().replace('\\', "/"),
        "2026-12-20/Q04_a1b2c3d4"
    );

    assert!(storage.resolve_safe_path("../secret.txt").is_err());
    assert!(storage
        .resolve_safe_path("2026-12-20/../../etc/passwd")
        .is_err());
    assert!(storage.resolve_safe_path("/etc/passwd").is_err());
    assert!(storage.resolve_safe_path("").is_err());

    let rel_file = "2026-12-20/Q04_a1b2c3d4/dokumen.pdf";
    let full = storage.resolve_safe_path(rel_file).expect("valid path");
    tokio::fs::create_dir_all(full.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(&full, b"hello pdf").await.unwrap();
    assert!(full.exists());

    storage.delete_relative_files(&[rel_file.to_string()]).await;
    assert!(!full.exists());
    assert!(!full.parent().unwrap().exists());
    assert!(!full.parent().unwrap().parent().unwrap().exists());
    assert!(storage.base_dir().exists());
}

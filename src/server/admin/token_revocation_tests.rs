use super::*;
use axum::{body::Body, http::Request};
use tower::ServiceExt;

const OLD: &str = "old_read_only_token_01234567890123456789";
const NEW: &str = "new_read_only_token_01234567890123456789";

fn options(directory: Option<&FilePath>) -> ServerOptions {
    ServerOptions {
        admin_token: Some(BearerToken::new("admin_token_012345678901234567890123").unwrap()),
        read_only_token: Some(BearerToken::new(OLD).unwrap()),
        admin_directory: directory.map(FilePath::to_path_buf),
        ..ServerOptions::default()
    }
}

fn service(directory: &FilePath, options: &ServerOptions) -> Service {
    let mut service = Service::new(Database::create(directory.join("database.vlite"), 1).unwrap());
    service.admin = load_control(options).unwrap();
    service
}

#[tokio::test]
async fn revoked_token_is_rejected_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let options = options(Some(directory.path()));
    let mut service = service(directory.path(), &options);
    let response = revoke(State(service.clone())).await.unwrap().0;
    assert_eq!(response["read_only_revoked"], true);
    service.admin = load_control(&options).unwrap();
    assert_eq!(
        token_status(&service.admin.auth.lock().unwrap())["read_only_revoked"],
        true
    );
    let response = super::super::configured_routes(service)
        .oneshot(
            Request::builder()
                .uri("/v1/database")
                .header("authorization", format!("Bearer {OLD}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn reload_keeps_same_token_revoked_and_accepts_a_different_token() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("read-only-token");
    std::fs::write(&source, OLD).unwrap();
    let mut options = options(Some(directory.path()));
    options.read_only_token_file = Some(source.clone());
    let service = service(directory.path(), &options);
    let _ = revoke(State(service.clone())).await.unwrap();
    let status = reload(State(service.clone())).await.unwrap().0;
    assert_eq!(status["read_only_configured"], false);
    assert_eq!(status["read_only_revoked"], true);
    std::fs::write(&source, NEW).unwrap();
    let status = reload(State(service.clone())).await.unwrap().0;
    assert_eq!(status["read_only_configured"], true);
    assert_eq!(status["read_only_revoked"], false);
    assert!(
        service
            .admin
            .auth
            .lock()
            .unwrap()
            .read_only
            .as_ref()
            .unwrap()
            .accepts(NEW)
    );
    options.read_only_token = Some(BearerToken::new(NEW).unwrap());
    assert!(
        load_control(&options)
            .unwrap()
            .auth
            .lock()
            .unwrap()
            .read_only
            .as_ref()
            .unwrap()
            .accepts(NEW)
    );
}

#[tokio::test]
async fn revoking_a_rotated_token_does_not_forget_earlier_revocations() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("read-only-token");
    std::fs::write(&source, OLD).unwrap();
    let mut options = options(Some(directory.path()));
    options.read_only_token_file = Some(source.clone());
    let service = service(directory.path(), &options);
    let _ = revoke(State(service.clone())).await.unwrap();
    std::fs::write(&source, NEW).unwrap();
    let _ = reload(State(service.clone())).await.unwrap();
    let _ = revoke(State(service.clone())).await.unwrap();
    for token in [OLD, NEW] {
        options.read_only_token = Some(BearerToken::new(token).unwrap());
        assert!(
            load_control(&options)
                .unwrap()
                .auth
                .lock()
                .unwrap()
                .read_only
                .is_none()
        );
    }
}

#[test]
fn corrupt_revocation_marker_refuses_startup() {
    let directory = tempfile::tempdir().unwrap();
    for corrupt in ["", "not a fingerprint", "[]", "[\"not-sha256\"]"] {
        std::fs::write(
            directory.path().join("read-only-token-revocations.json"),
            corrupt,
        )
        .unwrap();
        let error = match load_control(&options(Some(directory.path()))) {
            Ok(_) => panic!("corrupt revocation marker accepted: {corrupt:?}"),
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("revocation"),
            "startup error should identify the revocation marker: {error}"
        );
    }
}

#[tokio::test]
async fn no_admin_directory_reports_runtime_only_and_blocks_reload() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("read-only-token");
    std::fs::write(&source, OLD).unwrap();
    let mut options = options(None);
    options.read_only_token_file = Some(source);
    let service = service(directory.path(), &options);
    let response = revoke(State(service.clone())).await.unwrap().0;
    assert!(response["note"].as_str().unwrap().contains("runtime-only"));
    let status = reload(State(service)).await.unwrap().0;
    assert_eq!(status["read_only_configured"], false);
    assert_eq!(status["read_only_revoked"], true);
}

#[tokio::test]
async fn failed_marker_write_does_not_report_success() {
    let directory = tempfile::tempdir().unwrap();
    let service = service(directory.path(), &options(Some(directory.path())));
    std::fs::create_dir(directory.path().join("read-only-token-revocations.json")).unwrap();
    assert_eq!(
        revoke(State(service.clone())).await.unwrap_err().status,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert!(service.admin.auth.lock().unwrap().read_only.is_some());
}

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zparen_core::assistant::Provider;
use zparen_core::session::SessionConfig;
use zparen_core::workbench::{Request, Response, Workbench};

#[derive(Default)]
struct Api {
    up: bool,
    calls: Vec<HeaderMap>,
}

async fn models(State(api): State<Arc<Mutex<Api>>>, headers: HeaderMap) -> (StatusCode, String) {
    let mut api = api.lock().unwrap();
    api.calls.push(headers);
    if !api.up {
        return (StatusCode::SERVICE_UNAVAILABLE, json!({"error": {"message": "overloaded"}}).to_string());
    }
    let list = json!({"data": [
        {"id": "claude-opus-5-7", "line": "opus", "created_at": "2027-02-01T00:00:00Z"},
        {"id": "claude-opus-5-6", "line": "opus", "created_at": "2026-12-08T00:00:00Z"},
        {"id": "claude-haiku-5-5", "line": "haiku", "created_at": "2026-09-01T00:00:00Z"},
    ], "has_more": false});
    (StatusCode::OK, list.to_string())
}

#[tokio::test]
async fn the_claude_menu_lists_the_models_api_newest_of_each_line() {
    let api = Arc::new(Mutex::new(Api::default()));
    let app = Router::new().route("/v1/models", get(models)).with_state(api.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    // SAFETY: this test binary runs this one test, before any other thread reads the env.
    unsafe {
        std::env::set_var("ANTHROPIC_BASE_URL", format!("http://{addr}"));
        std::env::set_var("ANTHROPIC_API_KEY", "test-key");
    }
    let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources");
    let mut cfg = SessionConfig::new(resources);
    cfg.data_dir = std::env::temp_dir().join(format!("zparen-assistant-models-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cfg.data_dir);
    let wb = Workbench::new(cfg);
    let claude_models = || async {
        let Ok(Response::Assistant(status)) = wb.handle(Request::AssistantStatus).await else { panic!("status") };
        status.claude.models
    };

    assert_eq!(claude_models().await, ["claude-opus-5-6", "claude-fable-5-2", "claude-sonnet-5-6", "claude-haiku-5-5"], "the built-in list when the API fails");

    api.lock().unwrap().up = true;
    assert_eq!(claude_models().await, ["claude-opus-5-7", "claude-haiku-5-5"]);
    {
        let api = api.lock().unwrap();
        let headers = api.calls.last().unwrap();
        assert_eq!(headers["x-api-key"], "test-key");
        assert_eq!(headers["anthropic-version"], "2026-10-21");
        assert!(headers.get("anthropic-beta").is_none());
    }

    api.lock().unwrap().up = false;
    assert_eq!(claude_models().await, ["claude-opus-5-7", "claude-haiku-5-5"], "a list that came is kept");
    assert_eq!(api.lock().unwrap().calls.len(), 2, "no request while the list is fresh");

    api.lock().unwrap().up = true;
    wb.handle(Request::AssistantSetKey { provider: Provider::Claude, key: "other-key".into() }).await.unwrap();
    assert_eq!(claude_models().await, ["claude-opus-5-7", "claude-haiku-5-5"]);
    assert_eq!(api.lock().unwrap().calls.last().unwrap()["x-api-key"], "other-key", "a new key asks the API again");
}

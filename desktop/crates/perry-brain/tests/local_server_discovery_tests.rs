use std::sync::Arc;
use std::time::Duration;

use perry_brain::error::BrainError;
use perry_brain::http::{HttpRequest, HttpResponse};
use perry_brain::router::local_server_discovery::{Fetcher, LocalModel, LocalServer, LocalServerDiscovery};
use url::Url;

fn cannot_connect() -> BrainError {
    BrainError::other("The operation couldn’t be completed. (NSURLErrorDomain error -1004.)")
}

fn ok(request: &HttpRequest, body: &str) -> (Vec<u8>, HttpResponse) {
    (body.as_bytes().to_vec(), HttpResponse::new(request.url.clone(), 200, Vec::new()))
}

fn fetcher_for_host(body: &'static str, host: &'static str) -> Fetcher {
    Arc::new(move |request| {
        let result = if request.url.host_str() == Some(host) { Ok(ok(&request, body)) } else { Err(cannot_connect()) };
        Box::pin(async move { result })
    })
}

fn failing() -> Fetcher {
    Arc::new(|_| Box::pin(async { Err(cannot_connect()) }))
}

fn discovery(fetch: Fetcher) -> LocalServerDiscovery {
    LocalServerDiscovery::new(Duration::from_millis(300), Some(fetch))
}

fn names(models: &[LocalModel], server: LocalServer) -> Vec<String> {
    models.iter().filter(|model| model.server == server).map(|model| model.name.clone()).collect()
}

#[tokio::test]
async fn test_ollama_discovery() {
    let discovery = discovery(fetcher_for_host(
        r#"{"models":[{"name":"llama3.2-vision:latest","details":{"families":["mllama"]}},{"name":"qwen3:latest","details":{"families":["qwen3"]}}]}"#,
        "127.0.0.1",
    ));
    let models = discovery.discover().await;
    let ollama: Vec<&LocalModel> = models.iter().filter(|model| model.server == LocalServer::Ollama).collect();
    assert_eq!(ollama.len(), 2);
    assert_eq!(names(&models, LocalServer::Ollama), ["llama3.2-vision:latest", "qwen3:latest"]);
    assert_eq!(
        ollama.first().map(|model| model.id()),
        Some(perry_brain::model_types::ProviderId::new("local.ollama.llama3.2-vision:latest"))
    );
}

#[tokio::test]
async fn test_lm_studio_discovery() {
    let fetch: Fetcher = Arc::new(|request| {
        let result = match request.url.path() {
            "/v1/models" => Ok(ok(&request, r#"{"data":[{"id":"gemma3-12b"},{"id":"plain-text-model"}]}"#)),
            _ => Err(cannot_connect()),
        };
        Box::pin(async move { result })
    });
    let models = discovery(fetch).discover().await;
    assert_eq!(models.iter().filter(|model| model.server == LocalServer::LmStudio).count(), 2);
    assert_eq!(names(&models, LocalServer::LmStudio), ["gemma3-12b", "plain-text-model"]);
}

#[tokio::test]
async fn test_loaded_context_uses_runtime_configuration_instead_of_model_maximum() {
    let payloads: [(LocalServer, &str, &'static str, Option<i64>); 7] = [
        (
            LocalServer::Ollama,
            "qwen3:latest",
            r#"{"models":[{"name":"qwen3:latest","context_length":4096},{"name":"other","context_length":99999}]}"#,
            Some(4096),
        ),
        (LocalServer::Ollama, "qwen3:latest", r#"{"models":[]}"#, None),
        (LocalServer::Ollama, "qwen3:latest", r#"{"models":[{"name":"qwen3:latest","context_length":-1}]}"#, None),
        (LocalServer::Ollama, "qwen3:latest", r#"{"models":[{"name":"qwen3:latest","context_length":4096.5}]}"#, None),
        (
            LocalServer::LmStudio,
            "model",
            r#"{"models":[{"type":"llm","key":"model","max_context_length":131072,"loaded_instances":[{"id":"instance","config":{"context_length":8192}},{"id":"other-instance","config":{"context_length":4096}}]}]}"#,
            Some(4096),
        ),
        (
            LocalServer::LmStudio,
            "instance",
            r#"{"models":[{"type":"llm","key":"model","max_context_length":131072,"loaded_instances":[{"id":"instance","config":{"context_length":8192}}]}]}"#,
            Some(8192),
        ),
        (
            LocalServer::LmStudio,
            "model",
            r#"{"models":[{"type":"llm","key":"model","max_context_length":131072,"loaded_instances":[]}]}"#,
            None,
        ),
    ];
    for (server, name, body, expected) in payloads {
        let expected_path = if server == LocalServer::Ollama { "/api/ps" } else { "/api/v1/models" };
        let paths = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = paths.clone();
        let fetch: Fetcher = Arc::new(move |request| {
            seen.lock().unwrap().push(request.url.path().to_owned());
            let reply = ok(&request, body);
            Box::pin(async move { Ok(reply) })
        });
        let model = LocalModel::new(server, Url::parse("http://127.0.0.1:11434").unwrap(), name, None);
        let capacity = discovery(fetch).loaded_context_window(&model).await.unwrap();
        assert!(paths.lock().unwrap().iter().all(|path| path == expected_path), "{:?}", paths.lock().unwrap());
        assert_eq!(capacity, expected, "{name} on {}", server.raw_value());
    }
}

#[tokio::test]
async fn test_context_lookup_does_not_hide_server_or_protocol_failures() {
    let model =
        LocalModel::new(LocalServer::Ollama, Url::parse("http://127.0.0.1:11434").unwrap(), "qwen3:latest", None);
    for body in ["not JSON", "{}"] {
        assert!(
            discovery(fetcher_for_host(body, "127.0.0.1")).loaded_context_window(&model).await.is_err(),
            "Malformed metadata must report a failure"
        );
    }
    assert!(
        discovery(failing()).loaded_context_window(&model).await.is_err(),
        "Unreachable server must report a failure"
    );
}

#[tokio::test]
async fn test_both_servers_down_returns_empty() {
    assert_eq!(discovery(failing()).discover().await, Vec::new());
}

#[tokio::test]
async fn test_non2xx_returns_empty() {
    let fetch: Fetcher = Arc::new(|request| {
        let response = HttpResponse::new(request.url.clone(), 500, Vec::new());
        Box::pin(async move { Ok((Vec::new(), response)) })
    });
    assert_eq!(discovery(fetch).discover().await, Vec::new());
}

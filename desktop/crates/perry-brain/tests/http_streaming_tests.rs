mod common;

use std::time::{Duration, Instant};

use common::local_server::{LocalServer, Reply};
use futures::StreamExt;
use perry_brain::http::{HttpLineStreaming, HttpRequest, HttpResponse, ReqwestLineStreaming, SseParser, brain_http};
use perry_brain::model_types::ProviderId;
use url::Url;

#[test]
fn test_server_error_extracts_nested_message_without_dropping_plain_text() {
    let response = HttpResponse::new(Url::parse("https://fixture.invalid").unwrap(), 400, Vec::new());
    let nested = serde_json::json!({"error": {"message": "The model does not support images."}}).to_string();
    let wrapped = serde_json::json!({"error": {"message": nested}}).to_string();
    let provider = ProviderId::new("test");
    assert_eq!(
        brain_http::error(&response, wrapped.as_bytes(), &provider).message,
        "HTTP 400: The model does not support images."
    );
    assert_eq!(brain_http::error(&response, b"Model is loading", &provider).message, "HTTP 400: Model is loading");
}

#[tokio::test]
async fn test_url_session_preserves_event_separators_and_unicode() {
    let body = "data: café\r\n\r\ndata: second\n\ndata: third\r\rdata: tail";
    let server = LocalServer::start(move |_| {
        Reply::chunked(
            200,
            &[("Content-Type", "text/event-stream")],
            body.bytes().map(|byte| (0, vec![byte])).collect(),
        )
    })
    .await;
    let transport = ReqwestLineStreaming::default();
    let (_, mut lines) = transport.lines(HttpRequest::new(server.url("/events"))).await.unwrap();
    let mut received = Vec::new();
    while let Some(line) = lines.next().await {
        received.push(line.unwrap());
    }
    assert_eq!(received, ["data: café", "", "data: second", "", "data: third", "", "data: tail"]);
    let mut parser = SseParser::new();
    let mut events: Vec<String> =
        received.iter().filter_map(|line| parser.feed(line).map(|event| event.data)).collect();
    if let Some(last) = parser.finish() {
        events.push(last.data);
    }
    assert_eq!(events, ["café", "second", "third", "tail"]);
}

#[tokio::test]
async fn streams_each_line_as_the_server_sends_it() {
    let server = LocalServer::start(|_| {
        Reply::chunked(
            200,
            &[("Content-Type", "text/event-stream")],
            vec![(0, b"data: one\n\n".to_vec()), (600, b"data: two\n\n".to_vec()), (600, b"data: three\n\n".to_vec())],
        )
    })
    .await;
    let started = Instant::now();
    let (_, mut lines) = ReqwestLineStreaming::default().lines(HttpRequest::new(server.url("/slow"))).await.unwrap();
    let mut arrivals = Vec::new();
    while let Some(line) = lines.next().await {
        let line = line.unwrap();
        if !line.is_empty() {
            arrivals.push((line, started.elapsed()));
        }
    }
    let names: Vec<&str> = arrivals.iter().map(|(line, _)| line.as_str()).collect();
    assert_eq!(names, ["data: one", "data: two", "data: three"]);
    assert!(arrivals[0].1 < Duration::from_millis(500), "first line waited for later chunks: {:?}", arrivals[0].1);
    assert!(
        arrivals[1].1 >= Duration::from_millis(550) && arrivals[1].1 < Duration::from_millis(1100),
        "{:?}",
        arrivals[1].1
    );
    assert!(arrivals[2].1 >= Duration::from_millis(1150), "{:?}", arrivals[2].1);
}

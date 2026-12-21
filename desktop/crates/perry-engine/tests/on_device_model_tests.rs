//! `LocalBrainModel`: on-device requests answered by the bundled local brain.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

use futures::{FutureExt, StreamExt};
use perry_brain::error::BrainError;
use perry_brain::model_fit::ModelRung;
use perry_engine::brain::local::engine::Endpoint;
use perry_engine::brain::local::on_device::LocalBrainModel;
use perry_engine::brain::local::provider::{EndpointSource, LocalEngineProvider};
use perry_platform::on_device_model::{OnDeviceModel, OnDeviceModelError};
use url::Url;

fn model(endpoint: EndpointSource) -> LocalBrainModel {
    let provider = LocalEngineProvider::new(&ModelRung::holo31_4b_q4km(), endpoint);
    LocalBrainModel::new(Arc::new(move || Some(provider.clone())))
}

async fn replies(model: &LocalBrainModel) -> Vec<Result<String, OnDeviceModelError>> {
    model.stream_response("Be brief.", "Capital of France?").collect().await
}

fn answering(body: &'static str) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/v1/", listener.local_addr().unwrap())).unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
        }
        reader.read_exact(&mut vec![0; length]).unwrap();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    url
}

#[tokio::test]
async fn test_the_local_brain_streams_growing_snapshots() {
    let base_url = answering(concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Pa\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ris\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    ));
    let model = model(Arc::new(move || {
        let endpoint = Endpoint { base_url: base_url.clone(), api_key: "local".into() };
        async move { Ok(endpoint) }.boxed()
    }));

    assert!(model.is_available());
    assert_eq!(replies(&model).await, [Ok("Pa".to_owned()), Ok("Paris".to_owned())]);
}

#[tokio::test]
async fn test_a_local_server_that_does_not_start_is_an_error_not_an_empty_answer() {
    let model = model(Arc::new(|| async { Err(BrainError::other("the server did not start")) }.boxed()));

    let replies = replies(&model).await;

    assert!(matches!(replies.as_slice(), [Err(error)] if error.0.contains("the server did not start")), "{replies:?}");
}

#[tokio::test]
async fn test_without_the_local_brain_nothing_is_offered() {
    let model = LocalBrainModel::new(Arc::new(|| None));

    assert!(!model.is_available());
    assert_eq!(replies(&model).await, [Err(OnDeviceModelError("The local brain isn’t installed.".into()))]);
}

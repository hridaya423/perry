#![allow(dead_code)]

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use perry_platform::audio_input::{AudioFormat, AudioFrames};
use perry_platform::audio_output::{AudioOutput, PlaybackHandle};
use perry_platform::service::ServiceResult;
use perry_platform::{SecretStore, SecretStoreError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub fn run_local<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

pub fn frames(samples: Vec<f32>, sample_rate: u32, timestamp: f64) -> AudioFrames {
    AudioFrames { samples, format: AudioFormat { sample_rate, channels: 1 }, timestamp }
}

#[derive(Debug, Default)]
pub struct TimedAudioOutput {
    pub played: Mutex<Vec<usize>>,
    pub stopped: AtomicUsize,
    pub refuse: bool,
}

struct TimedHandle {
    ends: Instant,
    stopped: bool,
    output: Arc<TimedAudioOutput>,
}

impl PlaybackHandle for TimedHandle {
    fn is_playing(&self) -> bool {
        !self.stopped && Instant::now() < self.ends
    }

    fn stop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            self.output.stopped.fetch_add(1, Ordering::SeqCst);
        }
    }
}

pub struct SharedTimedOutput(pub Arc<TimedAudioOutput>);

impl AudioOutput for SharedTimedOutput {
    fn play(&self, samples: Vec<f32>, sample_rate: u32) -> ServiceResult<Box<dyn PlaybackHandle>> {
        if self.0.refuse {
            return Err(perry_platform::service::ServiceError::Failed("the speaker is busy".into()));
        }
        self.0.played.lock().unwrap().push(samples.len());
        let length = Duration::from_secs_f64(samples.len() as f64 / f64::from(sample_rate));
        Ok(Box::new(TimedHandle { ends: Instant::now() + length, stopped: false, output: self.0.clone() }))
    }

    fn play_cue(&self, _file: &Path) -> ServiceResult<()> {
        Ok(())
    }

    fn stop_all(&self) {}
}

#[derive(Debug, Default)]
pub struct FlakySecretStore {
    values: Mutex<BTreeMap<(String, String), Vec<u8>>>,
    refuses: Mutex<(bool, bool)>,
}

impl FlakySecretStore {
    pub fn refuse(&self, saves: bool, deletes: bool) {
        *self.refuses.lock().unwrap() = (saves, deletes);
    }

    pub fn accounts_all(&self) -> Vec<String> {
        self.values.lock().unwrap().keys().map(|(_, account)| account.clone()).collect()
    }
}

impl SecretStore for FlakySecretStore {
    fn save(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), SecretStoreError> {
        if self.refuses.lock().unwrap().0 {
            return Err(SecretStoreError::new(-25308));
        }
        self.values.lock().unwrap().insert((service.into(), account.into()), secret.to_vec());
        Ok(())
    }

    fn read(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, SecretStoreError> {
        Ok(self.values.lock().unwrap().get(&(service.into(), account.into())).cloned())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretStoreError> {
        if self.refuses.lock().unwrap().1 {
            return Err(SecretStoreError::new(-25308));
        }
        self.values.lock().unwrap().remove(&(service.into(), account.into()));
        Ok(())
    }

    fn accounts(&self, service: &str) -> Result<Vec<String>, SecretStoreError> {
        Ok(self.values.lock().unwrap().keys().filter(|(owner, _)| owner == service).map(|(_, a)| a.clone()).collect())
    }
}

pub async fn serve_once(status: u16, body: Vec<u8>) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let read = socket.read(&mut buffer).await.unwrap();
            request.extend_from_slice(&buffer[..read]);
            let text = String::from_utf8_lossy(&request).to_string();
            if let Some(head_end) = text.find("\r\n\r\n") {
                let length = text[..head_end]
                    .lines()
                    .find_map(|line| {
                        line.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if request.len() >= head_end + 4 + length {
                    break;
                }
            }
            if read == 0 {
                break;
            }
        }
        let head = format!("HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&body).await.unwrap();
        socket.shutdown().await.ok();
        String::from_utf8_lossy(&request).to_string()
    });
    (origin, task)
}

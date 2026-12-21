use std::collections::VecDeque;
use std::sync::Mutex;

use tokio::sync::Notify;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealtimeVoiceAudioPacket {
    pub data: Vec<u8>,
    pub session_id: i64,
    pub utterance_generation: i64,
}

#[derive(Debug, Default)]
struct Buffer {
    packets: VecDeque<RealtimeVoiceAudioPacket>,
    overflowed: bool,
    finished: bool,
}

/// PCM packets from the capture thread to the session, keeping only the
/// newest `capacity` packets, like `AsyncStream`'s `.bufferingNewest`.
#[derive(Debug)]
pub struct RealtimeVoiceAudioIngress {
    capacity: usize,
    buffer: Mutex<Buffer>,
    ready: Notify,
}

impl RealtimeVoiceAudioIngress {
    pub fn new(capacity: usize) -> Self {
        Self { capacity: capacity.max(1), buffer: Mutex::default(), ready: Notify::new() }
    }

    pub fn yield_packet(&self, packet: RealtimeVoiceAudioPacket) {
        let mut buffer = self.buffer.lock().unwrap();
        if buffer.finished {
            return;
        }
        if buffer.packets.len() >= self.capacity {
            buffer.packets.pop_front();
            buffer.overflowed = true;
        }
        buffer.packets.push_back(packet);
        drop(buffer);
        self.ready.notify_one();
    }

    pub fn consume_overflow(&self) -> bool {
        std::mem::take(&mut self.buffer.lock().unwrap().overflowed)
    }

    pub fn finish(&self) {
        self.buffer.lock().unwrap().finished = true;
        self.ready.notify_one();
    }

    /// The next packet, or `None` once finished and drained.
    pub async fn next(&self) -> Option<RealtimeVoiceAudioPacket> {
        loop {
            let ready = self.ready.notified();
            {
                let mut buffer = self.buffer.lock().unwrap();
                if let Some(packet) = buffer.packets.pop_front() {
                    return Some(packet);
                }
                if buffer.finished {
                    return None;
                }
            }
            ready.await;
        }
    }
}

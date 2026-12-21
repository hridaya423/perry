//! `NeuralSpeechPlayer` (`App/Voice/NeuralSpeech.swift:16-122`): sentences
//! play in order through the platform's `AudioOutput`; `stop` silences at once.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use perry_platform::audio_output::{AudioOutput, PlaybackHandle};
use tokio::task::JoinHandle;

use super::neural::{NeuralAudio, NeuralVoice};

pub const SAMPLE_RATE: u32 = 24_000;
const MINIMUM_BUFFER_BYTES: usize = 4_800;
const FINISH_POLL: Duration = Duration::from_millis(10);

type Callback<T> = RefCell<Rc<dyn Fn(T)>>;

#[derive(Default)]
struct State {
    generation: u64,
    sentences: VecDeque<(String, NeuralAudio)>,
    streaming: Option<JoinHandle<()>>,
    queued_sentences: usize,
    buffers: VecDeque<Vec<f32>>,
    pending_buffers: usize,
    playing: Option<(Box<dyn PlaybackHandle>, JoinHandle<()>)>,
    previous_text: Option<String>,
}

struct Inner {
    output: Arc<dyn AudioOutput>,
    state: RefCell<State>,
    on_idle: Callback<()>,
    on_error: Callback<String>,
    on_failure: Callback<String>,
}

/// Runs on the main actor.
#[derive(Clone)]
pub struct NeuralSpeechPlayer {
    inner: Rc<Inner>,
}

impl NeuralSpeechPlayer {
    pub fn new(output: Arc<dyn AudioOutput>) -> Self {
        Self {
            inner: Rc::new(Inner {
                output,
                state: RefCell::default(),
                on_idle: RefCell::new(Rc::new(|()| {})),
                on_error: RefCell::new(Rc::new(|_| {})),
                on_failure: RefCell::new(Rc::new(|_| {})),
            }),
        }
    }

    /// Called once every queued sentence has played, never after `stop`.
    pub fn set_on_idle(&self, on_idle: impl Fn() + 'static) {
        *self.inner.on_idle.borrow_mut() = Rc::new(move |()| on_idle());
    }

    pub fn set_on_error(&self, on_error: impl Fn(String) + 'static) {
        *self.inner.on_error.borrow_mut() = Rc::new(on_error);
    }

    /// Receives a sentence the voice could not speak, to say another way.
    pub fn set_on_failure(&self, on_failure: impl Fn(String) + 'static) {
        *self.inner.on_failure.borrow_mut() = Rc::new(on_failure);
    }

    pub fn is_speaking(&self) -> bool {
        let state = self.inner.state.borrow();
        state.queued_sentences > 0 || state.pending_buffers > 0
    }

    pub fn enqueue(&self, text: &str, voice: &dyn NeuralVoice) {
        let audio = {
            let state = self.inner.state.borrow();
            voice.audio(text, state.previous_text.as_deref())
        };
        let mut state = self.inner.state.borrow_mut();
        state.previous_text = Some(text.to_owned());
        state.queued_sentences += 1;
        state.sentences.push_back((text.to_owned(), audio));
        if state.streaming.is_none() {
            let generation = state.generation;
            drop(state);
            let task = tokio::task::spawn_local(stream_sentences(Rc::downgrade(&self.inner), generation));
            self.inner.state.borrow_mut().streaming = Some(task);
        }
    }

    pub fn stop(&self) {
        let mut state = self.inner.state.borrow_mut();
        state.generation += 1;
        if let Some(task) = state.streaming.take() {
            task.abort();
        }
        state.sentences.clear();
        state.buffers.clear();
        state.queued_sentences = 0;
        state.pending_buffers = 0;
        state.previous_text = None;
        if let Some((mut handle, waiter)) = state.playing.take() {
            handle.stop();
            waiter.abort();
        }
    }
}

async fn stream_sentences(weak: std::rc::Weak<Inner>, generation: u64) {
    loop {
        let next = {
            let Some(inner) = weak.upgrade() else { return };
            let mut state = inner.state.borrow_mut();
            if state.generation != generation {
                return;
            }
            match state.sentences.pop_front() {
                Some(next) => next,
                None => {
                    state.streaming = None;
                    return;
                }
            }
        };
        let (text, mut audio) = next;
        let mut carry: Vec<u8> = Vec::new();
        let mut failed = false;
        while let Some(chunk) = audio.recv().await {
            let Some(inner) = weak.upgrade() else { return };
            if inner.state.borrow().generation != generation {
                return;
            }
            match chunk {
                Ok(chunk) => {
                    carry.extend_from_slice(&chunk);
                    let usable = carry.len() - carry.len() % 2;
                    if usable >= MINIMUM_BUFFER_BYTES {
                        let rest = carry.split_off(usable);
                        schedule(&inner, std::mem::replace(&mut carry, rest), generation);
                    }
                }
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        let Some(inner) = weak.upgrade() else { return };
        if inner.state.borrow().generation != generation {
            return;
        }
        if failed {
            let on_failure = inner.on_failure.borrow().clone();
            on_failure(text);
        } else if carry.len() >= 2 {
            let usable = carry.len() - carry.len() % 2;
            carry.truncate(usable);
            schedule(&inner, carry, generation);
        }
        if inner.state.borrow().generation != generation {
            return;
        }
        inner.state.borrow_mut().queued_sentences -= 1;
        settle_if_idle(&inner);
    }
}

fn samples(pcm: &[u8]) -> Vec<f32> {
    pcm.as_chunks::<2>().0.iter().map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32_768.0).collect()
}

fn schedule(inner: &Rc<Inner>, pcm: Vec<u8>, generation: u64) {
    let buffer = samples(&pcm);
    if buffer.is_empty() {
        return;
    }
    {
        let mut state = inner.state.borrow_mut();
        state.pending_buffers += 1;
        state.buffers.push_back(buffer);
    }
    play_next(inner, generation);
}

fn play_next(inner: &Rc<Inner>, generation: u64) {
    let buffer = {
        let mut state = inner.state.borrow_mut();
        if state.playing.is_some() || state.generation != generation {
            return;
        }
        match state.buffers.pop_front() {
            Some(buffer) => buffer,
            None => return,
        }
    };
    let duration = Duration::from_secs_f64(buffer.len() as f64 / f64::from(SAMPLE_RATE));
    match inner.output.play(buffer, SAMPLE_RATE) {
        Ok(handle) => {
            let weak = Rc::downgrade(inner);
            let waiter = tokio::task::spawn_local(async move {
                tokio::time::sleep(duration).await;
                loop {
                    let Some(inner) = weak.upgrade() else { return };
                    let finished = {
                        let state = inner.state.borrow();
                        state.generation != generation
                            || state.playing.as_ref().is_none_or(|(handle, _)| !handle.is_playing())
                    };
                    if finished {
                        buffer_played(&inner, generation);
                        return;
                    }
                    drop(inner);
                    tokio::time::sleep(FINISH_POLL).await;
                }
            });
            inner.state.borrow_mut().playing = Some((handle, waiter));
        }
        Err(error) => {
            inner.state.borrow_mut().pending_buffers -= 1;
            let on_error = inner.on_error.borrow().clone();
            on_error(error.to_string());
            settle_if_idle(inner);
        }
    }
}

fn buffer_played(inner: &Rc<Inner>, generation: u64) {
    {
        let mut state = inner.state.borrow_mut();
        if state.generation != generation {
            return;
        }
        state.playing = None;
        state.pending_buffers -= 1;
    }
    play_next(inner, generation);
    settle_if_idle(inner);
}

fn settle_if_idle(inner: &Rc<Inner>) {
    {
        let mut state = inner.state.borrow_mut();
        if state.queued_sentences > 0 || state.pending_buffers > 0 {
            return;
        }
        state.previous_text = None;
    }
    let on_idle = inner.on_idle.borrow().clone();
    on_idle(());
}

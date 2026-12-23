//! `perry-speech`: streaming speech recognition with sherpa-onnx, in its own process.
//!
//! Started by `perry_platform::speech_to_text::SpeechHelper` with `--models <dir>`. It connects
//! back over the helper link, loads the model on the first stream, and exits when the link
//! closes.

use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};

use perry_platform::helper_link::{connect_to_parent, read_frame, write_frame};
use perry_platform::speech_to_text::helper::{
    AUDIO, CANCEL, END, EVENT, HelperEvent, HelperWord, START, StartRequest, decode_audio, hotword_lines, phrase_heard,
};
use sherpa_onnx::{
    OnlineModelConfig, OnlineRecognizer, OnlineRecognizerConfig, OnlineStream, OnlineTransducerModelConfig,
};

/// The encoder looks ahead one chunk; without trailing silence the last words are never decoded.
const TAIL_PADDING_MS: usize = 800;

/// One step of 16-bit audio. The C API offers no dither, and on all-zero input the features
/// collapse to a constant the transducer reads as "And", once per chunk.
const DITHER: f32 = 1.0 / 32_768.0;

struct Stream {
    stream: OnlineStream,
    phrase: Option<String>,
    shown: String,
    offset: f64,
    samples: u64,
    rate: u32,
    noise: u32,
}

impl Stream {
    fn accept(&mut self, mut samples: Vec<f32>) {
        for sample in &mut samples {
            self.noise ^= self.noise << 13;
            self.noise ^= self.noise >> 17;
            self.noise ^= self.noise << 5;
            *sample += DITHER * (self.noise as f32 / u32::MAX as f32 * 2.0 - 1.0);
        }
        self.stream.accept_waveform(i32::try_from(self.rate).unwrap_or(16_000), &samples);
    }
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let mut models = None;
    while let Some(argument) = arguments.next() {
        if argument == "--models" {
            models = arguments.next().map(PathBuf::from);
        }
    }
    let Some(models) = models else {
        eprintln!("usage: perry-speech --models <dir>");
        std::process::exit(2);
    };
    let link = match connect_to_parent() {
        Ok(link) => link,
        Err(error) => {
            eprintln!("perry-speech: {error}");
            std::process::exit(3);
        }
    };
    serve(link, &models);
}

fn send(writer: &mut TcpStream, event: &HelperEvent) -> bool {
    serde_json::to_vec(event).is_ok_and(|payload| write_frame(writer, EVENT, &payload).is_ok())
}

fn serve(link: TcpStream, models: &Path) {
    let Ok(mut writer) = link.try_clone() else { return };
    let mut reader = BufReader::new(link);
    let mut recognizer: Option<OnlineRecognizer> = None;
    let mut streams: HashMap<u32, Stream> = HashMap::new();
    while let Ok(Some((kind, payload))) = read_frame(&mut reader) {
        match kind {
            START => {
                let Ok(request) = serde_json::from_slice::<StartRequest>(&payload) else { continue };
                if recognizer.is_none() {
                    recognizer = load(models);
                }
                let Some(engine) = recognizer.as_ref() else {
                    send(
                        &mut writer,
                        &HelperEvent::Failed {
                            stream: request.stream,
                            message: "The speech recognition model could not be loaded.".into(),
                        },
                    );
                    continue;
                };
                let hotwords = hotword_lines(&request.hotwords);
                let stream = if hotwords.is_empty() {
                    engine.create_stream()
                } else {
                    engine.create_stream_with_hotwords(&hotwords)
                };
                streams.insert(
                    request.stream,
                    Stream {
                        stream,
                        phrase: request.phrase,
                        shown: String::new(),
                        offset: 0.0,
                        samples: 0,
                        rate: 16_000,
                        noise: 0x9E37_79B9,
                    },
                );
            }
            AUDIO => {
                let (Some((id, rate, samples)), Some(engine)) = (decode_audio(&payload), recognizer.as_ref()) else {
                    continue;
                };
                let Some(state) = streams.get_mut(&id) else { continue };
                state.rate = rate;
                state.samples += samples.len() as u64;
                state.accept(samples);
                if !advance(engine, id, state, &mut writer, false) {
                    return;
                }
            }
            END | CANCEL => {
                let Some(id) = payload.get(0..4).and_then(|bytes| bytes.try_into().ok()).map(u32::from_le_bytes) else {
                    continue;
                };
                let Some(mut state) = streams.remove(&id) else { continue };
                if kind == END
                    && let Some(engine) = recognizer.as_ref()
                {
                    state.accept(vec![0.0f32; state.rate as usize * TAIL_PADDING_MS / 1000]);
                    state.stream.input_finished();
                    if !advance(engine, id, &mut state, &mut writer, true) {
                        return;
                    }
                }
                if !send(&mut writer, &HelperEvent::Done { stream: id }) {
                    return;
                }
            }
            _ => {}
        }
    }
    let _ = writer.flush();
}

fn load(models: &Path) -> Option<OnlineRecognizer> {
    let path = |name: &str| Some(models.join(name).to_string_lossy().into_owned());
    let vocabulary = models.join("bpe.vocab");
    if !vocabulary.is_file() {
        let model = std::fs::read(models.join("bpe.model")).ok()?;
        std::fs::write(&vocabulary, bpe_vocabulary(&model)?).ok()?;
    }
    let config = OnlineRecognizerConfig {
        model_config: OnlineModelConfig {
            transducer: OnlineTransducerModelConfig {
                encoder: path("encoder.int8.onnx"),
                decoder: path("decoder.int8.onnx"),
                joiner: path("joiner.int8.onnx"),
            },
            tokens: path("tokens.txt"),
            num_threads: 1,
            modeling_unit: Some("bpe".into()),
            bpe_vocab: path("bpe.vocab"),
            ..Default::default()
        },
        decoding_method: Some("modified_beam_search".into()),
        max_active_paths: 4,
        enable_endpoint: true,
        rule1_min_trailing_silence: 2.4,
        rule2_min_trailing_silence: 0.8,
        rule3_min_utterance_length: 20.0,
        hotwords_score: 1.5,
        ..Default::default()
    };
    OnlineRecognizer::create(&config)
}

fn advance(engine: &OnlineRecognizer, id: u32, state: &mut Stream, writer: &mut TcpStream, last: bool) -> bool {
    while engine.is_ready(&state.stream) {
        engine.decode(&state.stream);
    }
    let result = engine.get_result(&state.stream);
    let text = result.as_ref().map(|result| result.text.trim().to_owned()).unwrap_or_default();
    if let Some(phrase) = &state.phrase {
        if phrase_heard(&text, phrase) {
            let timestamp = state.samples as f64 / f64::from(state.rate.max(1));
            if !send(writer, &HelperEvent::Hit { stream: id, phrase: phrase.clone(), timestamp }) {
                return false;
            }
            engine.reset(&state.stream);
            state.offset = timestamp;
        } else if engine.is_endpoint(&state.stream) {
            engine.reset(&state.stream);
            state.offset = state.samples as f64 / f64::from(state.rate.max(1));
        }
        return true;
    }
    let endpoint = last || engine.is_endpoint(&state.stream);
    if endpoint {
        if !text.is_empty() {
            let words = result
                .map(|result| words(&result.tokens, result.timestamps.as_deref(), state.offset))
                .unwrap_or_default();
            if !send(writer, &HelperEvent::Final { stream: id, text: text.clone(), words }) {
                return false;
            }
        }
        if !last {
            engine.reset(&state.stream);
        }
        state.offset = state.samples as f64 / f64::from(state.rate.max(1));
        state.shown.clear();
    } else if text != state.shown {
        state.shown = text.clone();
        let words =
            result.map(|result| words(&result.tokens, result.timestamps.as_deref(), state.offset)).unwrap_or_default();
        if !send(writer, &HelperEvent::Partial { stream: id, text, words }) {
            return false;
        }
    }
    true
}

fn words(tokens: &[String], timestamps: Option<&[f32]>, offset: f64) -> Vec<HelperWord> {
    let mut words: Vec<HelperWord> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let time = offset + timestamps.and_then(|times| times.get(index)).map_or(0.0, |time| f64::from(*time));
        match token.strip_prefix('▁').or_else(|| token.strip_prefix(' ')) {
            Some(start) => {
                if let Some(previous) = words.last_mut() {
                    previous.duration = (time - previous.start).max(0.0);
                }
                words.push(HelperWord { text: start.to_owned(), start: time, duration: 0.0 });
            }
            None => match words.last_mut() {
                Some(word) => word.text.push_str(token),
                None => words.push(HelperWord { text: token.clone(), start: time, duration: 0.0 }),
            },
        }
        if let Some(word) = words.last_mut() {
            word.duration = word.duration.max(time - word.start + 0.04);
        }
    }
    words.retain(|word| !word.text.is_empty());
    words
}

fn varint(bytes: &[u8], position: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*position)?;
        *position += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// SentencePiece's `bpe.model` (a `ModelProto`) as the `piece<TAB>score` lines sherpa-onnx
/// reads for hotwords.
fn bpe_vocabulary(model: &[u8]) -> Option<String> {
    let mut lines = String::new();
    let mut position = 0;
    while position < model.len() {
        let key = varint(model, &mut position)?;
        let (field, wire) = (key >> 3, key & 7);
        match wire {
            0 => {
                varint(model, &mut position)?;
            }
            1 => position += 8,
            5 => position += 4,
            2 => {
                let length = usize::try_from(varint(model, &mut position)?).ok()?;
                let body = model.get(position..position + length)?;
                position += length;
                if field == 1 {
                    let (piece, score) = sentence_piece(body)?;
                    lines.push_str(&format!("{piece}\t{score}\n"));
                }
            }
            _ => return None,
        }
    }
    Some(lines)
}

fn sentence_piece(body: &[u8]) -> Option<(String, f32)> {
    let (mut piece, mut score) = (String::new(), 0.0f32);
    let mut position = 0;
    while position < body.len() {
        let key = varint(body, &mut position)?;
        match (key >> 3, key & 7) {
            (1, 2) => {
                let length = usize::try_from(varint(body, &mut position)?).ok()?;
                piece = String::from_utf8_lossy(body.get(position..position + length)?).into_owned();
                position += length;
            }
            (2, 5) => {
                score = f32::from_le_bytes(body.get(position..position + 4)?.try_into().ok()?);
                position += 4;
            }
            (_, 0) => {
                varint(body, &mut position)?;
            }
            (_, 5) => position += 4,
            (_, 1) => position += 8,
            (_, 2) => {
                let length = usize::try_from(varint(body, &mut position)?).ok()?;
                position += length;
            }
            _ => return None,
        }
    }
    Some((piece, score))
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn spaced_and_marked_tokens_each_start_a_word_and_pieces_join_the_word_before() {
        let tokens: Vec<String> = [" WHAT", " IS", " TH", "IS", "▁NOW"].map(str::to_owned).into();
        let heard: Vec<(String, f64)> = words(&tokens, Some(&[0.25, 0.5, 0.75, 0.875, 1.25]), 1.0)
            .into_iter()
            .map(|word| (word.text, word.start))
            .collect();
        assert_eq!(heard, [("WHAT".into(), 1.25), ("IS".into(), 1.5), ("THIS".into(), 1.75), ("NOW".into(), 2.25)]);
    }
}

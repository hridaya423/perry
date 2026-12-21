//! On-device models: where they live, what they are, and a resumable download that checks
//! every file against a SHA-256 pin before it is used.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use futures::StreamExt;
use sha2::{Digest, Sha256};

use crate::service::{ServiceError, ServiceResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    /// The path inside the model's folder.
    pub path: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelPin {
    /// The model's folder under [`models_root`].
    pub id: &'static str,
    pub name: &'static str,
    pub license: &'static str,
    pub files: &'static [ModelFile],
}

impl ModelPin {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    pub fn directory(&self, root: &Path) -> PathBuf {
        root.join(self.id)
    }

    pub fn file(&self, root: &Path, path: &str) -> PathBuf {
        let mut full = self.directory(root);
        full.extend(path.split('/'));
        full
    }
}

/// The streaming English recognizer, offered during setup with cloud realtime voice as the
/// alternative: zipformer transducer trained on LibriSpeech, int8, Apache-2.0.
pub const STREAMING_ENGLISH: ModelPin = ModelPin {
    id: "sherpa-onnx-streaming-zipformer-en-2023-06-26",
    name: "Streaming English speech recognition",
    license: "Apache-2.0",
    files: &[
        ModelFile {
            path: "encoder.int8.onnx",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26/resolve/672fbf1b30579d6585301139bb363f42a0ad4a24/encoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx",
            size: 71_083_163,
            sha256: "563fde436d16cf7607cf408cd6b30909819d03162652ef389c2450ced3f45ac1",
        },
        ModelFile {
            path: "decoder.int8.onnx",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26/resolve/672fbf1b30579d6585301139bb363f42a0ad4a24/decoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx",
            size: 1_307_236,
            sha256: "98da299f471e38bb4e1a8df579b8cc9122d6039576a77e357b3c60f17dd83b02",
        },
        ModelFile {
            path: "joiner.int8.onnx",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26/resolve/672fbf1b30579d6585301139bb363f42a0ad4a24/joiner-epoch-99-avg-1-chunk-16-left-128.int8.onnx",
            size: 259_335,
            sha256: "d944208d660d67c8d72cd2acaeac971fa5ceb8c80e76c1968148846fedd6e297",
        },
        ModelFile {
            path: "tokens.txt",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26/resolve/672fbf1b30579d6585301139bb363f42a0ad4a24/tokens.txt",
            size: 5_048,
            sha256: "49e3c2646595fd907228b3c6787069658f67b17377c60aeb8619c4551b2316fb",
        },
        ModelFile {
            path: "bpe.model",
            url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26/resolve/672fbf1b30579d6585301139bb363f42a0ad4a24/bpe.model",
            size: 244_865,
            sha256: "c53433de083c4a6ad12d034550ef22de68cec62c4f58932a7b6b8b2f1e743fa5",
        },
    ],
};

/// Person, place and organization tagging: dslim/distilbert-NER (CoNLL-2003), int8, Apache-2.0.
pub const NAMED_ENTITIES: ModelPin = ModelPin {
    id: "distilbert-NER-int8",
    name: "Name detection",
    license: "Apache-2.0",
    files: &[
        ModelFile {
            path: "model.onnx",
            url: "https://huggingface.co/onnx-community/distilbert-NER-ONNX/resolve/3a19fe9404a4469d91aa3d551558a97f68872f67/onnx/model_int8.onnx",
            size: 65_772_734,
            sha256: "9419a876387ff2bbe5f21ab7429c7bef93eac86c50353390d4d8fca6e4a210d8",
        },
        ModelFile {
            path: "vocab.txt",
            url: "https://huggingface.co/onnx-community/distilbert-NER-ONNX/resolve/3a19fe9404a4469d91aa3d551558a97f68872f67/vocab.txt",
            size: 213_450,
            sha256: "eeaa9875b23b04b4c54ef759d03db9d1ba1554838f8fb26c5d96fa551df93d02",
        },
    ],
};

/// Sentence embeddings: sentence-transformers/all-MiniLM-L6-v2, int8, Apache-2.0.
pub const SENTENCE_EMBEDDINGS: ModelPin = ModelPin {
    id: "all-MiniLM-L6-v2-int8",
    name: "Memory search",
    license: "Apache-2.0",
    files: &[
        ModelFile {
            path: "model.onnx",
            url: "https://huggingface.co/Xenova/all-MiniLM-L6-v2/resolve/751bff37182d3f1213fa05d7196b954e230abad9/onnx/model_int8.onnx",
            size: 22_972_370,
            sha256: "afdb6f1a0e45b715d0bb9b11772f032c399babd23bfc31fed1c170afc848bdb1",
        },
        ModelFile {
            path: "vocab.txt",
            url: "https://huggingface.co/Xenova/all-MiniLM-L6-v2/resolve/751bff37182d3f1213fa05d7196b954e230abad9/vocab.txt",
            size: 231_508,
            sha256: "07eced375cec144d27c900241f3e339478dec958f92fddbc551f295c992038a3",
        },
    ],
};

/// The default folder for models: `%LOCALAPPDATA%\Perry\Models` on Windows,
/// `$XDG_DATA_HOME/Perry/Models` (or `~/.local/share/Perry/Models`) elsewhere.
/// `PERRY_MODELS_DIR` overrides it.
pub fn models_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PERRY_MODELS_DIR") {
        return Some(PathBuf::from(dir));
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share")))
    };
    base.map(|base| base.join("Perry").join("Models"))
}

const MARKER: &str = ".verified";

fn marker_text(pin: &ModelPin) -> String {
    pin.files.iter().map(|file| format!("{} {} {}\n", file.sha256, file.size, file.path)).collect()
}

/// True when every file was downloaded and verified against this exact pin.
pub fn is_installed(pin: &ModelPin, root: &Path) -> bool {
    is_installed_in(pin, &pin.directory(root))
}

/// As [`is_installed`], for a model kept in `directory` itself.
pub fn is_installed_in(pin: &ModelPin, directory: &Path) -> bool {
    std::fs::read_to_string(directory.join(MARKER)).is_ok_and(|text| text == marker_text(pin))
        && pin.files.iter().all(|file| std::fs::metadata(in_directory(directory, file.path)).is_ok_and(|meta| meta.len() == file.size))
}

fn in_directory(directory: &Path, path: &str) -> PathBuf {
    let mut full = directory.to_path_buf();
    full.extend(path.split('/'));
    full
}

/// The SHA-256 of a file, as lowercase hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn failed(message: impl std::fmt::Display) -> ServiceError {
    ServiceError::Failed(message.to_string())
}

/// Checks one finished download against its size and SHA-256 pin.
pub fn verify(file: &ModelFile, path: &Path) -> ServiceResult<()> {
    let size = std::fs::metadata(path).map_err(failed)?.len();
    if size != file.size {
        return Err(failed(format!("{} is {size} bytes, expected {}", file.path, file.size)));
    }
    if sha256_file(path).map_err(failed)? != file.sha256 {
        return Err(failed(format!("{} failed its checksum", file.path)));
    }
    Ok(())
}

/// Downloads every file of `pin` into its folder under `root`, resuming partial files, then
/// verifies each one and writes the marker. `progress` gets bytes done and the total.
pub async fn install(pin: &ModelPin, root: &Path, progress: &(dyn Fn(u64, u64) + Send + Sync)) -> ServiceResult<PathBuf> {
    install_into(pin, &pin.directory(root), progress).await
}

/// As [`install`], into `directory` itself.
pub async fn install_into(
    pin: &ModelPin,
    directory: &Path,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> ServiceResult<PathBuf> {
    let directory = directory.to_path_buf();
    std::fs::create_dir_all(&directory).map_err(failed)?;
    let client = reqwest::Client::builder()
        .user_agent("Perry")
        .build()
        .map_err(failed)?;
    let total = pin.size();
    let mut done = 0;
    for file in pin.files {
        let target = in_directory(&directory, file.path);
        if verify(file, &target).is_ok() {
            done += file.size;
            progress(done, total);
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        let partial = target.with_extension(format!(
            "{}part",
            target.extension().map(|extension| format!("{}.", extension.to_string_lossy())).unwrap_or_default()
        ));
        download(&client, file, &partial, done, total, progress).await?;
        if let Err(error) = verify(file, &partial) {
            let _ = std::fs::remove_file(&partial);
            return Err(error);
        }
        std::fs::rename(&partial, &target).map_err(failed)?;
        done += file.size;
    }
    let marker = directory.join(MARKER);
    std::fs::write(&marker, marker_text(pin)).map_err(failed)?;
    Ok(directory)
}

async fn download(
    client: &reqwest::Client,
    file: &ModelFile,
    partial: &Path,
    done: u64,
    total: u64,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> ServiceResult<()> {
    let mut have = std::fs::metadata(partial).map(|meta| meta.len()).unwrap_or(0);
    if have >= file.size {
        std::fs::remove_file(partial).map_err(failed)?;
        have = 0;
    }
    let mut request = client.get(file.url);
    if have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let response = request.send().await.map_err(failed)?;
    let status = response.status();
    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT;
    if !status.is_success() {
        return Err(failed(format!("{} could not be downloaded: HTTP {}", file.path, status.as_u16())));
    }
    let mut output = std::fs::OpenOptions::new()
        .create(true)
        .append(resumed)
        .write(true)
        .truncate(!resumed)
        .open(partial)
        .map_err(failed)?;
    let mut written = if resumed { have } else { 0 };
    let mut body = response.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(failed)?;
        written += chunk.len() as u64;
        if written > file.size {
            drop(output);
            let _ = std::fs::remove_file(partial);
            return Err(failed(format!("{} is larger than its pin", file.path)));
        }
        output.write_all(&chunk).map_err(failed)?;
        progress(done + written, total);
    }
    output.flush().map_err(failed)
}

/// Removes a model's folder.
pub fn uninstall(pin: &ModelPin, root: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(pin.directory(root)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

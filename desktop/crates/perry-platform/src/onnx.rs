//! ONNX Runtime for the in-process models, and the BERT WordPiece tokenizer they share.
//!
//! The runtime is the `onnxruntime` shared library the speech helpers ship with (sherpa-onnx
//! 2.0.1 bundles ONNX Runtime 1.28.2), loaded once per process, so Perry carries one runtime.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::service::{ServiceError, ServiceResult};

#[cfg(windows)]
const LIBRARY: &str = "onnxruntime.dll";
#[cfg(target_os = "macos")]
const LIBRARY: &str = "libonnxruntime.dylib";
#[cfg(all(unix, not(target_os = "macos")))]
const LIBRARY: &str = "libonnxruntime.so";

/// Where the runtime is looked for: `PERRY_ONNXRUNTIME`, then Perry's host folder, then next to the executable, then
/// the folder above it (Cargo puts test executables in `deps/`).
pub fn library_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("PERRY_ONNXRUNTIME") {
        candidates.push(PathBuf::from(path));
    }
    candidates.push(crate::host_directory().join(LIBRARY));
    if let Ok(executable) = std::env::current_exe() {
        for directory in executable.ancestors().skip(1).take(2) {
            candidates.push(directory.join(LIBRARY));
        }
    }
    candidates
}

static RUNTIME: OnceLock<Result<PathBuf, String>> = OnceLock::new();

/// Loads the runtime once. Later calls return the first answer.
pub fn runtime() -> ServiceResult<&'static Path> {
    RUNTIME
        .get_or_init(|| {
            let Some(path) = library_candidates().into_iter().find(|path| path.is_file()) else {
                return Err(format!("{LIBRARY} was not found next to Perry"));
            };
            match ort::init_from(&path) {
                Ok(builder) => {
                    let _ = builder.with_name("perry").commit();
                    Ok(path)
                }
                Err(error) => Err(error.to_string()),
            }
        })
        .as_deref()
        .map_err(|message| ServiceError::NotAvailable(message.clone()))
}

/// Opens a model with one inference thread, so a model never takes more than one core.
pub fn session(model: &Path) -> ServiceResult<ort::session::Session> {
    runtime()?;
    let failed = |error: &dyn std::fmt::Display| ServiceError::Failed(error.to_string());
    let builder = ort::session::Session::builder().map_err(|error| failed(&error))?;
    let mut builder = builder.with_intra_threads(1).map_err(|error| failed(&error))?;
    builder.commit_from_file(model).map_err(|error| failed(&error))
}

/// One WordPiece token and the bytes of the original text it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub id: i64,
    pub range: Range<usize>,
}

/// BERT's tokenizer: basic splitting on spaces, punctuation and CJK characters, then greedy
/// longest-match WordPiece with `##` continuations.
#[derive(Debug, Clone)]
pub struct WordPiece {
    vocabulary: HashMap<String, i64>,
    lowercase: bool,
    pub unknown: i64,
    pub classify: i64,
    pub separator: i64,
}

impl WordPiece {
    pub fn load(vocabulary: &Path, lowercase: bool) -> ServiceResult<Self> {
        let text = std::fs::read_to_string(vocabulary).map_err(|error| ServiceError::Failed(error.to_string()))?;
        Ok(Self::from_vocabulary(&text, lowercase))
    }

    pub fn from_vocabulary(text: &str, lowercase: bool) -> Self {
        let vocabulary: HashMap<String, i64> =
            text.lines().enumerate().map(|(index, token)| (token.to_owned(), index as i64)).collect();
        let id = |token: &str| vocabulary.get(token).copied().unwrap_or(0);
        Self { unknown: id("[UNK]"), classify: id("[CLS]"), separator: id("[SEP]"), vocabulary, lowercase }
    }

    fn normalized(&self, word: &str) -> String {
        if !self.lowercase {
            return word.to_owned();
        }
        word.to_lowercase().chars().filter_map(strip_accent).collect()
    }

    /// Tokens without `[CLS]` and `[SEP]`.
    pub fn encode(&self, text: &str) -> Vec<Piece> {
        let mut pieces = Vec::new();
        for word in basic_words(text) {
            let normalized = self.normalized(&text[word.clone()]);
            if normalized.chars().count() > 100 {
                pieces.push(Piece { id: self.unknown, range: word });
                continue;
            }
            let mut start = 0;
            let mut word_pieces = Vec::new();
            while start < normalized.len() {
                let mut end = normalized.len();
                let mut found = None;
                while end > start {
                    let candidate = if start == 0 {
                        normalized[start..end].to_owned()
                    } else {
                        format!("##{}", &normalized[start..end])
                    };
                    if let Some(id) = self.vocabulary.get(&candidate) {
                        found = Some(*id);
                        break;
                    }
                    end = normalized[..end].char_indices().next_back().map_or(start, |(index, _)| index);
                }
                match found {
                    Some(id) => {
                        word_pieces.push((id, start..end));
                        start = end;
                    }
                    None => {
                        word_pieces.clear();
                        break;
                    }
                }
            }
            if word_pieces.is_empty() {
                pieces.push(Piece { id: self.unknown, range: word });
            } else if self.lowercase {
                pieces.extend(word_pieces.into_iter().map(|(id, _)| Piece { id, range: word.clone() }));
            } else {
                pieces.extend(
                    word_pieces
                        .into_iter()
                        .map(|(id, range)| Piece { id, range: word.start + range.start..word.start + range.end }),
                );
            }
        }
        pieces
    }
}

fn strip_accent(c: char) -> Option<char> {
    const COMBINING: std::ops::RangeInclusive<char> = '\u{300}'..='\u{36f}';
    if COMBINING.contains(&c) {
        return None;
    }
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => 'u',
        'ý' | 'ÿ' => 'y',
        'ś' | 'š' => 's',
        'ź' | 'ż' | 'ž' => 'z',
        'ł' => 'l',
        'ř' => 'r',
        other => other,
    })
}

fn is_cjk(c: char) -> bool {
    matches!(u32::from(c), 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x20000..=0x2A6DF | 0xF900..=0xFAFF | 0x2F800..=0x2FA1F)
}

fn is_punctuation(c: char) -> bool {
    c.is_ascii_punctuation() || (!c.is_alphanumeric() && !c.is_whitespace() && !c.is_control())
}

/// Byte ranges of BERT's basic tokens.
pub fn basic_words(text: &str) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut start: Option<usize> = None;
    for (index, c) in text.char_indices() {
        if c.is_whitespace() || c.is_control() {
            if let Some(begin) = start.take() {
                words.push(begin..index);
            }
        } else if is_punctuation(c) || is_cjk(c) {
            if let Some(begin) = start.take() {
                words.push(begin..index);
            }
            words.push(index..index + c.len_utf8());
        } else {
            start.get_or_insert(index);
        }
    }
    if let Some(begin) = start {
        words.push(begin..text.len());
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOCABULARY: &str = "[PAD]\n[UNK]\n[CLS]\n[SEP]\nhello\n,\nJo\n##hn\nO\n'\nBrien\nwor\n##ld\n";

    #[test]
    fn word_pieces_keep_their_bytes_in_the_original_text() {
        let tokenizer = WordPiece::from_vocabulary(VOCABULARY, false);
        let text = "hello, John O'Brien world zz";
        let pieces = tokenizer.encode(text);
        let shown: Vec<(&str, i64)> = pieces.iter().map(|piece| (&text[piece.range.clone()], piece.id)).collect();
        assert_eq!(
            shown,
            vec![("hello", 4), (",", 5), ("Jo", 6), ("hn", 7), ("O", 8), ("'", 9), ("Brien", 10), ("wor", 11), ("ld", 12), ("zz", 1)]
        );
        assert_eq!((tokenizer.classify, tokenizer.separator, tokenizer.unknown), (2, 3, 1));
    }

    #[test]
    fn an_uncased_tokenizer_lowercases_and_strips_accents() {
        let tokenizer = WordPiece::from_vocabulary(VOCABULARY, true);
        assert_eq!(tokenizer.encode("HÉLLO").iter().map(|piece| piece.id).collect::<Vec<_>>(), vec![4]);
        assert_eq!(tokenizer.encode("John").iter().map(|piece| piece.id).collect::<Vec<_>>(), vec![1]);
    }
}

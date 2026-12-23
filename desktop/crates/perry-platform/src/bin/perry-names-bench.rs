//! `perry-names-bench --models <root> --set <file>`: name recall of the bundled lists, the
//! named-entity model and both together, on sentences whose person names are in `{braces}`.
//! Titles (Mr, Dr, Captain, ...) inside braces are not counted; a tagged word outside braces
//! counts as a false alarm.

use std::ops::Range;
use std::path::PathBuf;

use perry_platform::names::{CombinedNameDetector, ListedNameDetector, NerNameDetector, PersonNameDetector};

const TITLES: [&str; 11] = ["mr", "mrs", "ms", "miss", "dr", "lady", "captain", "inspector", "aunt", "uncle", "sir"];

struct Sentence {
    text: String,
    names: Vec<Range<usize>>,
    others: Vec<Range<usize>>,
}

fn parse(line: &str) -> Sentence {
    let mut text = String::new();
    let mut inside = Vec::new();
    let mut braced = false;
    for c in line.chars() {
        match c {
            '{' => braced = true,
            '}' => braced = false,
            _ => {
                inside.extend(std::iter::repeat_n(braced, c.len_utf8()));
                text.push(c);
            }
        }
    }
    let (mut names, mut others) = (Vec::new(), Vec::new());
    let mut start = None;
    for (index, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        match (start, c.is_alphabetic()) {
            (None, true) => start = Some(index),
            (Some(begin), false) => {
                let word = &text[begin..index];
                if inside[begin] {
                    if !TITLES.contains(&word.to_lowercase().as_str()) {
                        names.push(begin..index);
                    }
                } else {
                    others.push(begin..index);
                }
                start = None;
            }
            _ => {}
        }
    }
    Sentence { text, names, others }
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn score(label: &str, detector: &dyn PersonNameDetector, set: &[Sentence]) {
    let (mut found, mut total, mut false_alarms, mut missed) = (0, 0, 0, Vec::new());
    for sentence in set {
        let tagged = detector.personal_name_words(&sentence.text);
        for name in &sentence.names {
            total += 1;
            if tagged.iter().any(|range| overlaps(range, name)) {
                found += 1;
            } else {
                missed.push(sentence.text[name.clone()].to_owned());
            }
        }
        false_alarms += sentence.others.iter().filter(|word| tagged.iter().any(|range| overlaps(range, word))).count();
    }
    println!(
        "{label}: recall {found}/{total} = {:.1}%, false alarms {false_alarms}\n  missed: {}",
        found as f64 / total.max(1) as f64 * 100.0,
        missed.join(", ")
    );
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (mut models, mut set) = (None, None);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--models" => models = arguments.next().map(PathBuf::from),
            "--set" => set = arguments.next().map(PathBuf::from),
            _ => {}
        }
    }
    let (Some(models), Some(set)) = (models, set) else {
        eprintln!("usage: perry-names-bench --models <root> --set <file>");
        std::process::exit(2);
    };
    let text = std::fs::read_to_string(set).expect("set file");
    let sentences: Vec<Sentence> =
        text.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')).map(parse).collect();
    score("bundled lists", &ListedNameDetector, &sentences);
    let started = std::time::Instant::now();
    let model = NerNameDetector::load(&models).expect("the name model under --models");
    println!("model loaded in {} ms", started.elapsed().as_millis());
    let started = std::time::Instant::now();
    score("named-entity model", &model, &sentences);
    println!("model pass over {} sentences: {} ms", sentences.len(), started.elapsed().as_millis());
    score("model and lists", &CombinedNameDetector { model }, &sentences);
}

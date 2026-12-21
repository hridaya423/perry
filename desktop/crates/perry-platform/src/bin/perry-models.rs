//! `perry-models [--root <dir>] list | install <id>...`: the on-device models Perry offers,
//! downloaded with their SHA-256 pins into the models folder.

use std::path::PathBuf;

use perry_platform::models::{self, ModelPin};

const PINS: [ModelPin; 3] = [models::STREAMING_ENGLISH, models::NAMED_ENTITIES, models::SENTENCE_EMBEDDINGS];

fn main() {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut root = models::models_root();
    if let Some(index) = arguments.iter().position(|argument| argument == "--root") {
        root = arguments.get(index + 1).map(PathBuf::from);
        arguments.drain(index..(index + 2).min(arguments.len()));
    }
    let Some(root) = root else {
        eprintln!("no models folder: pass --root");
        std::process::exit(2);
    };
    match arguments.first().map(String::as_str) {
        Some("list") => {
            for pin in PINS {
                let state = if models::is_installed(&pin, &root) { "installed" } else { "not installed" };
                println!("{}\t{} MB\t{}\t{}\t{state}", pin.id, pin.size() / 1_000_000, pin.license, pin.name);
            }
        }
        Some("install") => {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
            for id in &arguments[1..] {
                let Some(pin) = PINS.iter().find(|pin| pin.id == id) else {
                    eprintln!("unknown model {id}");
                    std::process::exit(2);
                };
                let report = |done: u64, total: u64| {
                    if done == total || done % (8 << 20) < 65_536 {
                        eprintln!("{id}: {} / {} MB", done >> 20, total >> 20);
                    }
                };
                match runtime.block_on(models::install(pin, &root, &report)) {
                    Ok(directory) => println!("{id}: verified in {}", directory.display()),
                    Err(error) => {
                        eprintln!("{id}: {error}");
                        std::process::exit(1);
                    }
                }
            }
        }
        _ => {
            eprintln!("usage: perry-models [--root <dir>] list | install <id>...");
            std::process::exit(2);
        }
    }
}

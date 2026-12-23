//! `perry-pdf-text <pdfium folder> <file.pdf>`: prints the PDF's text as `PdfiumText` expects.
//! Runs as its own process so a file that crashes pdfium ends only this helper. Writes
//! `pdf_text::READY` to stderr once pdfium is loaded. With no file it only loads pdfium, as
//! `PdfiumText::warm_up` asks.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use pdfium_render::prelude::Pdfium;
use perry_platform::pdf_text::{READY, join_pages};

fn load(library_dir: &Path) -> Result<Pdfium, String> {
    let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(library_dir))
        .map_err(|error| format!("pdfium did not load: {error}"))?;
    let pdfium = Pdfium::new(bindings);
    eprintln!("{READY}");
    Ok(pdfium)
}

fn run(library_dir: &Path, pdf: &Path) -> Result<String, String> {
    let pdfium = load(library_dir)?;
    let document = pdfium.load_pdf_from_file(pdf, None).map_err(|error| format!("cannot open: {error}"))?;
    let pages = document
        .pages()
        .iter()
        .map(|page| page.text().map(|text| text.all()).unwrap_or_default())
        .collect::<Vec<_>>();
    Ok(join_pages(pages))
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (library_dir, pdf) = match arguments.as_slice() {
        [library_dir] => {
            return match load(Path::new(library_dir)) {
                Ok(_) => ExitCode::SUCCESS,
                Err(message) => {
                    eprintln!("perry-pdf-text: {message}");
                    ExitCode::from(2)
                }
            };
        }
        [library_dir, pdf] => (library_dir, pdf),
        _ => {
            eprintln!("usage: perry-pdf-text <pdfium folder> [<file.pdf>]");
            return ExitCode::from(64);
        }
    };
    match run(Path::new(library_dir), Path::new(pdf)) {
        Ok(text) => {
            let mut stdout = std::io::stdout().lock();
            if stdout.write_all(text.as_bytes()).and_then(|()| stdout.flush()).is_err() {
                return ExitCode::from(74);
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("perry-pdf-text: {message}");
            ExitCode::from(2)
        }
    }
}

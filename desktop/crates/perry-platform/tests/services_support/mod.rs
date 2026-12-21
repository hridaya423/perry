#![allow(dead_code)]

use std::path::{Path, PathBuf};

use perry_platform::pdf_text::{PdfText, PdfiumText};
use perry_platform::service::ServiceError;

/// A PDF with one page per entry; an empty entry is a page with no text.
pub fn pdf(pages: &[&str]) -> Vec<u8> {
    let page_count = pages.len();
    let mut objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {page_count} >>",
            (0..page_count).map(|index| format!("{} 0 R", 4 + index * 2)).collect::<Vec<_>>().join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    for (index, text) in pages.iter().enumerate() {
        let content = if text.is_empty() { String::new() } else { format!("BT /F1 18 Tf 20 100 Td ({text}) Tj ET") };
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 144] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>",
            5 + index * 2
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()));
    }
    let mut data = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(data.len());
        data.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
    }
    let xref = data.len();
    data.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        data.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    data.extend_from_slice(
        format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes(),
    );
    data
}

/// Files that must not crash the app: truncated, garbage, empty, a page tree that contains
/// itself, and object counts far larger than the file.
pub fn hostile_pdfs() -> Vec<(&'static str, Vec<u8>)> {
    let good = pdf(&["Hello Perry"]);
    let looping = String::from_utf8(pdf(&["Loop"])).unwrap().replace("/Kids [4 0 R]", "/Kids [2 0 R 4 0 R]");
    let huge = String::from_utf8(pdf(&["Huge"])).unwrap().replace("/Count 1", "/Count 2147483647");
    vec![
        ("empty", Vec::new()),
        ("garbage", (0..4096u32).map(|index| (index.wrapping_mul(2_654_435_761) >> 13) as u8).collect()),
        ("truncated", good[..good.len() / 2].to_vec()),
        ("header only", b"%PDF-1.7\n".to_vec()),
        ("looping page tree", looping.into_bytes()),
        ("huge page count", huge.into_bytes()),
        ("bad xref", String::from_utf8(good.clone()).unwrap().replace("startxref\n", "startxref\n99999999").into_bytes()),
    ]
}

pub fn pdfium_dir() -> PathBuf {
    PathBuf::from(std::env::var("PERRY_PDFIUM_DIR").expect("PERRY_PDFIUM_DIR names the folder with the pdfium library"))
}

pub fn pdf_reader() -> PdfiumText {
    PdfiumText::new(Path::new(env!("CARGO_BIN_EXE_perry-pdf-text")), &pdfium_dir())
}

pub fn check_pdf_text() {
    let directory = tempfile::tempdir().unwrap();
    let reader = pdf_reader();
    let warming = std::time::Instant::now();
    reader.warm_up().unwrap();
    println!("pdf reader warm-up took {:?}", warming.elapsed());
    let document = directory.path().join("document.pdf");
    std::fs::write(&document, pdf(&["Hello Perry", "", "Third page"])).unwrap();
    assert_eq!(reader.text(&document).unwrap(), "[Page 1]\nHello Perry\n\n[Page 3]\nThird page");
    for (name, bytes) in hostile_pdfs() {
        let path = directory.path().join(format!("{name}.pdf"));
        std::fs::write(&path, bytes).unwrap();
        match reader.text(&path) {
            Ok(text) => assert!(text.len() < 10_000, "{name}: {text}"),
            Err(error) => assert!(matches!(error, ServiceError::Failed(_)), "{name}: {error:?}"),
        }
    }
    let missing = reader.text(&directory.path().join("missing.pdf"));
    assert!(matches!(missing, Err(ServiceError::Failed(_))));
}

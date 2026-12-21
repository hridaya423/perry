use std::path::PathBuf;

#[test]
fn home_divergences_cite_swift_lines() {
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for (citation, note) in perry_engine::home::DIVERGENCES {
        let (path, lines) = citation.rsplit_once(':').expect("path:line");
        assert!(path.starts_with("App/") && path.ends_with(".swift"), "{citation}");
        let bounds: Vec<usize> = lines.split('-').map(|part| part.parse().expect(citation)).collect();
        assert!(!note.is_empty());
        let source =
            std::fs::read_to_string(repository.join(path)).unwrap_or_else(|_| panic!("{citation} does not exist"));
        assert!(bounds.iter().all(|line| *line <= source.lines().count()), "{citation} is past the end of the file");
    }
}

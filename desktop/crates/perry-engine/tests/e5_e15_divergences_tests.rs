fn assert_cited(divergences: &[(&str, &str)]) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for (citation, note) in divergences {
        let (path, line) = citation.rsplit_once(':').unwrap();
        let line: usize = line.parse().unwrap();
        assert!(path.starts_with("App/") && path.ends_with(".swift"), "{citation}");
        assert!(line > 0 && !note.is_empty(), "{citation}");
        let text = std::fs::read_to_string(root.join(path)).unwrap_or_else(|_| panic!("{citation} does not exist"));
        assert!(text.lines().count() >= line, "{citation} is past the end of the file");
    }
}

#[test]
fn every_divergence_cites_a_swift_line() {
    for divergences in [
        perry_engine::background::DIVERGENCES,
        perry_engine::guide::DIVERGENCES,
        perry_engine::routines::DIVERGENCES,
        perry_engine::onboarding::DIVERGENCES,
        perry_engine::permissions::DIVERGENCES,
        perry_engine::maintenance::DIVERGENCES,
        perry_engine::app::DIVERGENCES,
    ] {
        assert_cited(divergences);
    }
}

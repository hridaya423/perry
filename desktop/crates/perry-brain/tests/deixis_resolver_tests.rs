use std::collections::HashMap;

use perry_brain::geometry::{CgPoint, CgRect, CgVector};
use perry_brain::talk::deixis_resolver::{DeixisBinding, DeixisResolver, ObservedElement, SpokenWord, TraceSample};

fn element(id: &str, role: &str, label: &str, frame: CgRect) -> ObservedElement {
    ObservedElement::new(id, role, label, frame, 42)
}

fn button(id: &str, label: &str, frame: CgRect) -> ObservedElement {
    element(id, "AXButton", label, frame)
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> CgRect {
    CgRect::new(x, y, width, height)
}

fn sample(t: f64, x: f64, y: f64) -> TraceSample {
    TraceSample::new(t, CgPoint::new(x, y), Some(42), false)
}

fn word(text: &str, start: f64, duration: f64) -> SpokenWord {
    SpokenWord::new(text, start, duration)
}

fn resolve(words: &[SpokenWord], trace: &[TraceSample], elements: &[ObservedElement]) -> Vec<DeixisBinding> {
    DeixisResolver::resolve(words, trace, elements, &HashMap::new())
}

fn element_id(binding: &DeixisBinding) -> Option<&str> {
    binding.element.as_ref().map(|element| element.id.as_str())
}

#[test]
fn test_single_this() {
    let export = button("export", "Export", rect(100.0, 100.0, 80.0, 30.0));
    let bindings = resolve(&[word("this", 1.0, 0.2)], &[sample(0.0, 10.0, 10.0), sample(1.0, 140.0, 115.0)], &[export]);
    assert_eq!(bindings.len(), 1);
    assert_eq!(element_id(&bindings[0]), Some("export"));
    assert_eq!(bindings[0].point, CgPoint::new(140.0, 115.0));
    assert_eq!(bindings[0].window_id, Some(42));
    assert!(!bindings[0].is_window_level);
}

#[test]
fn test_move_this_here_binds_two_elements() {
    let source = button("source", "Source", rect(0.0, 0.0, 50.0, 50.0));
    let target = button("target", "Target", rect(300.0, 300.0, 50.0, 50.0));
    let trace = [sample(0.0, 25.0, 25.0), sample(1.0, 25.0, 25.0), sample(2.0, 325.0, 325.0)];
    let words = [word("move", 0.8, 0.2), word("this", 1.0, 0.2), word("over", 1.4, 0.2), word("here", 2.0, 0.2)];
    let bindings = resolve(&words, &trace, &[source, target]);
    assert_eq!(bindings.len(), 2);
    assert_eq!(element_id(&bindings[0]), Some("source"));
    assert_eq!(element_id(&bindings[1]), Some("target"));
}

#[test]
fn test_still_pointer_on_element_binds_element() {
    let trace = [sample(0.0, 100.0, 100.0), sample(1.0, 102.0, 101.0)];
    let bindings = resolve(&[word("this", 1.0, 0.2)], &trace, &[button("a", "Export", rect(90.0, 90.0, 40.0, 40.0))]);
    assert_eq!(bindings.len(), 1);
    assert!(!bindings[0].is_window_level);
    assert_eq!(element_id(&bindings[0]), Some("a"));
    assert_eq!(bindings[0].point, CgPoint::new(100.0, 100.0));
    assert_eq!(bindings[0].window_id, Some(42));
}

#[test]
fn test_still_pointer_off_element_is_window_level() {
    let trace = [sample(0.0, 200.0, 200.0), sample(1.0, 202.0, 201.0)];
    let bindings = resolve(&[word("this", 1.0, 0.2)], &trace, &[button("a", "Export", rect(90.0, 90.0, 40.0, 40.0))]);
    assert_eq!(bindings.len(), 1);
    assert!(bindings[0].is_window_level);
    assert!(bindings[0].element.is_none());
    assert_eq!(bindings[0].point, CgPoint::new(200.0, 200.0));
    assert_eq!(bindings[0].window_id, Some(42));
}

#[test]
fn test_empty_trace_is_window_level_with_zero_point() {
    let bindings = resolve(&[word("that", 0.0, 0.1)], &[], &[]);
    assert_eq!(bindings.len(), 1);
    assert!(bindings[0].is_window_level);
    assert_eq!(bindings[0].point, CgPoint::ZERO);
    assert!(bindings[0].window_id.is_none());
}

#[test]
fn test_over_perry_samples_ignored() {
    let real = button("real", "Real", rect(0.0, 0.0, 50.0, 50.0));
    let overlay = button("overlay", "Overlay", rect(200.0, 200.0, 50.0, 50.0));
    let trace = [
        sample(0.0, 25.0, 25.0),
        TraceSample::new(1.0, CgPoint::new(225.0, 225.0), Some(42), true),
        sample(1.1, 25.0, 25.0),
        sample(2.0, 300.0, 300.0),
    ];
    let bindings = resolve(&[word("this", 1.05, 0.1)], &trace, &[real, overlay]);
    assert_eq!(element_id(&bindings[0]), Some("real"));
}

#[test]
fn test_window_offsets_re_resolve_stale_elements() {
    let stale = button("stale", "Export", rect(100.0, 100.0, 50.0, 50.0));
    let trace = [sample(0.0, 10.0, 10.0), sample(1.0, 175.0, 165.0)];
    let offsets = HashMap::from([(42, CgVector::new(50.0, 40.0))]);
    let bindings = DeixisResolver::resolve(&[word("this", 1.0, 0.2)], &trace, &[stale], &offsets);
    assert_eq!(element_id(&bindings[0]), Some("stale"));
    assert_eq!(bindings[0].point, CgPoint::new(175.0, 165.0));
}

#[test]
fn test_english_demonstratives() {
    for word in ["this", "That.", "HERE", "those", "it,"] {
        assert!(DeixisResolver::is_demonstrative(word), "{word}");
    }
    assert!(!DeixisResolver::is_demonstrative("button"));
}

#[test]
fn test_spanish_demonstratives() {
    for word in ["esto", "esa", "aquí", "allí"] {
        assert!(DeixisResolver::is_demonstrative(word), "{word}");
    }
}

#[test]
fn test_french_demonstratives() {
    for word in ["ceci", "cela", "ici", "cette"] {
        assert!(DeixisResolver::is_demonstrative(word), "{word}");
    }
}

#[test]
fn test_german_demonstratives() {
    for word in ["das", "dieser", "hier", "dort"] {
        assert!(DeixisResolver::is_demonstrative(word), "{word}");
    }
}

#[test]
fn test_hindi_demonstratives() {
    for word in ["yahan", "vahan", "यह", "यहां", "वो"] {
        assert!(DeixisResolver::is_demonstrative(word), "{word}");
    }
}

#[test]
fn test_japanese_prefix_demonstratives() {
    assert!(DeixisResolver::is_demonstrative("これ"));
    assert!(DeixisResolver::is_demonstrative("これは"));
    assert!(DeixisResolver::is_demonstrative("あそこ"));
    assert!(!DeixisResolver::is_demonstrative("ボタン"));
}

#[test]
fn test_chinese_prefix_demonstratives() {
    assert!(DeixisResolver::is_demonstrative("这"));
    assert!(DeixisResolver::is_demonstrative("这个按钮"));
    assert!(DeixisResolver::is_demonstrative("那里"));
    assert!(!DeixisResolver::is_demonstrative("按钮"));
}

#[test]
fn test_pointer200ms_before_word_still_binds() {
    let export = button("export", "Export", rect(100.0, 100.0, 80.0, 30.0));
    let bindings = resolve(&[word("this", 1.0, 0.2)], &[sample(0.0, 10.0, 10.0), sample(0.8, 140.0, 115.0)], &[export]);
    assert_eq!(element_id(&bindings[0]), Some("export"));
    assert_eq!(bindings[0].point, CgPoint::new(140.0, 115.0));
}

#[test]
fn test_pointer400ms_before_falls_back_to_latest_before() {
    let export = button("export", "Export", rect(100.0, 100.0, 80.0, 30.0));
    let bindings = resolve(&[word("this", 1.0, 0.1)], &[sample(0.0, 10.0, 10.0), sample(0.6, 140.0, 115.0)], &[export]);
    assert_eq!(element_id(&bindings[0]), Some("export"));
}

#[test]
fn test_smallest_nested_element_wins() {
    let outer = button("outer", "Export", rect(0.0, 0.0, 400.0, 400.0));
    let inner = button("inner", "Export", rect(100.0, 100.0, 50.0, 50.0));
    let bindings =
        resolve(&[word("this", 1.0, 0.2)], &[sample(0.0, 10.0, 10.0), sample(1.0, 125.0, 125.0)], &[outer, inner]);
    assert_eq!(element_id(&bindings[0]), Some("inner"));
}

#[test]
fn test_context_lines_exact_strings() {
    let export = element("export", "AXButton", "Export", rect(100.0, 100.0, 80.0, 30.0));
    let trace = [sample(0.0, 512.0, 300.0), sample(1.0, 140.0, 115.0), sample(2.0, 512.0, 300.0)];
    let words = [word("this", 1.0, 0.2), word("here", 2.0, 0.2)];
    let lines = DeixisResolver::context_lines(&resolve(&words, &trace, std::slice::from_ref(&export)));
    assert_eq!(
        lines,
        ["(1) \"this\" → AXButton \"Export\" in window 42", "(2) \"here\" → point (512, 300) in window 42"]
    );

    let still = DeixisResolver::context_lines(&resolve(&[word("this", 0.0, 0.1)], &[sample(0.0, 1.0, 1.0)], &[export]));
    assert_eq!(still, ["(1) \"this\" → the whole window 42"]);

    let screen = DeixisResolver::context_lines(&resolve(&[word("this", 0.0, 0.1)], &[], &[]));
    assert_eq!(screen, ["(1) \"this\" → the whole screen"]);
}

use perry_brain::http::SseParser;

#[test]
fn test_single_line_data() {
    let mut parser = SseParser::new();
    assert!(parser.feed("data: hello").is_none());
    let event = parser.feed("");
    assert_eq!(event.as_ref().map(|event| event.data.as_str()), Some("hello"));
    assert!(event.unwrap().event.is_none());
}

#[test]
fn test_multi_line_data_joined_with_newline() {
    let mut parser = SseParser::new();
    parser.feed("data: first");
    parser.feed("data: second");
    assert_eq!(parser.feed("").map(|event| event.data), Some("first\nsecond".to_owned()));
}

#[test]
fn test_event_name() {
    let mut parser = SseParser::new();
    parser.feed("event: message_stop");
    parser.feed("data: {}");
    let event = parser.feed("");
    assert_eq!(event.and_then(|event| event.event), Some("message_stop".to_owned()));
}

#[test]
fn test_comments_ignored() {
    let mut parser = SseParser::new();
    parser.feed(": ping");
    parser.feed("data: x");
    assert_eq!(parser.feed("").map(|event| event.data), Some("x".to_owned()));
}

#[test]
fn test_blank_line_with_no_data_yields_nothing() {
    let mut parser = SseParser::new();
    assert!(parser.feed("").is_none());
    assert!(parser.feed("").is_none());
}

#[test]
fn test_eof_flush() {
    let mut parser = SseParser::new();
    parser.feed("data: tail");
    assert_eq!(parser.finish().map(|event| event.data), Some("tail".to_owned()));
    assert!(parser.finish().is_none());
}

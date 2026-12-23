use perry_brain::talk::speech_text::SpeechTextStream;

#[test]
fn test_code_fence_spanning_streamed_chunks_is_silent() {
    let mut stream = SpeechTextStream::new();
    assert_eq!(stream.next("Here is the fix.", false), "Here is the fix.");
    assert_eq!(stream.next("```swift", false), "");
    assert_eq!(stream.next("let total = items.count", false), "");
    assert_eq!(stream.next("```", false), "");
    assert_eq!(stream.next("Run it again.", false), "Run it again.");
}

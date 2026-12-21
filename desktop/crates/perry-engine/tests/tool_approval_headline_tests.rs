use perry_brain::json_value::JsonValue;
use perry_brain::model_types::ToolCall;
use perry_engine::agent::approval::ToolApprovalPresenter;

#[test]
fn test_headlines_name_the_action_in_plain_words() {
    let headline = |name: &str, target: Option<&str>| {
        ToolApprovalPresenter::headline(&ToolCall::new("1", name, JsonValue::empty_object()), target)
    };
    assert_eq!(headline("app.launch", Some("Calculator")), "Open Calculator?");
    assert_eq!(headline("files.trash", Some("/Users/me/report.txt")), "Move report.txt to the Trash?");
    assert_eq!(headline("files.trash", Some("C:\\Users\\me\\report.txt")), "Move report.txt to the Trash?");
    assert_eq!(headline("ui.click", None), "Click here?");
    assert_eq!(headline("browser.js", None), "Run a script on this page?");
    assert_eq!(headline("browser.connect", None), "Let Perry use your browser?");
    assert_eq!(headline("browser.connect", Some("Google Chrome")), "Let Perry use Google Chrome?");
    assert_eq!(headline("mcp.github.create_issue", None), "Use github’s create_issue?");
}

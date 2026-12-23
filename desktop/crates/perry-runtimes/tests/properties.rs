use std::path::Path;

use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::task_id::TaskId;
use perry_runtimes::cli_runtime::CliRuntime;
use perry_runtimes::codex_runtime::CodexRuntime;
use perry_runtimes::execution_approval_grant::{ExecutionApprovalGrant, GrantScope};
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, IntegrationCommand, Operation, Postcondition,
    is_safe_trash_entry_name, require_relative_path,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::runtime_status::RuntimeAuthenticationStatus;
use perry_runtimes::swift_text::{double_description, parse_swift_int};
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionEffect, WorkspaceFileExecutionReceipt};
use perry_runtimes::workspace_path::{PathStyle, contained_join, is_safe_entry_name, relative_components};
use proptest::prelude::*;
use serde_json::json;
use uuid::Uuid;

fn component() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-zA-Z0-9 ._~%#?\\[\\]{}|^`\"<>!$&'()*+,;=:@-]{1,12}",
        "\\PC{1,6}",
        Just("..".to_owned()),
        Just(".".to_owned()),
        Just("e\u{301}".to_owned()),
        Just("\u{301}x".to_owned()),
    ]
    .prop_filter("no separators or NUL", |name| !name.contains(['/', '\0']))
}

fn relative_path() -> impl Strategy<Value = String> {
    prop_oneof![
        prop::collection::vec(component(), 1..5).prop_map(|parts| parts.join("/")),
        prop::collection::vec(component(), 1..5).prop_map(|parts| parts.join("\\")),
        "\\PC{0,20}",
    ]
}

fn text() -> impl Strategy<Value = String> {
    prop_oneof!["\\PC{0,40}", "[\\x00-\\x7f]{0,40}", Just("e\u{301}\u{2028}\"\\/".to_owned())]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn file_urls_round_trip_their_path(parts in prop::collection::vec(component(), 0..5), is_directory: bool) {
        let path = format!("/{}", parts.join("/"));
        let url = FileUrl::from_path(&path, is_directory);
        let parsed = FileUrl::parse(url.absolute_string()).expect("a file URL must parse");
        prop_assert_eq!(parsed.absolute_string(), url.absolute_string());
        prop_assert_eq!(parsed.path(), url.path());
        prop_assert!(url.is_file_url());
        prop_assert!(url.absolute_string().starts_with("file:///"));
        prop_assert!(url.absolute_string().is_ascii());
        let expected = if path.len() > 1 { path.trim_end_matches('/') } else { "/" };
        prop_assert_eq!(url.path(), expected);
        prop_assert_eq!(url.absolute_string().ends_with('/'), is_directory || path == "/");
    }

    #[test]
    fn appending_a_component_adds_exactly_one_level(parts in prop::collection::vec(component(), 1..4), name in component()) {
        let base = FileUrl::from_path(&format!("/{}", parts.join("/")), true);
        let appended = base.appending(&name, false);
        prop_assert_eq!(appended.path(), format!("{}/{}", base.path(), name));
    }

    #[test]
    fn contained_join_never_leaves_the_base(path in relative_path(), windows: bool) {
        let style = if windows { PathStyle::Windows } else { PathStyle::NATIVE };
        let base = Path::new("/base/ws");
        if let Some(joined) = contained_join(base, &path, style) {
            prop_assert!(joined.starts_with(base));
            prop_assert!(joined != base);
            prop_assert!(joined.components().all(|part| part.as_os_str() != ".."));
        }
        if path.split('/').next() == Some("..") {
            prop_assert!(contained_join(base, &path, style).is_none());
        }
    }

    #[test]
    fn relative_components_are_safe_entry_names(path in relative_path(), windows: bool) {
        let style = if windows { PathStyle::Windows } else { PathStyle::Posix };
        if let Some(components) = relative_components(&path, style) {
            prop_assert!(!components.is_empty());
            for name in &components {
                prop_assert!(is_safe_entry_name(name, style), "{:?}", name);
            }
            if !(windows && path.contains('\\')) {
                prop_assert_eq!(components.join("/"), path.clone());
            }
        }
    }

    #[test]
    fn plan_paths_accept_exactly_the_slash_split_rule(path in relative_path()) {
        let accepted = require_relative_path(&path).is_ok();
        let rule = !path.trim().is_empty()
            && !path.starts_with('/')
            && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
        prop_assert_eq!(accepted, rule, "{:?}", path);
        if accepted {
            prop_assert!(relative_components(&path, PathStyle::Posix).is_some());
        }
    }

    #[test]
    fn safe_names_are_never_separators_or_dots(name in "\\PC{0,12}", windows: bool) {
        let style = if windows { PathStyle::Windows } else { PathStyle::Posix };
        if is_safe_entry_name(&name, style) {
            prop_assert!(!name.is_empty() && name != "." && name != "..");
            prop_assert!(!name.contains(['/', '\0']));
            if windows {
                prop_assert!(!name.contains(['\\', ':']) && !name.ends_with(['.', ' ']));
            }
        }
        if is_safe_trash_entry_name(&name) {
            prop_assert!(is_safe_entry_name(&name, PathStyle::Posix));
        }
    }

    #[test]
    fn plans_round_trip_through_canonical_json(
        goal in "\\PC{1,30}",
        contents in text(),
        path in prop::collection::vec("[a-z0-9 ._-]{1,8}".prop_filter("no dots", |s| s != "." && s != ".."), 1..4),
        message in text(),
        timeout in 0.001f64..600.0,
    ) {
        prop_assume!(!goal.trim().is_empty());
        let path = path.join("/");
        let workspace = FileUrl::from_path("/tmp/perry property/ws", true);
        let write = ExecutableAction::new(
            "write", "Write", ApprovalScope::Action,
            Operation::Transform { workspace, command: FileTransform::CreateUtf8File { path, contents: contents.clone() } },
            Postcondition::FileContents(contents.clone()),
        ).and_then(|action| action.with_timeout(timeout));
        let send = ExecutableAction::new(
            "send", "Send", ApprovalScope::Action,
            Operation::Integration {
                account_id: "acct".into(),
                command: IntegrationCommand::SlackSendMessage { channel_id: "C1".into(), text: message.clone() },
            },
            Postcondition::IntegrationResource { identifier: "m".into(), expected_text: message.clone() },
        );
        if message.contains('\0') || perry_core::text::trim(&message).is_empty() {
            prop_assert!(send.is_err());
        }
        let (Ok(write), Ok(send)) = (write, send) else { return Ok(()) };
        let plan = ExecutionPlan::new(
            TaskId::new("property"), goal, vec![write, send],
            [ExecutionScope::WorkspaceWrite, ExecutionScope::IntegrationWrite],
        ).unwrap();
        let encoded = plan.canonical_data();
        let decoded = ExecutionPlan::decode(&encoded).unwrap();
        prop_assert_eq!(decoded.canonical_data(), encoded);
        prop_assert_eq!(decoded.approval_digest(), plan.approval_digest());
        prop_assert_eq!(decoded.actions()[0].timeout, timeout);
        let action = ExecutableAction::decode(&serde_json::to_vec(&plan.actions()[1].to_json()).unwrap()).unwrap();
        prop_assert_eq!(&action, &plan.actions()[1]);
    }

    #[test]
    fn plan_decoding_never_panics(data in prop::collection::vec(any::<u8>(), 0..256)) {
        let _ = ExecutionPlan::decode(&data);
        let _ = ExecutableAction::decode(&data);
        let _ = WorkspaceFileExecutionReceipt::decode(&data);
        let _ = ExecutionApprovalGrant::decode(&data);
    }

    #[test]
    fn receipts_round_trip(source in "[a-z ._-]{1,10}", entry in "[a-z0-9 ._-]{1,10}", device: u64, inode: u64, bytes in 0i64..i64::MAX) {
        prop_assume!(is_safe_trash_entry_name(&entry) && source.trim() == source && !source.starts_with('.'));
        for effect in [
            WorkspaceFileExecutionEffect::CreatedFile { path: source.clone(), byte_count: bytes },
            WorkspaceFileExecutionEffect::Trashed { source: source.clone(), entry_name: entry.clone(), device, inode },
            WorkspaceFileExecutionEffect::Renamed { source: source.clone(), destination: entry.clone(), device, inode },
        ] {
            let receipt = WorkspaceFileExecutionReceipt::new(Uuid::new_v4(), ActionId::new("a"), "d".into(), effect);
            let Ok(encoded) = receipt.encode() else { continue };
            prop_assert_eq!(WorkspaceFileExecutionReceipt::decode(&encoded).unwrap(), receipt);
        }
    }

    #[test]
    fn grants_round_trip(issued in -1.0e9f64..7.0e8, validity in 0.001f64..300.0) {
        let action = ExecutableAction::new(
            "ask", "Ask", ApprovalScope::Action,
            Operation::AskUser { prompt: "p".into(), choices: vec![] }, Postcondition::Answered,
        ).unwrap();
        let plan = ExecutionPlan::new(TaskId::new("t"), "g", vec![action], []).unwrap();
        let issued_at = perry_core::Date::from_reference(issued);
        let grant = ExecutionApprovalGrant::issue(
            &plan, GrantScope::Action(ActionId::new("ask")), issued_at, Some(issued_at.adding(validity)),
        ).unwrap();
        let decoded = ExecutionApprovalGrant::decode(&grant.encode()).unwrap();
        prop_assert!(decoded.requires_reapproval, "a grant that expired before 2023 must need reapproval");
        prop_assert_eq!(decoded.to_json(), grant.to_json());
        prop_assert_eq!(decoded.encode(), grant.encode());
    }

    #[test]
    fn final_message_is_the_last_agent_message(messages in prop::collection::vec(text(), 0..5), noise in "\\PC{0,20}") {
        let messages: Vec<String> =
            messages.iter().map(|message| message.replace(['\u{85}', '\u{2028}', '\u{2029}'], " ")).collect();
        let mut lines: Vec<String> = messages.iter().map(|message| {
            json!({"msg": {"type": "item.completed", "payload": {"type": "agent_message", "text": message}}}).to_string()
        }).collect();
        lines.insert(0, noise.replace(['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'], " "));
        let expected = messages.iter().rev().find(|message| !message.is_empty()).cloned();
        prop_assert_eq!(CodexRuntime::final_message(&lines.join("\n")), expected);
    }

    #[test]
    fn login_parsers_claim_authentication_only_for_exact_answers(text in "\\PC{0,60}", exit_code in -2i32..3) {
        if CliRuntime::authentication_status_from(&text, exit_code) == RuntimeAuthenticationStatus::Authenticated {
            prop_assert_eq!(exit_code, 0);
            let value: serde_json::Value = serde_json::from_str(&text).unwrap();
            prop_assert_eq!(&value["loggedIn"], &json!(true));
        }
        if CodexRuntime::authentication_status_from(&text, exit_code) == RuntimeAuthenticationStatus::Authenticated {
            prop_assert_eq!(exit_code, 0);
            prop_assert!(text.contains("Logged in using"));
        }
    }

    #[test]
    fn swift_doubles_round_trip(value in any::<f64>().prop_filter("finite", |value| value.is_finite())) {
        let text = double_description(value);
        prop_assert_eq!(text.parse::<f64>().unwrap(), value);
        prop_assert!(text.contains(['.', 'e']), "{}", text);
    }

    #[test]
    fn swift_ints_parse_like_rust_for_signed_digits(value: i64, plus: bool) {
        let text = if plus && value >= 0 { format!("+{value}") } else { value.to_string() };
        prop_assert_eq!(parse_swift_int(&text), Some(value));
        prop_assert_eq!(parse_swift_int(&format!(" {value}")), None);
        prop_assert_eq!(parse_swift_int(&format!("{value}.0")), None);
    }
}

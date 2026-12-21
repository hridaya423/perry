mod home_support;

use std::cell::RefCell;
use std::rc::Rc;

use home_support::{TempDir, home_with, main_actor, store};
use perry_brain::perrys::suggestion_engine::SuggestionCard;
use perry_contract::event::ShellEvent;
use perry_contract::state::home::{PendingQuestion, QueuedFollowUp, Selection};
use perry_drivers::models::screen::ScreenTargetHint;
use uuid::Uuid;

fn hint(bundle: &str, pid: i32, window: Option<i64>, title: Option<&str>) -> ScreenTargetHint {
    ScreenTargetHint {
        bundle_id: Some(bundle.into()),
        process_id: Some(pid),
        window_id: window,
        window_title: title.map(str::to_owned),
    }
}

#[test]
fn target_chooser_lists_targets_and_sets_the_selected_threads_or_the_new_conversations() {
    main_actor(async {
        let root = TempDir::new();
        let home = home_with(&store(root.path()));
        let notes = hint("notepad.exe", 42, Some(7), Some("Notes - Notepad"));
        let calculator = hint("calc.exe", 43, None, None);
        let paint = hint("mspaint.exe", 44, Some(9), Some(""));
        let listed = vec![
            (notes.clone(), "Notepad".to_owned()),
            (calculator.clone(), "Calculator".to_owned()),
            (paint, "Paint".to_owned()),
        ];
        home.set_available_targets(move || listed.clone());
        assert!(home.model().slice().target_choices.is_empty(), "nothing is listed before the chooser asks");

        assert!(home.handle(&ShellEvent::TargetChooserRefresh));
        let choices = home.model().slice().target_choices;
        let rows: Vec<(&str, &str)> = choices.iter().map(|row| (row.name.as_str(), row.detail.as_str())).collect();
        assert_eq!(rows, [("Notes - Notepad", "Notepad"), ("Calculator", "Application"), ("Paint", "Paint")]);
        assert_eq!(choices[0].target.window_id, Some(7));

        assert!(home.handle(&ShellEvent::ChooseTarget { target: Some(choices[0].target.clone()) }));
        assert_eq!(home.model().state().new_conversation_target, Some(notes.clone()));

        let thread = Uuid::new_v4();
        assert!(home.handle(&ShellEvent::Select { selection: Some(Selection::Thread { id: thread }) }));
        assert!(home.handle(&ShellEvent::ChooseTarget { target: Some(choices[1].target.clone()) }));
        assert_eq!(home.model().state().conversation_targets.get(&thread), Some(&calculator));
        assert_eq!(home.model().state().new_conversation_target, Some(notes), "a thread's choice leaves the new one");

        assert!(home.handle(&ShellEvent::ChooseTarget { target: None }));
        assert_eq!(home.model().state().conversation_targets.get(&thread), None, "No window clears the thread's");
    });
}

#[test]
fn send_queued_now_moves_the_named_row_first_and_stops_the_busy_turn() {
    main_actor(async {
        let root = TempDir::new();
        let home = home_with(&store(root.path()));
        let thread = Uuid::new_v4();
        let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
        let model = home.model();
        model.set_pending_question(
            thread,
            Some(PendingQuestion { text: "running".into(), turn_index: 0, input_id: None }),
        );
        model.update(|state| {
            state.queued_follow_ups.insert(
                thread,
                vec![
                    QueuedFollowUp { id: first, text: "first".into() },
                    QueuedFollowUp { id: second, text: "second".into() },
                ],
            );
            state.paused_queues.insert(thread);
        });
        let stopped = Rc::new(RefCell::new(Vec::new()));
        let seen = stopped.clone();
        model.set_on_stop(move |id| seen.borrow_mut().push(id));

        assert!(home.handle(&ShellEvent::SendQueuedNow { thread, id: second }));
        let order: Vec<Uuid> = model.state().queued_follow_ups[&thread].iter().map(|item| item.id).collect();
        assert_eq!(order, [second, first]);
        assert!(!model.state().paused_queues.contains(&thread));
        assert_eq!(*stopped.borrow(), [thread]);
    });
}

#[test]
fn suggestion_adjust_hands_on_the_card_with_its_edited_body() {
    main_actor(async {
        let root = TempDir::new();
        let home = home_with(&store(root.path()));
        let card = SuggestionCard::new("Reply to Maya", "She asked yesterday.", None, 0.5);
        let model = home.model();
        model.update(|state| state.suggestions.push(card.clone()));
        let adjusted = Rc::new(RefCell::new(Vec::new()));
        let seen = adjusted.clone();
        model.set_on_suggestion_adjust(move |card| seen.borrow_mut().push(card));

        assert!(home.handle(&ShellEvent::SuggestionAdjust { id: card.id, body: "Tell her Friday.".into() }));
        let adjusted = adjusted.borrow();
        assert_eq!(adjusted.len(), 1);
        assert_eq!(adjusted[0].id, card.id);
        assert_eq!(adjusted[0].title, "Reply to Maya");
        assert_eq!(adjusted[0].body, "Tell her Friday.");

        assert!(home.handle(&ShellEvent::SuggestionAdjust { id: Uuid::new_v4(), body: "ignored".into() }));
    });
}

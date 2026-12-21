use std::sync::Mutex;

use crate::clipboard::Clipboard;

#[derive(Debug, Default)]
pub struct MemoryClipboard {
    state: Mutex<(Option<String>, u64)>,
}

impl Clipboard for MemoryClipboard {
    fn get_text(&self) -> Option<String> {
        self.state.lock().unwrap().0.clone()
    }

    fn set_text(&self, text: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        state.0 = Some(text.into());
        state.1 += 1;
        true
    }

    fn change_count(&self) -> u64 {
        self.state.lock().unwrap().1
    }
}

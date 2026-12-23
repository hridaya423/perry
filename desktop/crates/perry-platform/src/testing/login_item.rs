use std::sync::Mutex;

use crate::login_item::LoginItem;
use crate::service::ServiceResult;

#[derive(Debug, Default)]
pub struct MemoryLoginItem {
    pub state: Mutex<bool>,
}

impl LoginItem for MemoryLoginItem {
    fn enabled(&self) -> bool {
        *self.state.lock().unwrap()
    }

    fn set(&self, enabled: bool) -> ServiceResult<()> {
        *self.state.lock().unwrap() = enabled;
        Ok(())
    }
}

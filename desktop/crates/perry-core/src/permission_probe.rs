use perry_platform::{PermissionProbe, PermissionStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionSnapshot {
    pub accessibility: bool,
    pub screen_recording: PermissionStatus,
    pub microphone: PermissionStatus,
    pub input_monitoring: bool,
}

impl PermissionSnapshot {
    pub fn required_permissions_granted(&self) -> bool {
        self.accessibility && self.screen_recording.is_usable()
    }

    pub fn probe(probe: &dyn PermissionProbe) -> Self {
        Self {
            accessibility: probe.check_accessibility(),
            screen_recording: probe.check_screen_recording(),
            microphone: probe.check_microphone(),
            input_monitoring: probe.check_input_monitoring(),
        }
    }
}

//! `HomeHoverIntent`: when hovering the notch opens and closes the peek.

/// `HomeHoverIntent.State`. Deadlines are seconds on the caller's clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HoverState {
    Closed,
    Dwelling { deadline: f64 },
    PeekOpen,
    Tucking { deadline: f64 },
    Latched,
}

/// `HomeHoverIntent.Action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverAction {
    None,
    ShowPeek,
    HidePeek,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HomeHoverIntent {
    pub dwell: f64,
    pub tuck: f64,
    state: HoverState,
}

impl Default for HomeHoverIntent {
    fn default() -> Self {
        Self { dwell: 0.180, tuck: 0.350, state: HoverState::Closed }
    }
}

impl HomeHoverIntent {
    pub fn state(&self) -> HoverState {
        self.state
    }

    pub fn pending_deadline(&self) -> Option<f64> {
        match self.state {
            HoverState::Dwelling { deadline } | HoverState::Tucking { deadline } => Some(deadline),
            HoverState::Closed | HoverState::PeekOpen | HoverState::Latched => None,
        }
    }

    pub fn entered(&mut self, now: f64) -> HoverAction {
        match self.state {
            HoverState::Closed => self.state = HoverState::Dwelling { deadline: now + self.dwell },
            HoverState::Tucking { .. } => self.state = HoverState::PeekOpen,
            HoverState::Dwelling { .. } | HoverState::PeekOpen | HoverState::Latched => {}
        }
        HoverAction::None
    }

    pub fn exited(&mut self, now: f64) -> HoverAction {
        match self.state {
            HoverState::Dwelling { .. } | HoverState::Latched => self.state = HoverState::Closed,
            HoverState::PeekOpen => self.state = HoverState::Tucking { deadline: now + self.tuck },
            HoverState::Closed | HoverState::Tucking { .. } => {}
        }
        HoverAction::None
    }

    pub fn deadline_reached(&mut self, now: f64) -> HoverAction {
        match self.state {
            HoverState::Dwelling { deadline } if now >= deadline => {
                self.state = HoverState::PeekOpen;
                HoverAction::ShowPeek
            }
            HoverState::Tucking { deadline } if now >= deadline => {
                self.state = HoverState::Closed;
                HoverAction::HidePeek
            }
            _ => HoverAction::None,
        }
    }

    pub fn escape(&mut self) -> HoverAction {
        match self.state {
            HoverState::Dwelling { .. } | HoverState::PeekOpen => {
                self.state = HoverState::Latched;
                HoverAction::HidePeek
            }
            HoverState::Tucking { .. } => {
                self.state = HoverState::Closed;
                HoverAction::HidePeek
            }
            HoverState::Closed | HoverState::Latched => HoverAction::None,
        }
    }
}

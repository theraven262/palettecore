/// Undo and redo over snapshots of what is edited, recorded by comparing
/// the state before and after each frame
pub struct History<T> {
    undo: Vec<T>,
    redo: Vec<T>,
    /// The state before a change made while a button is held, which
    /// becomes one step to undo when it is released
    gesture: Option<T>,
    /// Files were loaded this frame, which is no edit to undo
    reset: bool,
}

impl<T: Clone + PartialEq> Default for History<T> {
    fn default() -> Self {
        History {
            undo: vec![],
            redo: vec![],
            gesture: None,
            reset: false,
        }
    }
}

impl<T: Clone + PartialEq> History<T> {
    /// Forgets every step, and takes this frame's change for no edit
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.gesture = None;
        self.reset = true;
    }

    /// Records the frame's change from `start` to `now`; while `held`,
    /// changes gather into one step
    pub fn record(&mut self, start: &T, now: &T, held: bool) {
        if self.reset {
            self.reset = false;
            self.gesture = None;
            return;
        }
        let base = self.gesture.take().unwrap_or_else(|| start.clone());
        if *now != base {
            match held {
                true => self.gesture = Some(base),
                false => {
                    self.undo.push(base);
                    self.redo.clear();
                }
            }
        }
    }

    /// The state to go back to from `current`, if any
    pub fn apply_undo(&mut self, current: T) -> Option<T> {
        let snapshot = self.undo.pop()?;
        self.redo.push(current);
        self.gesture = None;
        Some(snapshot)
    }

    /// The state undone last, if any
    pub fn apply_redo(&mut self, current: T) -> Option<T> {
        let snapshot = self.redo.pop()?;
        self.undo.push(current);
        self.gesture = None;
        Some(snapshot)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_changes_are_one_step() {
        let mut history = History::default();
        history.record(&0, &1, true);
        history.record(&1, &2, true);
        history.record(&2, &3, false);
        history.record(&3, &3, false);
        assert_eq!(history.apply_undo(3), Some(0));
        assert_eq!(history.apply_undo(0), None);
        assert_eq!(history.apply_redo(0), Some(3));
        history.clear();
        history.record(&3, &7, false);
        assert!(!history.can_undo());
    }
}

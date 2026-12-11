//! Local undo stops at the last revision received from the team.
use crate::models::song::Song;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct History {
    present: Option<Song>,
    past: VecDeque<Song>,
    future: Vec<Song>,
}

impl History {
    pub(super) fn reset(&mut self, song: &Song) {
        self.past.clear();
        self.future.clear();
        self.present = Some(song.clone());
    }

    pub(super) fn record(&mut self, song: &Song) {
        if let Some(old) = self.present.replace(song.clone()) {
            if self.past.len() == 24 {
                self.past.pop_front();
            }
            self.past.push_back(old);
        }
        self.future.clear();
    }

    pub(super) fn can_step(&self, redo: bool) -> bool {
        if redo {
            !self.future.is_empty()
        } else {
            !self.past.is_empty()
        }
    }

    pub(super) fn step(&mut self, redo: bool) -> Option<Song> {
        let next = if redo {
            self.future.pop()?
        } else {
            self.past.pop_back()?
        };
        if let Some(old) = self.present.replace(next.clone()) {
            if redo {
                self.past.push_back(old);
            } else {
                self.future.push(old);
            }
        }
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_stays_within_this_collaborative_revision() {
        let mut history = History::default();
        let mut draft = Song::empty("Demo");
        history.reset(&draft);
        draft.tempo = 118.0;
        history.record(&draft);
        assert_ne!(history.step(false).unwrap().tempo, 118.0);
        assert_eq!(history.step(true).unwrap().tempo, 118.0);
        history.reset(&draft);
        assert!(!history.can_step(false));
        assert!(!history.can_step(true));
    }
}

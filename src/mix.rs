//! A list played by two players: Soloist, which has no way to play a file on
//! this computer, and the built-in player, which takes over for each one.
//!
//! Soloist plays the list as it always does. This follows along and says
//! when the song after the current one is a file, and where Soloist carries
//! on after it. It holds no player and sends nothing.

use rand::seq::SliceRandom as _;

use crate::player::RepeatMode;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub uri: String,
    /// The row's place in its playlist, which starts Spotify there.
    pub position: Option<u32>,
    /// A file the built-in player can play.
    pub file: bool,
}

/// What follows the current row, as an index into the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    File(usize),
    Song(usize),
    End,
}

#[derive(Clone, Debug)]
pub struct Mix {
    /// What the list plays from, empty for a plain one.
    pub context: String,
    pub repeat: RepeatMode,
    rows: Vec<Row>,
    at: Option<usize>,
    /// What is left to play, each in random order, with Shuffle on. Soloist
    /// shuffles its songs itself; a file is drawn between them as often as
    /// it would come up if it shuffled the files too.
    left: Option<Left>,
}

#[derive(Clone, Debug, Default)]
struct Left {
    files: Vec<usize>,
    songs: Vec<usize>,
    /// The file drawn to follow the current song.
    drawn: bool,
}

impl Mix {
    pub fn new(context: String, rows: Vec<Row>, shuffle: bool, repeat: RepeatMode) -> Self {
        let mut mix = Self {
            context,
            repeat,
            rows,
            at: None,
            left: None,
        };
        mix.set_shuffle(shuffle);
        mix
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn current(&self) -> Option<&Row> {
        self.rows.get(self.at?)
    }

    pub fn shuffled(&self) -> bool {
        self.left.is_some()
    }

    /// Everything but the current row is to be played again, in a new order
    /// with `shuffle`.
    pub fn set_shuffle(&mut self, shuffle: bool) {
        self.left = shuffle.then(|| {
            let mut left = Left::default();
            for (index, row) in self.rows.iter().enumerate() {
                if Some(index) != self.at {
                    left.of(row.file).push(index);
                }
            }
            left.files.shuffle(&mut rand::rng());
            left.songs.shuffle(&mut rand::rng());
            left
        });
        self.draw();
    }

    /// More of the list has loaded, or it changed.
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        if rows == self.rows {
            return;
        }
        let current = self.current().map(|row| row.uri.clone());
        let grown = rows.starts_with(&self.rows);
        let known = self.rows.len();
        self.rows = rows;
        if !grown {
            let near = self.at.unwrap_or(0);
            self.at = current.and_then(|uri| {
                (0..self.rows.len())
                    .filter(|&index| self.rows[index].uri == uri)
                    .min_by_key(|index| index.abs_diff(near))
            });
            self.set_shuffle(self.shuffled());
        } else if let Some(left) = &mut self.left {
            for index in known..self.rows.len() {
                left.of(self.rows[index].file).push(index);
            }
            left.files.shuffle(&mut rand::rng());
            left.songs.shuffle(&mut rand::rng());
            self.draw();
        }
    }

    /// The row at `index` plays now.
    pub fn go(&mut self, index: usize) {
        self.at = Some(index);
        if let Some(left) = &mut self.left {
            left.files.retain(|&held| held != index);
            left.songs.retain(|&held| held != index);
            if left.files.is_empty() && left.songs.is_empty() && self.repeat == RepeatMode::Context
            {
                self.set_shuffle(true);
                return;
            }
        }
        self.draw();
    }

    fn draw(&mut self) {
        if let Some(left) = &mut self.left {
            let all = left.files.len() + left.songs.len();
            left.drawn = !left.files.is_empty() && rand::random_range(0..all) < left.files.len();
        }
    }

    pub fn next(&self) -> Step {
        let index = match &self.left {
            Some(left) if left.drawn => left.files.last().copied(),
            Some(left) => left.songs.last().copied(),
            None => self.at.and_then(|at| {
                let next = at + 1;
                if next < self.rows.len() {
                    Some(next)
                } else {
                    (self.repeat == RepeatMode::Context).then_some(0)
                }
            }),
        };
        index.map_or(Step::End, |index| self.step(index))
    }

    /// The row before, when the list plays in order.
    pub fn previous(&self) -> Option<Step> {
        let before = self.at?.checked_sub(1)?;
        (!self.shuffled()).then(|| self.step(before))
    }

    fn step(&self, index: usize) -> Step {
        if self.rows[index].file {
            Step::File(index)
        } else {
            Step::Song(index)
        }
    }

    /// Soloist moved on to `uri` by itself. Returns the file it passed over,
    /// which is to play first; it is not a file it could have played.
    pub fn observe(&mut self, uri: &str) -> Option<usize> {
        if self.current().is_some_and(|row| row.uri == uri) {
            return None;
        }
        let from = self.at.map_or(0, |at| at + 1);
        let count = self.rows.len();
        let found = (0..count)
            .map(|step| (from + step) % count)
            .find(|&index| !self.rows[index].file && self.rows[index].uri == uri)?;
        if self.at.is_some()
            && let Step::File(file) = self.next()
        {
            let passed = self.shuffled() || {
                // Only files between the two: anything else was a jump.
                (0..count)
                    .map(|step| (from + step) % count)
                    .take_while(|&index| index != found)
                    .all(|index| self.rows[index].file)
            };
            if passed {
                return Some(file);
            }
        }
        self.go(found);
        None
    }

    /// The songs for Soloist from `index` on, that one first: what is left in
    /// random order with Shuffle on, otherwise the rest of the list.
    pub fn songs_from(&self, index: usize, most: usize) -> Vec<String> {
        let rest: Vec<usize> = match &self.left {
            Some(left) => left.songs.iter().rev().copied().collect(),
            None => (index + 1..self.rows.len()).collect(),
        };
        std::iter::once(index)
            .chain(rest.into_iter().filter(|&other| other != index))
            .filter(|&index| !self.rows[index].file)
            .take(most)
            .map(|index| self.rows[index].uri.clone())
            .collect()
    }
}

impl Left {
    fn of(&mut self, file: bool) -> &mut Vec<usize> {
        if file {
            &mut self.files
        } else {
            &mut self.songs
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `F` rows are files, the others songs.
    fn rows(names: &[&str]) -> Vec<Row> {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| Row {
                uri: (*name).into(),
                position: Some(index as u32),
                file: name.starts_with('F'),
            })
            .collect()
    }

    fn mix(names: &[&str], shuffle: bool, repeat: RepeatMode) -> Mix {
        Mix::new("list".into(), rows(names), shuffle, repeat)
    }

    #[test]
    fn a_file_is_announced_after_the_song_before_it() {
        let mut mix = mix(&["a", "b", "F1", "F2", "c"], false, RepeatMode::Off);
        mix.go(0);
        assert_eq!(mix.next(), Step::Song(1));
        assert_eq!(mix.observe("b"), None);
        assert_eq!(mix.next(), Step::File(2));
        mix.go(2);
        assert_eq!(mix.next(), Step::File(3));
        assert_eq!(mix.previous(), Some(Step::Song(1)));
        mix.go(3);
        assert_eq!(mix.next(), Step::Song(4));
        assert_eq!(mix.songs_from(4, 500), ["c"]);
        mix.go(4);
        assert_eq!(mix.next(), Step::End);
        mix.repeat = RepeatMode::Context;
        assert_eq!(mix.next(), Step::Song(0));
    }

    #[test]
    fn a_file_soloist_passed_over_is_reported_but_a_jump_is_not() {
        let mut mix = mix(&["a", "F1", "b", "c", "a"], false, RepeatMode::Off);
        mix.go(0);
        assert_eq!(mix.observe("queued elsewhere"), None);
        assert_eq!(mix.current().unwrap().uri, "a");
        assert_eq!(mix.observe("b"), Some(1));
        assert_eq!(mix.observe("c"), None, "chosen, not reached");
        assert_eq!(mix.observe("a"), None);
        assert_eq!(mix.next(), Step::End, "the second copy of a song");
    }

    #[test]
    fn shuffle_plays_every_row_once() {
        for _ in 0..50 {
            let mut mix = mix(&["a", "F1", "b", "F2", "c"], true, RepeatMode::Off);
            let mut played = Vec::new();
            while let Step::File(index) | Step::Song(index) = mix.next() {
                played.push(mix.rows()[index].uri.clone());
                mix.go(index);
            }
            played.sort();
            assert_eq!(played, ["F1", "F2", "a", "b", "c"]);
        }
    }

    #[test]
    fn rows_that_load_later_join_the_list() {
        let mut straight = mix(&["a", "b"], false, RepeatMode::Off);
        straight.go(1);
        assert_eq!(straight.next(), Step::End);
        straight.set_rows(rows(&["a", "b", "F1"]));
        assert_eq!(straight.next(), Step::File(2));
        // A row removed above moves the current one up.
        straight.set_rows(rows(&["b", "F1"]));
        assert_eq!(straight.next(), Step::File(1));

        let mut shuffled = mix(&["a"], true, RepeatMode::Off);
        shuffled.go(0);
        shuffled.set_rows(rows(&["a", "F1"]));
        assert_eq!(shuffled.next(), Step::File(1));
    }
}

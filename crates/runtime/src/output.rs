use crate::GameError;
use game_interface::{
    command::{BadCommand, Command},
    records::Records,
};

/// Refused commands that are described one by one. More are only counted.
const MAX_REFUSED: usize = 8;

/// The commands of one call, understood and checked. Keeps its space between calls.
#[derive(Debug, Default)]
pub struct Commands {
    accepted: Vec<Command>,
    refused: Vec<BadCommand>,
    refused_count: usize,
}

impl Commands {
    /// Reads a list of records. A single bad command is refused, a broken list is an error.
    pub fn read(&mut self, list: &[u8]) -> Result<(), GameError> {
        self.accepted.clear();
        self.refused.clear();
        self.refused_count = 0;
        for record in Records::new(list) {
            let record = record.map_err(|broken| {
                self.accepted.clear();
                GameError::output(format!("the list of commands is broken: {broken}"))
            })?;
            match Command::read(&record) {
                Ok(command) => self.accepted.push(command),
                Err(why) => {
                    self.refused_count += 1;
                    if self.refused.len() < MAX_REFUSED {
                        self.refused.push(why);
                    }
                }
            }
        }
        Ok(())
    }
    /// All usable commands, in the order the game sent them.
    pub fn accepted(&self) -> &[Command] {
        &self.accepted
    }
    /// The first refused ones, for the author of the game.
    pub fn refused(&self) -> &[BadCommand] {
        &self.refused
    }
    /// How many were refused in total.
    pub fn refused_count(&self) -> usize {
        self.refused_count
    }
    /// The code of the last `End`, if there was one.
    pub fn ended(&self) -> Option<u32> {
        self.accepted.iter().rev().find_map(|c| if let Command::End(end) = c { Some(end.code) } else { None })
    }
}

//! Systems for which nobody has tried windows yet.

use crate::{Kind, Share};

/// Nobody has one.
#[derive(Clone)]
pub enum Handle {}

pub enum Native {}

impl Native {
    pub fn open(_: &str, _: Kind, _: Share) -> Result<Native, String> {
        Err("windows work only on Windows so far".into())
    }
    pub fn handle(&self) -> Handle {
        match *self {}
    }
    pub fn set_title(&self, _: &str) {
        match *self {}
    }
}

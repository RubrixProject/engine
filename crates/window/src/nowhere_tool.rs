//! Systems for which nobody has tried windows yet.

use std::path::PathBuf;

use crate::tool::{Ask, Dress, Pointer, Share};
use crate::{Handle, Kind};

pub enum Native {}
pub enum Owner {}

impl Native {
    pub fn open(_: Dress, _: Kind, _: Share) -> Result<Native, String> {
        Err("windows work only on Windows so far".into())
    }
    pub fn handle(&self) -> Handle {
        match *self {}
    }
    pub fn show(&self) {
        match *self {}
    }
    pub fn set_title(&self, _: &str) {
        match *self {}
    }
    pub fn set_bar(&self, _: [[u8; 3]; 3]) {
        match *self {}
    }
    pub fn set_pointer(&self, _: Pointer) {
        match *self {}
    }
    pub fn hold_mouse(&self, _: bool) {
        match *self {}
    }
    pub fn set_writing(&self, _: Option<[f64; 4]>) {
        match *self {}
    }
    pub fn copy(&self, _: &str) -> Result<(), String> {
        match *self {}
    }
    pub fn copied(&self) -> Option<String> {
        match *self {}
    }
    pub fn owner(&self) -> Owner {
        match *self {}
    }
}

pub fn alarm(title: &str, text: &str) {
    eprintln!("{title}: {text}");
}

pub fn ask(_: &Ask, owner: Owner) -> Result<Vec<PathBuf>, String> {
    match owner {}
}

//! The window of a tool, away from every monitor. In a process of its own, because a process can open only one window.

#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use window::Kind;
use window::tool::{Ask, Dress, Pointer, Tool};

#[test]
fn a_tool_that_is_away_disturbs_nobody() {
    let dress = Dress { title: "test".into(), bar: [[20; 3], [230; 3], [40; 3]], icons: Vec::new(), least: (100, 100) };
    let tool = Tool::open(dress, Kind::Away(640, 360)).unwrap();
    tool.show();
    // Orders arrive in this order, so the last one says that all others are done.
    tool.set_title("another title");
    tool.set_bar([[250; 3], [10; 3], [200; 3]]);
    tool.set_pointer(Pointer::Hand);
    tool.hold_mouse(true);
    tool.set_writing(Some([10.0, 10.0, 2.0, 20.0]));
    let mut events = Vec::new();
    let state = tool.events(Duration::from_millis(200), &mut events);
    assert_eq!((state.size, state.scale, state.focus, state.holds_mouse), ((640, 360), 1.0, false, false));
    assert_eq!(events, []);

    // What the person has copied stays as it is: this text goes nowhere.
    assert_eq!(tool.copied(), None);
    tool.copy("only for me").unwrap();
    assert_eq!(tool.copied().as_deref(), Some("only for me"));
    assert!(tool.ask(&Ask::Folder { title: "nobody sees this".into() }).unwrap().wait().is_err());
}

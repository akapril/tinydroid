//! Who takes addresses with a name of their own: on a Mac only a program that is installed as an .app with a list of such names, and that list can't change while it runs. This is a program
//! for the terminal, so it takes none, and the browser of the computer can't bring anybody back to an app.
pub fn claim(_names: &[String], _start: &[String]) -> Vec<String> { vec![] }
pub fn release(_names: &[String]) {}
pub fn listen(_data: &str) {}
pub fn come() -> Option<String> { None }
pub fn send(_data: &str, _u: &str) -> bool { false }

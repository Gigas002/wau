//! Interactive prompts: `confirm`/`select_one` (`inquire`-based widgets) plus
//! a plain [`Prompter::read_line`] for `search`'s paru-style free-text selection
//! prompt (`1 2 3`, `1-3`, ...) — that one isn't a discrete-choice widget, so
//! there's nothing for `inquire` to render. `init`'s per-group source picker
//! is the other `select_one` user; profile/global config setup stays fully
//! non-interactive — hand-write the TOML. No "open in browser" key binding
//! on `select_one` — `inquire` has no custom-keybinding hook for it, and
//! it's a convenience, not core behaviour.
//!
//! The commands ask through the [`Prompter`] port: [`Terminal`] in the binary, a scripted
//! fake in the tests (`crate::testing`).

use std::io::Write as _;

use inquire::{Confirm, Select, error::InquireResult};

#[cfg(test)]
mod tests;

/// What the commands ask the person at the terminal.
pub trait Prompter {
    /// Yes or no; Enter answers `default`.
    fn confirm(&mut self, message: &str, default: bool) -> InquireResult<bool>;
    /// One of `labels`, by its index.
    fn select(&mut self, message: &str, labels: &[String]) -> InquireResult<usize>;
    /// One line typed after `prompt`, trimmed.
    fn read_line(&mut self, prompt: &str) -> std::io::Result<String>;
}

/// The real prompts: `inquire`'s widgets, and stdin for a free line.
pub struct Terminal;

impl Prompter for Terminal {
    fn confirm(&mut self, message: &str, default: bool) -> InquireResult<bool> {
        Confirm::new(message).with_default(default).prompt()
    }

    fn select(&mut self, message: &str, labels: &[String]) -> InquireResult<usize> {
        Ok(Select::new(message, labels.to_vec()).raw_prompt()?.index)
    }

    fn read_line(&mut self, prompt: &str) -> std::io::Result<String> {
        print!("{prompt}");
        std::io::stdout().flush()?;
        let mut input = String::new();
        std::io::stdin().read_line(&mut input)?;
        Ok(input.trim().to_owned())
    }
}

/// A labelled option carrying an arbitrary value, for [`select_one`].
pub struct Choice<T> {
    pub label: String,
    pub value: T,
}

impl<T> Choice<T> {
    pub fn new(label: impl Into<String>, value: T) -> Self {
        Self {
            label: label.into(),
            value,
        }
    }
}

/// Asks `prompter` to pick one of `choices`; its value.
pub fn select_one<T>(
    prompter: &mut dyn Prompter,
    message: &str,
    mut choices: Vec<Choice<T>>,
) -> InquireResult<T> {
    let labels: Vec<String> = choices.iter().map(|c| c.label.clone()).collect();
    let index = prompter.select(message, &labels)?;
    if index >= choices.len() {
        return Err(inquire::InquireError::InvalidConfiguration(format!(
            "choice {index} of {}",
            choices.len()
        )));
    }
    Ok(choices.swap_remove(index).value)
}

/// `Esc` (cancel) as `None`; Ctrl-C, a stdin that isn't a terminal and I/O errors stay errors,
/// so they stop the command instead of reading as "skip".
pub fn esc_as_none<T>(result: InquireResult<T>) -> InquireResult<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(inquire::InquireError::OperationCanceled) => Ok(None),
        Err(err) => Err(err),
    }
}

//! Fakes shared by the crate's tests (docs/ARCHITECTURE.md §7.7).

use std::collections::VecDeque;

use inquire::{InquireError, error::InquireResult};

use crate::prompts::Prompter;

/// One scripted answer.
#[derive(Debug)]
pub enum Answer {
    /// Yes or no, to a confirm.
    Confirm(bool),
    /// An index, to a select.
    Select(usize),
    /// A line, to a read.
    Line(&'static str),
    /// `Esc`.
    Cancel,
    /// Ctrl-C.
    Interrupt,
}

/// A [`Prompter`] that answers from a script, in order, and keeps what it was asked.
/// A question the script doesn't expect fails the test.
#[derive(Debug, Default)]
pub struct ScriptedPrompter {
    answers: VecDeque<Answer>,
    /// Every question asked: `confirm: <message>`, `select: <message> [<labels>]`,
    /// `line: <prompt>`.
    pub asked: Vec<String>,
}

impl ScriptedPrompter {
    /// A prompter giving `answers`.
    pub fn new(answers: impl IntoIterator<Item = Answer>) -> Self {
        Self {
            answers: answers.into_iter().collect(),
            asked: Vec::new(),
        }
    }

    fn next(&mut self) -> Answer {
        self.answers
            .pop_front()
            .unwrap_or_else(|| panic!("unscripted question after {:?}", self.asked))
    }
}

fn refusal(answer: Answer) -> InquireError {
    match answer {
        Answer::Cancel => InquireError::OperationCanceled,
        Answer::Interrupt => InquireError::OperationInterrupted,
        other => panic!("answer {other:?} doesn't fit the question"),
    }
}

impl Prompter for ScriptedPrompter {
    fn confirm(&mut self, message: &str, _default: bool) -> InquireResult<bool> {
        self.asked.push(format!("confirm: {message}"));
        match self.next() {
            Answer::Confirm(yes) => Ok(yes),
            other => Err(refusal(other)),
        }
    }

    fn select(&mut self, message: &str, labels: &[String]) -> InquireResult<usize> {
        self.asked
            .push(format!("select: {message} [{}]", labels.join(" | ")));
        match self.next() {
            Answer::Select(index) => Ok(index),
            other => Err(refusal(other)),
        }
    }

    fn read_line(&mut self, prompt: &str) -> std::io::Result<String> {
        self.asked.push(format!("line: {prompt}"));
        match self.next() {
            Answer::Line(line) => Ok(line.trim().to_owned()),
            other => panic!("answer {other:?} doesn't fit a line"),
        }
    }
}

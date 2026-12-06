//! [`Terminal`] drives real terminal I/O, so it isn't unit-tested (no TTY in CI); what's
//! built on the [`Prompter`] port is, with the scripted fake.

use super::*;
use crate::testing::{Answer, ScriptedPrompter};

#[test]
fn choice_new_stores_label_and_value() {
    let choice = Choice::new("Curse: Foo", 42);
    assert_eq!(choice.label, "Curse: Foo");
    assert_eq!(choice.value, 42);
}

#[test]
fn esc_skips_but_ctrl_c_and_no_terminal_are_errors() {
    // `init` used `.ok()`, so Ctrl-C moved on to the next group and a non-interactive run
    // skipped every group silently.
    use inquire::InquireError;

    assert_eq!(esc_as_none(Ok(3)).unwrap(), Some(3));
    assert_eq!(
        esc_as_none::<i32>(Err(InquireError::OperationCanceled)).unwrap(),
        None
    );
    assert!(matches!(
        esc_as_none::<i32>(Err(InquireError::OperationInterrupted)),
        Err(InquireError::OperationInterrupted)
    ));
    assert!(matches!(
        esc_as_none::<i32>(Err(InquireError::NotTTY)),
        Err(InquireError::NotTTY)
    ));
}

#[test]
fn select_one_returns_the_picked_choice_s_value() {
    let mut prompter = ScriptedPrompter::new([Answer::Select(1)]);
    let choices = vec![
        Choice::new("a", 'a'),
        Choice::new("b", 'b'),
        Choice::new("c", 'c'),
    ];
    assert_eq!(select_one(&mut prompter, "Which?", choices).unwrap(), 'b');
    assert_eq!(prompter.asked, ["select: Which? [a | b | c]"]);
}

#[test]
fn select_one_out_of_range_is_an_error_not_a_panic() {
    let mut prompter = ScriptedPrompter::new([Answer::Select(5)]);
    let choices = vec![Choice::new("a", 'a')];
    assert!(select_one(&mut prompter, "Which?", choices).is_err());
}

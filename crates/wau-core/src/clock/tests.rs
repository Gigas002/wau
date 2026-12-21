use std::time::Duration;

use super::*;

#[test]
fn a_manual_clock_moves_only_when_told() {
    let clock = ManualClock::at(Duration::from_secs(100));
    assert_eq!(clock.now(), Duration::from_secs(100));
    assert_eq!(clock.now(), Duration::from_secs(100));
    clock.advance(Duration::from_millis(1500));
    assert_eq!(clock.now(), Duration::from_millis(101_500));
}

use super::*;

#[test]
fn a_counter_is_accepted_once() {
    let mut window = ReplayWindow::default();
    for counter in [1, 2, 5, 3, 4] {
        assert!(window.accept(counter), "{counter} is new");
        assert!(!window.accept(counter), "{counter} was received");
    }
}

#[test]
fn a_counter_older_than_the_window_is_refused() {
    let mut window = ReplayWindow::default();
    assert!(window.accept(100));
    assert!(!window.accept(100 - WINDOW));
    assert!(window.accept(100 - WINDOW + 1));
}

#[test]
fn a_jump_past_the_window_forgets_what_was_received() {
    for jump in [WINDOW - 1, WINDOW, WINDOW + 1, 1 << 29] {
        let mut window = ReplayWindow::default();
        assert!(window.accept(1));
        assert!(window.accept(1 + jump));
        assert!(!window.accept(1), "after a jump of {jump}");
        assert!(window.accept(jump), "after a jump of {jump}");
    }
}

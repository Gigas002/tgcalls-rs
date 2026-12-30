use std::time::Duration;

use super::*;

#[tokio::test(start_paused = true)]
async fn time_passes_with_the_timers() {
    let start = now();
    assert_eq!(now(), start);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(now() - start, Duration::from_secs(3));
}

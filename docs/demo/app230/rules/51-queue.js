// The download queue's numbers (crates/aura-discovery/src/queue.rs runs the
// queue; these say how fast). Soulseek's server dislikes many searches in a row.
rules.queue_limits = () => ({
  // Downloads at once.
  parallel: 5,
  // Seconds between two starts.
  gapSecs: 7,
  // The search's turn is kept this long after it.
  breathSecs: 4,
});

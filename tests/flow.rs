//! End-to-end tests: scratch git repositories driven through the binary.
//!
//! One test binary, one file per area, under `tests/flow/`. A test goes in the
//! file for the area it exercises, so two branches in flight land in different
//! files instead of colliding at the end of one. The `#[path]` is needed
//! because this file is a crate root, whose modules would otherwise be looked
//! for beside it — where cargo would build each as a test binary of its own.

#[path = "flow/common.rs"]
mod common;
#[path = "flow/spawn.rs"]
mod spawn;

#[path = "flow/audit.rs"]
mod audit;
#[path = "flow/ci.rs"]
mod ci;
#[path = "flow/cli.rs"]
mod cli;
#[path = "flow/commit.rs"]
mod commit;
#[path = "flow/config.rs"]
mod config;
#[path = "flow/economy.rs"]
mod economy;
#[path = "flow/merge.rs"]
mod merge;
#[path = "flow/protocol.rs"]
mod protocol;
#[path = "flow/queue.rs"]
mod queue;
#[path = "flow/regressions.rs"]
mod regressions;
#[path = "flow/report.rs"]
mod report;
#[path = "flow/rule.rs"]
mod rule;
#[path = "flow/ship.rs"]
mod ship;
#[path = "flow/upkeep.rs"]
mod upkeep;
#[path = "flow/wt.rs"]
mod wt;

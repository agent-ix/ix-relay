//! Run exact relay-watcher test selectors and reject selectors with zero or
//! multiple matches before executing them.

use std::{
    io::{self, Write},
    process::{Command, ExitCode},
};

const SELECTORS: &[&str] = &[
    "tests::unanswered_native_delivery_times_out_without_blocking_tick_heartbeat_or_herdr",
    "tests::unreadable_native_lease_renewal_does_not_block_ordinary_delivery_or_heartbeat",
    "tests::persisted_codex_homes_route_private_bus_delivery_and_a_missing_one_means_the_standard_home",
    "tests::native_worker_queue_is_bounded_and_dispatch_never_waits_for_capacity",
    "watch::tests::codex_delivery_uses_each_registration_home",
    "codex_lane_tests::machine::hook_stop_delivers_real_flushed_output_and_settles_once",
    "codex_lane_tests::machine::production_delivery_observations_include_each_intermediate_phase_once",
    "codex_lane_tests::machine::production_uncertain_submission_trace_never_reports_acceptance_or_restoration",
    "codex_lane_tests::machine::managed_unqualified_running_turn_routes_hold_until_idle_queue",
    "codex_lane_tests::machine::enrolled_home_protocol_rows_cover_both_history_sizes_and_restart_bindings",
    "codex_lane_tests::machine::every_row_of_the_home_tables_gives_its_home_and_no_other",
];
const REDIS_SELECTORS: &[&str] = &[
    "codex_lane_tests::machine::hook_stop_delivers_real_flushed_output_and_settles_once",
    "codex_lane_tests::machine::production_delivery_observations_include_each_intermediate_phase_once",
    "codex_lane_tests::machine::production_uncertain_submission_trace_never_reports_acceptance_or_restoration",
    "codex_lane_tests::machine::managed_unqualified_running_turn_routes_hold_until_idle_queue",
    "codex_lane_tests::machine::enrolled_home_protocol_rows_cover_both_history_sizes_and_restart_bindings",
    "codex_lane_tests::machine::every_row_of_the_home_tables_gives_its_home_and_no_other",
    "tests::unanswered_native_delivery_times_out_without_blocking_tick_heartbeat_or_herdr",
    "tests::unreadable_native_lease_renewal_does_not_block_ordinary_delivery_or_heartbeat",
    "tests::persisted_codex_homes_route_private_bus_delivery_and_a_missing_one_means_the_standard_home",
];

fn cargo_test(selector: &str, list_only: bool) -> Option<std::process::Output> {
    let mut command = Command::new("cargo");
    command
        .args(["test", "-p", "relay-watcher", selector, "--", "--exact"])
        .args(if list_only {
            &["--list"][..]
        } else {
            &["--nocapture", "--test-threads=4"][..]
        });
    match command.output() {
        Ok(output) => Some(output),
        Err(error) => {
            eprintln!("could not start cargo test for {selector}: {error}");
            None
        }
    }
}

fn main() -> ExitCode {
    let requested: Vec<String> = std::env::args().skip(1).collect();
    let selectors: Vec<&str> = if requested.is_empty() {
        SELECTORS.to_vec()
    } else {
        requested.iter().map(String::as_str).collect()
    };
    if selectors
        .iter()
        .any(|selector| REDIS_SELECTORS.contains(selector))
        && std::env::var_os("IX_RELAY_TEST_URL").is_none()
    {
        eprintln!(
            "Redis-backed selectors require IX_RELAY_TEST_URL to point at a private Redis instance"
        );
        return ExitCode::FAILURE;
    }
    for selector in selectors {
        let Some(listed) = cargo_test(selector, true) else {
            return ExitCode::FAILURE;
        };
        if !listed.status.success() {
            eprintln!(
                "cargo could not enumerate selector {selector}: {}",
                listed.status
            );
            return ExitCode::FAILURE;
        }
        let listing = String::from_utf8_lossy(&listed.stdout);
        let selected = listing
            .lines()
            .filter(|line| line.trim() == format!("{selector}: test"))
            .count();
        if selected != 1 {
            eprintln!("selector {selector} matched {selected} tests; expected exactly one");
            return ExitCode::FAILURE;
        }
        println!("selector {selector}: exactly one test selected");

        let Some(result) = cargo_test(selector, false) else {
            return ExitCode::FAILURE;
        };
        let _ = io::stdout().write_all(&result.stdout);
        let _ = io::stderr().write_all(&result.stderr);
        if String::from_utf8_lossy(&result.stderr).contains("skipping: IX_RELAY_TEST_URL unset") {
            eprintln!("selected test {selector} skipped; private Redis is required");
            return ExitCode::FAILURE;
        }
        if !result.status.success() {
            eprintln!("selected test {selector} failed: {}", result.status);
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

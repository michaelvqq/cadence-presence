#![cfg(target_os = "macos")]
#[path = "fixtures/resources.rs"]
// This binary tests the pure sampler with a virtual clock, not libproc itself.
#[allow(dead_code)]
mod resources;

use resources::{observe_plateau, Resources};
use std::{cell::Cell, time::Duration};

const BASELINE: Resources = Resources {
    descriptors: 3,
    threads: 2,
};
const LIMIT: Duration = Duration::from_millis(250);

fn scripted(samples: &[Resources]) -> Result<resources::Plateau, resources::Plateau> {
    let clock = Cell::new(Duration::ZERO);
    let mut index = 0;
    observe_plateau(
        BASELINE,
        || {
            let sample = samples[index.min(samples.len() - 1)];
            index += 1;
            assert!(index <= 251, "observation exceeded its fixed time budget");
            sample
        },
        || clock.get(),
        |delay| clock.set(clock.get() + delay),
        LIMIT,
    )
}

#[test]
fn native_teardown_must_reach_three_exact_baseline_samples() {
    let high = Resources {
        threads: 4,
        ..BASELINE
    };
    let mid = Resources {
        threads: 3,
        ..BASELINE
    };
    let result = scripted(&[high, mid, BASELINE, BASELINE, BASELINE]).unwrap();
    assert_eq!(result.samples, 5);
    assert_eq!(result.first, high);
    assert_eq!(result.last, BASELINE);
    assert_eq!(result.peak, high);
    assert_eq!(result.elapsed, Duration::from_millis(4));
}

#[test]
fn one_or_two_baseline_samples_do_not_hide_rebounding_growth() {
    let high = Resources {
        threads: 4,
        ..BASELINE
    };
    let result = scripted(&[BASELINE, BASELINE, high, BASELINE, BASELINE, BASELINE]).unwrap();
    assert_eq!(result.samples, 6);
    assert_eq!(result.peak, high);
    assert_eq!(result.elapsed, Duration::from_millis(5));
}

#[test]
fn persistent_thread_growth_fails_at_the_deadline() {
    let leak = Resources {
        threads: 4,
        ..BASELINE
    };
    let error = scripted(&[leak]).unwrap_err();
    assert_eq!(error.samples, 250);
    assert_eq!(error.elapsed, LIMIT);
    assert_eq!(error.last, leak);
}

#[test]
fn persistent_descriptor_growth_is_not_ignored() {
    let leak = Resources {
        descriptors: 4,
        ..BASELINE
    };
    let error = scripted(&[leak]).unwrap_err();
    assert_eq!(error.samples, 250);
    assert_eq!(error.elapsed, LIMIT);
    assert_eq!(error.last, leak);
}

#[test]
fn an_over_budget_sample_cannot_be_accepted() {
    let clock = Cell::new(Duration::ZERO);
    let error = observe_plateau(
        BASELINE,
        || {
            clock.set(LIMIT + Duration::from_millis(1));
            BASELINE
        },
        || clock.get(),
        |_| {},
        LIMIT,
    )
    .unwrap_err();
    assert_eq!(error.samples, 1);
    assert_eq!(error.elapsed, LIMIT + Duration::from_millis(1));
}

fn assert_sampler_panic_propagates(after_matches: usize) {
    let clock = Cell::new(Duration::ZERO);
    let calls = Cell::new(0);
    let waits = Cell::new(0);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        observe_plateau(
            BASELINE,
            || {
                let index = calls.get();
                calls.set(index + 1);
                if index == after_matches {
                    panic!("synthetic sample failure");
                }
                BASELINE
            },
            || clock.get(),
            |delay| {
                waits.set(waits.get() + 1);
                clock.set(clock.get() + delay);
            },
            LIMIT,
        )
    }));
    let panic = outcome.expect_err("sampling failure must not fabricate success");
    assert_eq!(
        panic.downcast_ref::<&str>(),
        Some(&"synthetic sample failure")
    );
    assert_eq!(
        calls.get(),
        after_matches + 1,
        "must not sample after failure"
    );
    assert_eq!(waits.get(), after_matches, "must not wait after failure");
}

#[test]
fn first_sampler_panic_propagates_without_further_observation() {
    assert_sampler_panic_propagates(0);
}

#[test]
fn sampler_panic_after_one_match_is_not_success() {
    assert_sampler_panic_propagates(1);
}

#[test]
fn sampler_panic_after_two_matches_is_not_success() {
    assert_sampler_panic_propagates(2);
}

#[test]
fn oversleep_does_not_start_a_query_after_the_budget() {
    let clock = Cell::new(Duration::ZERO);
    let calls = Cell::new(0);
    let error = observe_plateau(
        BASELINE,
        || {
            calls.set(calls.get() + 1);
            BASELINE
        },
        || clock.get(),
        |_| clock.set(LIMIT + Duration::from_millis(1)),
        LIMIT,
    )
    .unwrap_err();
    assert_eq!(
        calls.get(),
        1,
        "do not start a knowingly late native sample"
    );
    assert_eq!(error.samples, 1);
    assert_eq!(error.elapsed, LIMIT + Duration::from_millis(1));
}

#[test]
fn diagnostic_panic_preserves_primary_plateau_failure() {
    let report = resources::Plateau {
        first: Resources {
            threads: 4,
            ..BASELINE
        },
        last: Resources {
            threads: 3,
            ..BASELINE
        },
        peak: Resources {
            threads: 4,
            ..BASELINE
        },
        samples: 250,
        elapsed: LIMIT,
    };
    let outcome = std::panic::catch_unwind(|| {
        resources::plateau_failure(BASELINE, &report, || panic!("synthetic diagnostic failure"))
    });
    let failure = outcome.expect("secondary diagnostic replaced the primary failure");
    assert!(failure.contains(&format!("expected={BASELINE:?}")));
    assert!(failure.contains(&format!("observation={report:?}")));
    for field in [
        "expected=",
        "first:",
        "last:",
        "peak:",
        "samples: 250",
        "elapsed: 250ms",
        "thread diagnostics unavailable",
    ] {
        assert!(failure.contains(field), "missing {field}: {failure}");
    }
    assert!(!failure.contains("synthetic diagnostic failure"));
}

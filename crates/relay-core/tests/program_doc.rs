//! Program documents against real Redis (FR-077).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test fixtures")]

use ix_trace_rs::trace;
use relay_core::{Error, ProgramDocError, ProgramDocReadError, program::MAX_PROGRAM_DOC_BYTES};
use relay_test_support::Bus;
use serde_json::json;

fn refusal<T: std::fmt::Debug>(result: Result<T, Error>) -> ProgramDocError {
    match result {
        Err(Error::ProgramDoc(error)) => error,
        other => panic!("expected a program document refusal, got {other:?}"),
    }
}

#[trace("FR-077-AC-1")]
#[test]
fn a_program_document_is_created_once_and_read_back() {
    let Some(mut bus) = Bus::connect("program-create") else {
        return;
    };
    assert_eq!(bus.relay.program_doc("QSL").unwrap(), None);
    let body =
        json!({"roles": {"plan": "host-a:QSL:plan"}, "lanes": ["host-a:QSL:code"], "n": 1.5});
    let made = bus
        .relay
        .put_program_doc("QSL", None, &body, "host-a:QSL:plan")
        .unwrap();
    assert_eq!(made.name, "QSL");
    assert_eq!(made.revision, 1);
    assert_eq!(made.body, body);
    assert_eq!(made.updated_by, "host-a:QSL:plan");
    assert!(made.updated_at_ms > 0);
    assert_eq!(bus.relay.program_doc("QSL").unwrap(), Some(made.clone()));
    assert_eq!(
        refusal(bus.relay.put_program_doc("QSL", None, &json!({}), "other")),
        ProgramDocError::Exists
    );
    // Names are exact, case included.
    assert_eq!(bus.relay.program_doc("qsl").unwrap(), None);
    assert_eq!(bus.relay.program_doc("QSL").unwrap(), Some(made));
}

#[trace("FR-077-AC-2", "FR-077-AC-3")]
#[test]
fn a_write_needs_the_current_revision() {
    let Some(mut bus) = Bus::connect("program-cas") else {
        return;
    };
    let first = bus
        .relay
        .put_program_doc("QSL", None, &json!({"v": 1}), "a")
        .unwrap();
    let second = bus
        .relay
        .put_program_doc("QSL", Some(first.revision), &json!({"v": 2}), "b")
        .unwrap();
    assert_eq!(second.revision, 2);
    assert!(second.updated_at_ms >= first.updated_at_ms);
    // A second writer that also read revision 1 loses.
    assert_eq!(
        refusal(
            bus.relay
                .put_program_doc("QSL", Some(1), &json!({"v": 3}), "c")
        ),
        ProgramDocError::RevisionMismatch { current: 2 }
    );
    assert_eq!(
        refusal(
            bus.relay
                .put_program_doc("QSL", Some(7), &json!({"v": 3}), "c")
        ),
        ProgramDocError::RevisionMismatch { current: 2 }
    );
    assert_eq!(
        refusal(
            bus.relay
                .put_program_doc("FSL", Some(1), &json!({"v": 3}), "c")
        ),
        ProgramDocError::NotFound
    );
    assert_eq!(bus.relay.program_doc("QSL").unwrap(), Some(second));
    assert_eq!(bus.relay.program_doc("FSL").unwrap(), None);
    assert_eq!(bus.relay.program_docs().unwrap().len(), 1);
}

#[trace("FR-077-AC-4", "FR-079-AC-2")]
#[test]
fn a_delete_needs_the_current_revision() {
    let Some(mut bus) = Bus::connect("program-delete") else {
        return;
    };
    let doc = bus
        .relay
        .put_program_doc("QSL", None, &json!({}), "a")
        .unwrap();
    assert_eq!(
        refusal(bus.relay.delete_program_doc("QSL", doc.revision + 1)),
        ProgramDocError::RevisionMismatch { current: 1 }
    );
    assert_eq!(bus.relay.program_doc("QSL").unwrap(), Some(doc));
    assert!(bus.relay.delete_program_doc("QSL", 1).unwrap());
    assert_eq!(bus.relay.program_doc("QSL").unwrap(), None);
    assert!(!bus.relay.delete_program_doc("QSL", 1).unwrap());
    assert!(bus.relay.program_docs().unwrap().is_empty());
    assert_eq!(bus.keys(), [bus.key("coord-events")]);
    // A deleted name can be created again.
    let again = bus
        .relay
        .put_program_doc("QSL", None, &json!({}), "a")
        .unwrap();
    assert_eq!(again.revision, 1);
}

#[trace("FR-077-AC-5")]
#[test]
fn every_program_document_is_listed_by_name() {
    let Some(mut bus) = Bus::connect("program-list") else {
        return;
    };
    assert!(bus.relay.program_docs().unwrap().is_empty());
    for name in ["SWM", "EA", "QSL", "FSL"] {
        bus.relay
            .put_program_doc(name, None, &json!({"name": name}), "a")
            .unwrap();
    }
    let docs = bus.relay.program_docs().unwrap();
    let names: Vec<&str> = docs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["EA", "FSL", "QSL", "SWM"]);
    assert!(docs.iter().all(|d| d.body["name"] == d.name.as_str()));
}

#[trace("FR-077-AC-6")]
#[test]
fn bad_names_bodies_and_writers_write_nothing_and_the_size_bound_is_exact() {
    let Some(mut bus) = Bus::connect("program-bounds") else {
        return;
    };
    let ok = json!({});
    for name in [
        "",
        "1QSL",
        "-QSL",
        "Q SL",
        "Q:SL",
        &format!("Q{}", "x".repeat(64)),
    ] {
        assert_eq!(
            refusal(bus.relay.put_program_doc(name, None, &ok, "a")),
            ProgramDocError::InvalidName,
            "{name:?}"
        );
    }
    assert_eq!(
        refusal(bus.relay.program_doc("a:b")),
        ProgramDocError::InvalidName
    );
    assert_eq!(
        refusal(bus.relay.delete_program_doc("a:b", 1)),
        ProgramDocError::InvalidName
    );
    assert_eq!(
        refusal(bus.relay.put_program_doc("QSL", None, &json!([1]), "a")),
        ProgramDocError::InvalidBody
    );
    for writer in ["", "a\tb", &"w".repeat(257)] {
        assert_eq!(
            refusal(bus.relay.put_program_doc("QSL", None, &ok, writer)),
            ProgramDocError::InvalidUpdatedBy
        );
    }
    let over = json!({"a": "x".repeat(MAX_PROGRAM_DOC_BYTES - 7)});
    assert_eq!(
        refusal(bus.relay.put_program_doc("QSL", None, &over, "a")),
        ProgramDocError::TooLarge
    );
    assert!(bus.keys().is_empty(), "{:?}", bus.keys());
    let exact = json!({"a": "x".repeat(MAX_PROGRAM_DOC_BYTES - 8)});
    let stored = bus.relay.put_program_doc("QSL", None, &exact, "a").unwrap();
    assert_eq!(bus.relay.program_doc("QSL").unwrap(), Some(stored));
}

#[trace("FR-077-AC-1")]
#[test]
fn floats_in_a_body_read_back_equal_to_the_value_written() {
    let Some(mut bus) = Bus::connect("program-floats") else {
        return;
    };
    let mut floats = vec![0.1 + 0.2, f64::MIN_POSITIVE, f64::MAX, 5e-324];
    // Finite f64 values from a fixed pseudorandom sequence of bit patterns.
    let mut bits: u64 = 0x9E37_79B9_7F4A_7C15;
    while floats.len() < 4_000 {
        bits = bits
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let value = f64::from_bits(bits);
        if value.is_finite() {
            floats.push(value);
        }
    }
    let body = json!({ "floats": floats });
    let written = bus.relay.put_program_doc("QSL", None, &body, "a").unwrap();
    assert_eq!(written.body, body);
    let read = bus.relay.program_doc("QSL").unwrap().unwrap();
    assert_eq!(read.body, body, "a float changed through the store");
    assert_eq!(read, written);
}

/// Three programs: `EA` valid, `FSL` with a revision that does not decode, `QSL` valid, plus
/// an index name `SWM` with no record.
fn with_one_corrupt_record(bus: &mut Bus) {
    for name in ["EA", "FSL", "QSL"] {
        bus.relay
            .put_program_doc(name, None, &json!({"name": name}), "a")
            .unwrap();
    }
    bus.hset_raw("program:FSL", "revision", "not-a-number");
    redis::cmd("SADD")
        .arg(bus.key("programs"))
        .arg("SWM")
        .exec(&mut bus.raw)
        .unwrap();
}

#[trace("FR-077-AC-7")]
#[test]
fn names_and_per_program_results_survive_a_corrupt_record() {
    let Some(mut bus) = Bus::connect("program-corrupt-read") else {
        return;
    };
    assert!(bus.relay.program_names().unwrap().is_empty());
    assert!(bus.relay.program_doc_results().unwrap().is_empty());
    with_one_corrupt_record(&mut bus);
    assert_eq!(
        bus.relay.program_names().unwrap(),
        ["EA", "FSL", "QSL", "SWM"]
    );
    let results = bus.relay.program_doc_results().unwrap();
    let names: Vec<&str> = results.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["EA", "FSL", "QSL", "SWM"]);
    assert_eq!(results[0].1.as_ref().unwrap().body, json!({"name": "EA"}));
    assert!(matches!(
        &results[1].1,
        Err(ProgramDocReadError::Undecodable {
            field: "revision",
            ..
        })
    ));
    assert_eq!(results[2].1.as_ref().unwrap().revision, 1);
    assert_eq!(results[3].1, Err(ProgramDocReadError::Missing));
    assert!(matches!(
        bus.relay.program_doc("FSL"),
        Err(Error::ProgramDocRead { ref name, source: ProgramDocReadError::Undecodable { field: "revision", .. } }) if name == "FSL"
    ));
    assert!(matches!(
        bus.relay.program_docs(),
        Err(Error::ProgramDocRead { ref name, .. }) if name == "FSL"
    ));
}

#[trace("FR-077-AC-8")]
#[test]
fn only_an_undecodable_record_is_removed_without_a_revision() {
    let Some(mut bus) = Bus::connect("program-corrupt-delete") else {
        return;
    };
    with_one_corrupt_record(&mut bus);
    // A valid record is refused and stays.
    assert_eq!(
        refusal(bus.relay.delete_undecodable_program_doc("EA")),
        ProgramDocError::Decodable
    );
    assert!(bus.relay.program_doc("EA").unwrap().is_some());
    // The revision delete cannot remove the corrupt record.
    assert_eq!(
        refusal(bus.relay.delete_program_doc("FSL", 1)),
        ProgramDocError::RevisionMismatch { current: 0 }
    );
    assert!(bus.relay.delete_undecodable_program_doc("FSL").unwrap());
    assert!(bus.relay.delete_undecodable_program_doc("SWM").unwrap());
    assert!(!bus.relay.delete_undecodable_program_doc("SWM").unwrap());
    assert!(!bus.relay.delete_undecodable_program_doc("NONE").unwrap());
    assert_eq!(
        refusal(bus.relay.delete_undecodable_program_doc("a:b")),
        ProgramDocError::InvalidName
    );
    assert_eq!(bus.relay.program_names().unwrap(), ["EA", "QSL"]);
    assert!(!bus.keys().contains(&bus.key("program:FSL")));
    assert_eq!(bus.relay.program_docs().unwrap().len(), 2);
    // A corrupt name can be created again.
    assert_eq!(
        bus.relay
            .put_program_doc("FSL", None, &json!({}), "a")
            .unwrap()
            .revision,
        1
    );
}

#[trace("FR-077-AC-7", "FR-077-AC-8", "FR-079-AC-2")]
#[test]
fn a_revision_that_is_not_canonical_decimal_is_undecodable_and_repairable() {
    let Some(mut bus) = Bus::connect("program-noncanonical") else {
        return;
    };
    for (name, revision) in [("A", " 1"), ("B", "1\n"), ("C", "01")] {
        bus.relay
            .put_program_doc(name, None, &json!({}), "a")
            .unwrap();
        bus.hset_raw(&format!("program:{name}"), "revision", revision);
    }
    let results = bus.relay.program_doc_results().unwrap();
    assert_eq!(results.len(), 3);
    for (name, result) in &results {
        assert!(
            matches!(
                result,
                Err(ProgramDocReadError::Undecodable {
                    field: "revision",
                    ..
                })
            ),
            "{name}: {result:?}"
        );
    }
    for name in ["A", "B", "C"] {
        assert!(
            bus.relay.delete_undecodable_program_doc(name).unwrap(),
            "{name}"
        );
    }
    assert!(bus.relay.program_names().unwrap().is_empty());
    assert_eq!(bus.keys(), [bus.key("coord-events")]);
}

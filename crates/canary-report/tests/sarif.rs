use canary_core::{
    CompatibilityResult, GitContext, PolicyDecision, ProjectType, ProtocolVersion, ResultSource,
    Status, Surface,
};
use canary_report::{ProjectSummary, ReportInput, SarifReporter};
use serde_json::Value;

fn result(id: &str, surface: Surface, status: Status) -> CompatibilityResult {
    CompatibilityResult {
        test_id: id.into(),
        protocol: ProtocolVersion(28),
        surface,
        status,
        summary: format!("{id} summary"),
        details: None,
        duration_ms: 1,
        fixture_id: Some(id.into()),
        source: ResultSource::Live,
    }
}

fn report(results: Vec<CompatibilityResult>) -> ReportInput {
    ReportInput {
        tool_version: "0.3.0".into(),
        target_protocol: ProtocolVersion(28),
        project: ProjectSummary {
            name: "example".into(),
            project_type: ProjectType::Soroban,
        },
        network: None,
        results,
        skipped: Vec::new(),
        verification: Vec::new(),
        decision: PolicyDecision::Fail,
        git: GitContext::default(),
        verbose: false,
        run: None,
    }
}

#[test]
fn emits_sarif_2_1_0_document_shape() {
    let mut failing = result("p28-xdr-1", Surface::Xdr, Status::Fail);
    failing.details = Some("decode mismatch".into());
    let input = report(vec![
        result("p28-rpc-1", Surface::Rpc, Status::Warning),
        failing,
        result("p28-rpc-2", Surface::Rpc, Status::Error),
        result("p28-soroban-1", Surface::Soroban, Status::Pass),
    ]);

    let raw = SarifReporter::render(&input);
    let doc: Value = serde_json::from_str(&raw).expect("valid JSON");
    assert_eq!(
        doc["$schema"],
        "https://json.schemastore.org/sarif-2.1.0.json"
    );
    assert_eq!(doc["version"], "2.1.0");
    let run = &doc["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "Stellar Protocol Canary");
    assert_eq!(run["tool"]["driver"]["version"], "0.3.0");
    let rules = run["tool"]["driver"]["rules"]
        .as_array()
        .expect("rules array");
    assert_eq!(rules.len(), 3);

    let results = run["results"].as_array().expect("results array");
    assert_eq!(results.len(), 3);
    let by_id: std::collections::BTreeMap<_, _> = results
        .iter()
        .map(|r| (r["ruleId"].as_str().unwrap().to_string(), r))
        .collect();
    assert_eq!(by_id["p28-xdr-1"]["level"], "error");
    assert_eq!(by_id["p28-rpc-2"]["level"], "error");
    assert_eq!(by_id["p28-rpc-1"]["level"], "warning");
    assert!(by_id["p28-xdr-1"]["message"]["text"]
        .as_str()
        .unwrap()
        .contains("decode mismatch"));
    assert_eq!(
        by_id["p28-xdr-1"]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "p28-xdr-1"
    );
    assert!(!by_id.contains_key("p28-soroban-1"));
}

#[test]
fn output_is_deterministic_regardless_of_result_order() {
    let forward = report(vec![
        result("b-rpc", Surface::Rpc, Status::Fail),
        result("a-xdr", Surface::Xdr, Status::Error),
        result("c-warn", Surface::Soroban, Status::Warning),
    ]);
    let reversed = report(vec![
        result("c-warn", Surface::Soroban, Status::Warning),
        result("a-xdr", Surface::Xdr, Status::Error),
        result("b-rpc", Surface::Rpc, Status::Fail),
    ]);
    let first = SarifReporter::render(&forward);
    let second = SarifReporter::render(&reversed);
    assert_eq!(first, second);
    assert_eq!(first, SarifReporter::render(&forward));

    let doc: Value = serde_json::from_str(&first).unwrap();
    let ids: Vec<_> = doc["runs"][0]["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["ruleId"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["a-xdr", "b-rpc", "c-warn"]);
}

#[test]
fn clean_report_has_empty_results_and_rules() {
    let input = report(vec![result("p28-xdr-1", Surface::Xdr, Status::Pass)]);
    let raw = SarifReporter::render(&input);
    let doc: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(doc["runs"][0]["results"].as_array().unwrap().len(), 0);
    assert_eq!(
        doc["runs"][0]["tool"]["driver"]["rules"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

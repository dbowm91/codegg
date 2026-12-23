//! In-process browser review coverage; this family never needs a browser binary.

use codegg::browser::review::{
    classify_overflow, review_report, AuditVerdict, CheckOutcome, DocumentMetrics, ElementRect,
    ViewportReport,
};

fn metrics(client_width: u32) -> DocumentMetrics {
    DocumentMetrics {
        client_width,
        client_height: 812,
        scroll_width: client_width,
        scroll_height: 812,
        device_pixel_ratio: 1.0,
    }
}

fn report(name: &str, width: u32, overflow: CheckOutcome) -> ViewportReport {
    ViewportReport {
        name: name.to_owned(),
        width,
        height: 812,
        overflow,
        offenders: Vec::new(),
        console_errors: 0,
        console_samples: Vec::new(),
        failed_requests: Vec::new(),
        screenshot_attachment: None,
        screenshot_withheld: None,
    }
}

#[test]
fn fixture_geometry_passes_at_desktop_and_fails_at_mobile() {
    let fixture = ElementRect {
        reference: Some("e12".to_owned()),
        tag: "div".to_owned(),
        right: 383.0,
        bottom: 120.0,
        width: 375.0,
        height: 100.0,
    };

    let desktop = classify_overflow(&metrics(1280), std::slice::from_ref(&fixture), 1.0);
    assert_eq!(desktop.0, CheckOutcome::Pass);
    assert!(desktop.1.is_empty());

    let mobile = classify_overflow(&metrics(375), std::slice::from_ref(&fixture), 0.0);
    match &mobile.0 {
        CheckOutcome::Fail { reason } => assert!(reason.contains("375px")),
        CheckOutcome::Pass | CheckOutcome::Unmeasured { .. } => {
            panic!("a 375px block at an 8px offset must fail at 375px")
        }
    }
    assert_eq!(mobile.1.len(), 1);
    assert_eq!(mobile.1[0].right, 383.0);

    let subpixel = ElementRect {
        right: 375.4,
        width: 375.4,
        ..fixture.clone()
    };
    let tolerated = classify_overflow(&metrics(375), std::slice::from_ref(&subpixel), 1.0);
    assert_eq!(tolerated.0, CheckOutcome::Pass);
}

#[test]
fn audit_verdict_counts_failed_and_unmeasured_separately() {
    let reports = vec![
        report("desktop", 1280, CheckOutcome::Pass),
        report(
            "mobile",
            375,
            CheckOutcome::Fail {
                reason: "1 element(s) cross the 375px viewport by up to 8.0px".to_owned(),
            },
        ),
        report(
            "tablet",
            768,
            CheckOutcome::Unmeasured {
                reason: "the viewport could not be set".to_owned(),
            },
        ),
    ];

    let (text, verdict) = review_report(&reports);
    assert_eq!(
        verdict,
        AuditVerdict {
            passed: false,
            failed: 1,
            unmeasured: 1,
        }
    );
    assert!(text.contains("(1 failed, 1 unmeasured)"));
}

#[test]
fn unmeasured_wire_tag_is_not_read_as_pass() {
    let recorded = serde_json::json!({
        "name": "mobile",
        "width": 375,
        "height": 812,
        "overflow": {"outcome": "unmeasured", "reason": "browser unavailable"},
        "offenders": [],
        "console_errors": 0,
        "console_samples": [],
        "failed_requests": [],
        "screenshot_attachment": null,
        "screenshot_withheld": null
    });
    let decoded: ViewportReport =
        serde_json::from_value(recorded).expect("a recorded viewport report");

    assert_eq!(
        decoded.overflow,
        CheckOutcome::Unmeasured {
            reason: "browser unavailable".to_owned(),
        }
    );
    let encoded = serde_json::to_value(&decoded).expect("renamed report field serializes");
    assert!(encoded.get("screenshot_attachment").is_some());
    assert!(encoded.get("screenshot").is_none());
    let (_, verdict) = review_report(&[decoded]);
    assert!(!verdict.passed);
    assert_eq!(verdict.unmeasured, 1);
}

#[test]
fn review_schema_exposes_the_declared_outcome_tags_and_verdict_fields() {
    let outcomes = [
        CheckOutcome::Pass,
        CheckOutcome::Fail {
            reason: "overflow".to_owned(),
        },
        CheckOutcome::Unmeasured {
            reason: "no layout".to_owned(),
        },
    ];
    let mut tags: Vec<String> = Vec::new();
    for outcome in &outcomes {
        let encoded = serde_json::to_value(outcome).expect("serialize an outcome");
        tags.push(
            encoded["outcome"]
                .as_str()
                .expect("every outcome carries a tag")
                .to_owned(),
        );
    }
    tags.sort();
    let mut expected = ["fail", "pass", "unmeasured"].map(str::to_owned).to_vec();
    expected.sort();
    assert_eq!(tags, expected);

    let encoded = serde_json::to_value(AuditVerdict {
        passed: true,
        failed: 0,
        unmeasured: 0,
    })
    .expect("serialize the verdict");
    let mut keys: Vec<String> = encoded
        .as_object()
        .expect("the verdict is an object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    assert_eq!(keys, ["failed", "passed", "unmeasured"]);
}

#[test]
fn no_measurement_is_unmeasured_and_the_verdict_never_passes() {
    let (outcome, offenders) = classify_overflow(&DocumentMetrics::default(), &[], 1.0);
    assert!(matches!(outcome, CheckOutcome::Unmeasured { .. }));
    assert!(offenders.is_empty());

    let (text, verdict) = review_report(&[report("mobile", 375, outcome)]);
    assert!(!verdict.passed);
    assert_eq!(verdict.unmeasured, 1);
    assert!(text.contains("the document produced no layout measurement"));
}

#[test]
fn navigation_failure_is_unmeasured_with_no_attachment() {
    let failed = report(
        "desktop",
        1280,
        CheckOutcome::Unmeasured {
            reason:
                "browser navigation failed for http://127.0.0.1:5173/: net::ERR_CONNECTION_REFUSED"
                    .to_owned(),
        },
    );
    assert!(failed.screenshot_attachment.is_none());

    let (text, verdict) = review_report(std::slice::from_ref(&failed));
    assert!(!verdict.passed);
    assert!(text.contains("navigation failed"));
    assert!(text.contains("screenshot attachment: none"));
}

#[test]
fn withheld_screenshot_is_stated_in_the_report() {
    let mut passing = report("desktop", 1280, CheckOutcome::Pass);
    passing.screenshot_withheld =
        Some("the model capability gate withholds image input".to_owned());

    let (text, verdict) = review_report(std::slice::from_ref(&passing));
    assert!(verdict.passed);
    assert!(text.contains("screenshot withheld: the model capability gate withholds image input"));
}

#[test]
fn fixture_carries_the_declared_defect_and_no_network_dependency() {
    let fixture = std::fs::read_to_string("tests/fixtures/browser-review/index.html")
        .expect("the review fixture page");
    assert!(fixture.contains("#overflow { width: 375px;"));
    assert!(fixture.contains("margin-left: 8px"));
    assert!(fixture.contains("data-codegg-ref=\"overflow\""));
    assert!(fixture.contains("console.error('browser-review fixture console error')"));
    assert!(fixture.contains("fetch('./missing-asset.json')"));
    assert!(!fixture.contains("http://"));
    assert!(!fixture.contains("https://"));
}

#[test]
fn review_report_uses_fixture_reference_instead_of_only_the_tag() {
    let fixture = std::fs::read_to_string("tests/fixtures/browser-review/index.html")
        .expect("the review fixture page");
    assert!(fixture.contains("data-codegg-ref=\"overflow\""));

    let mut mobile = report(
        "mobile",
        375,
        CheckOutcome::Fail {
            reason: "1 element(s) cross the 375px viewport by up to 8.0px".to_owned(),
        },
    );
    mobile.offenders.push(ElementRect {
        reference: Some("overflow".to_owned()),
        tag: "div".to_owned(),
        right: 383.0,
        bottom: 120.0,
        width: 375.0,
        height: 100.0,
    });

    let (text, verdict) = review_report(&[mobile]);

    assert!(!verdict.passed);
    assert!(text.contains("offender overflow <div> right=383.0"));
    assert!(!text.contains("offender - <div>"));
}

#[test]
fn browser_review_documented_keys_match_the_config_schema() {
    use codegg::config::schema::BrowserReviewConfig;

    let docs = std::fs::read_to_string("docs/browser.md").expect("browser user guide");
    let fence = char::from(96_u8).to_string().repeat(3);
    let example = docs
        .split(&format!("{fence}json\n"))
        .nth(1)
        .and_then(|block| block.split(&format!("\n{fence}")).next())
        .expect("JSON configuration example in the guide");
    let example: serde_json::Value = serde_json::from_str(example).expect("guide JSON example");
    let review = example["browser"]["review"]
        .as_object()
        .expect("browser.review example object");
    let BrowserReviewConfig {
        viewports: _,
        overflow_tolerance_px: _,
        max_viewports: _,
        max_offenders: _,
        console_sample_limit: _,
    } = BrowserReviewConfig::default();
    let schema_keys = [
        "viewports",
        "overflow_tolerance_px",
        "max_viewports",
        "max_offenders",
        "console_sample_limit",
    ];

    for key in review.keys() {
        assert!(
            schema_keys.contains(&key.as_str()),
            "unknown BrowserReviewConfig key: {key}"
        );
    }
    assert_eq!(review.len(), schema_keys.len());
}

#[test]
fn browser_review_server_recipe_matches_bash_and_job_schemas() {
    use codegg::tool::Tool;

    let docs = std::fs::read_to_string("docs/browser.md").expect("browser user guide");
    assert!(docs.contains("execution_mode: "));
    assert!(docs.contains("the `job` action `status`"));
    assert!(docs.contains("`output`"));
    assert!(docs.contains("`cancel`"));
    assert!(docs.contains("redundant background operator"));

    let bash = codegg::tool::bash::BashTool::new().parameters();
    assert!(bash["properties"]["execution_mode"]["enum"]
        .as_array()
        .expect("bash execution modes")
        .iter()
        .any(|mode| mode == "background"));
    let job = codegg::tool::job::JobTool::new().parameters();
    let actions = job["properties"]["action"]["enum"]
        .as_array()
        .expect("job actions");
    for action in ["status", "output", "cancel"] {
        assert!(
            actions.iter().any(|value| value == action),
            "missing job action {action}"
        );
    }
    assert!(!actions.iter().any(|action| action == "get"));
}

#[test]
fn empty_viewport_set_never_passes() {
    let (text, verdict) = review_report(&[]);
    assert!(!verdict.passed);
    assert_eq!(verdict.failed + verdict.unmeasured, 0);
    assert!(text.contains("Browser review: not passed"));
}

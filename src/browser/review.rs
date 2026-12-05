//! Deterministic page review: geometry classification and the audit verdict.

use serde::{Deserialize, Serialize};

const MAX_REPORT_BYTES: usize = 16 * 1024;
const TRUNCATION_MARKER: &str = "\n[report truncated]";

/// One measurement of the document's layout viewport.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentMetrics {
    pub client_width: u32,
    pub client_height: u32,
    pub scroll_width: u32,
    pub scroll_height: u32,
    pub device_pixel_ratio: f64,
}

/// One element's box in client coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElementRect {
    pub reference: Option<String>,
    pub tag: String,
    pub right: f64,
    pub bottom: f64,
    pub width: f64,
    pub height: f64,
}

/// The outcome of one deterministic check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CheckOutcome {
    Pass,
    Fail { reason: String },
    Unmeasured { reason: String },
}

/// One failed page request reported by the browser session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedRequest {
    pub url: String,
    pub reason: String,
}

/// One viewport's measured report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewportReport {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub overflow: CheckOutcome,
    pub offenders: Vec<ElementRect>,
    pub console_errors: u32,
    pub console_samples: Vec<String>,
    pub failed_requests: Vec<FailedRequest>,
    pub screenshot_attachment: Option<String>,
    pub screenshot_withheld: Option<String>,
}

/// The deterministic verdict over a set of viewport reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditVerdict {
    pub passed: bool,
    pub failed: u32,
    pub unmeasured: u32,
}

/// Classify horizontal overflow for one measured document.
pub fn classify_overflow(
    metrics: &DocumentMetrics,
    offenders: &[ElementRect],
    tolerance_px: f64,
) -> (CheckOutcome, Vec<ElementRect>) {
    if !tolerance_px.is_finite() || tolerance_px < 0.0 {
        return (
            CheckOutcome::Unmeasured {
                reason: "the overflow tolerance is not a finite non-negative number".to_owned(),
            },
            Vec::new(),
        );
    }
    if !metrics.device_pixel_ratio.is_finite()
        || metrics.device_pixel_ratio <= 0.0
        || metrics.client_width == 0
    {
        return (
            CheckOutcome::Unmeasured {
                reason: "the document produced no layout measurement".to_owned(),
            },
            Vec::new(),
        );
    }
    let limit = f64::from(metrics.client_width) + tolerance_px;
    let exceeding: Vec<ElementRect> = offenders
        .iter()
        .filter(|element| element.right.is_finite())
        .filter(|element| element.width.is_finite() && element.height.is_finite())
        .filter(|element| element.width > 0.0 || element.height > 0.0)
        .filter(|element| element.right > limit)
        .cloned()
        .collect();
    if exceeding.is_empty() {
        return (CheckOutcome::Pass, Vec::new());
    }
    let overhang = exceeding
        .iter()
        .map(|element| element.right - f64::from(metrics.client_width))
        .fold(0.0_f64, f64::max);
    (
        CheckOutcome::Fail {
            reason: format!(
                "{} element(s) cross the {}px viewport by up to {overhang:.1}px",
                exceeding.len(),
                metrics.client_width
            ),
        },
        exceeding,
    )
}

/// Render the bounded review text and the deterministic verdict.
pub fn review_report(reports: &[ViewportReport]) -> (String, AuditVerdict) {
    let mut failed = 0_u32;
    let mut unmeasured = 0_u32;
    let mut lines: Vec<String> = Vec::new();
    for report in reports {
        let label = format!("{} {}x{}", report.name, report.width, report.height);
        match &report.overflow {
            CheckOutcome::Pass => lines.push(format!("- {label}: pass")),
            CheckOutcome::Fail { reason } => {
                failed += 1;
                lines.push(format!("- {label}: fail — {reason}"));
            }
            CheckOutcome::Unmeasured { reason } => {
                unmeasured += 1;
                lines.push(format!("- {label}: unmeasured — {reason}"));
            }
        }
        for offender in &report.offenders {
            lines.push(format!(
                "  offender {} <{}> right={:.1} width={:.1} bottom={:.1} height={:.1}",
                offender.reference.as_deref().unwrap_or("-"),
                offender.tag,
                offender.right,
                offender.width,
                offender.bottom,
                offender.height
            ));
        }
        lines.push(format!("  console errors: {}", report.console_errors));
        for sample in &report.console_samples {
            lines.push(format!("  console sample: {sample}"));
        }
        for request in &report.failed_requests {
            lines.push(format!(
                "  failed request: {} ({})",
                request.url, request.reason
            ));
        }
        match (
            report.screenshot_attachment.as_deref(),
            report.screenshot_withheld.as_deref(),
        ) {
            (Some(name), None) => lines.push(format!("  screenshot attachment: {name}")),
            (Some(name), Some(reason)) => {
                lines.push(format!(
                    "  screenshot attachment: {name}; withheld: {reason}"
                ));
            }
            (None, Some(reason)) => lines.push(format!("  screenshot withheld: {reason}")),
            (None, None) => lines.push("  screenshot attachment: none".to_owned()),
        }
    }
    if reports.is_empty() {
        lines.push("No viewport was measured.".to_owned());
    }
    let passed = !reports.is_empty() && failed == 0 && unmeasured == 0;
    let summary = format!(
        "Browser review: {} ({failed} failed, {unmeasured} unmeasured)",
        if passed { "passed" } else { "not passed" }
    );
    lines.insert(0, summary);
    let text = truncate_report(lines.join("\n"));
    (
        text,
        AuditVerdict {
            passed,
            failed,
            unmeasured,
        },
    )
}

fn truncate_report(text: String) -> String {
    if text.len() <= MAX_REPORT_BYTES {
        return text;
    }
    let mut end = MAX_REPORT_BYTES - TRUNCATION_MARKER.len();
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut truncated = text[..end].to_owned();
    truncated.push_str(TRUNCATION_MARKER);
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(client_width: u32) -> DocumentMetrics {
        DocumentMetrics {
            client_width,
            client_height: 800,
            scroll_width: client_width,
            scroll_height: 800,
            device_pixel_ratio: 1.0,
        }
    }

    fn rect(tag: &str, right: f64, width: f64, height: f64) -> ElementRect {
        ElementRect {
            reference: None,
            tag: tag.to_owned(),
            right,
            bottom: 100.0,
            width,
            height,
        }
    }

    fn report(name: &str, width: u32, overflow: CheckOutcome) -> ViewportReport {
        ViewportReport {
            name: name.to_owned(),
            width,
            height: 800,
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
    fn classify_overflow_table() {
        let clean = classify_overflow(&metrics(1280), &[], 1.0);
        assert_eq!(clean.0, CheckOutcome::Pass);
        assert!(clean.1.is_empty());

        let boundary = classify_overflow(&metrics(375), &[rect("div", 376.0, 376.0, 10.0)], 1.0);
        assert_eq!(boundary.0, CheckOutcome::Pass);
        assert!(boundary.1.is_empty());

        let subpixel = classify_overflow(&metrics(375), &[rect("div", 375.4, 375.4, 10.0)], 1.0);
        assert_eq!(subpixel.0, CheckOutcome::Pass);
        assert!(subpixel.1.is_empty());

        let fixed_width = classify_overflow(&metrics(375), &[rect("div", 383.0, 375.0, 10.0)], 0.0);
        assert!(matches!(fixed_width.0, CheckOutcome::Fail { .. }));
        assert_eq!(fixed_width.1.len(), 1);
        assert_eq!(fixed_width.1[0].tag, "div");
        assert_eq!(fixed_width.1[0].right, 383.0);

        let zero_area = classify_overflow(&metrics(375), &[rect("span", 900.0, 0.0, 0.0)], 0.0);
        assert_eq!(zero_area.0, CheckOutcome::Pass);
        assert!(zero_area.1.is_empty());

        let mut absent = DocumentMetrics::default();
        let unmeasured = classify_overflow(&absent, &[rect("div", 383.0, 375.0, 10.0)], 0.0);
        assert!(matches!(unmeasured.0, CheckOutcome::Unmeasured { .. }));
        assert!(unmeasured.1.is_empty());

        absent.device_pixel_ratio = 1.0;
        let no_layout = classify_overflow(&absent, &[], 1.0);
        assert!(matches!(no_layout.0, CheckOutcome::Unmeasured { .. }));
    }

    #[test]
    fn review_report_verdict_table() {
        let all_pass = vec![
            report("desktop", 1280, CheckOutcome::Pass),
            report("mobile", 375, CheckOutcome::Pass),
        ];
        let (_, verdict) = review_report(&all_pass);
        assert!(verdict.passed);
        assert_eq!((verdict.failed, verdict.unmeasured), (0, 0));

        let one_fail = vec![
            report("desktop", 1280, CheckOutcome::Pass),
            report(
                "mobile",
                375,
                CheckOutcome::Fail {
                    reason: "1 element(s) cross the 375px viewport".to_owned(),
                },
            ),
        ];
        let (text, verdict) = review_report(&one_fail);
        assert!(!verdict.passed);
        assert_eq!((verdict.failed, verdict.unmeasured), (1, 0));
        assert!(text.contains("mobile 375x800: fail"));

        let one_unmeasured = vec![report(
            "desktop",
            1280,
            CheckOutcome::Unmeasured {
                reason: "browser unavailable".to_owned(),
            },
        )];
        let (_, verdict) = review_report(&one_unmeasured);
        assert!(!verdict.passed);
        assert_eq!((verdict.failed, verdict.unmeasured), (0, 1));

        let mixed = vec![
            report("desktop", 1280, CheckOutcome::Pass),
            report(
                "tablet",
                768,
                CheckOutcome::Fail {
                    reason: "2 element(s) cross the 768px viewport".to_owned(),
                },
            ),
            report(
                "mobile",
                375,
                CheckOutcome::Unmeasured {
                    reason: "viewport could not be set".to_owned(),
                },
            ),
        ];
        let (text, verdict) = review_report(&mixed);
        assert!(!verdict.passed);
        assert_eq!((verdict.failed, verdict.unmeasured), (1, 1));
        assert!(text.starts_with("Browser review: not passed (1 failed, 1 unmeasured)"));

        let (text, verdict) = review_report(&[]);
        assert!(!verdict.passed);
        assert!(text.contains("No viewport was measured."));
    }

    #[test]
    fn unmeasured_round_trips_and_never_deserializes_into_pass() {
        let outcome = CheckOutcome::Unmeasured {
            reason: "browser unavailable".to_owned(),
        };
        let encoded = serde_json::to_value(&outcome).expect("serialize outcome");
        assert_eq!(encoded["outcome"], serde_json::json!("unmeasured"));
        let decoded: CheckOutcome = serde_json::from_value(encoded).expect("deserialize outcome");
        assert_ne!(decoded, CheckOutcome::Pass);
        assert_eq!(decoded, outcome);

        let unknown =
            serde_json::from_value::<CheckOutcome>(serde_json::json!({"outcome":"mostly"}));
        assert!(unknown.is_err());
    }

    #[test]
    fn viewport_report_and_verdict_serialize_their_declared_fields() {
        let report = report(
            "mobile",
            375,
            CheckOutcome::Unmeasured {
                reason: "browser unavailable".to_owned(),
            },
        );
        let encoded = serde_json::to_string(&report).expect("serialize report");
        let decoded: ViewportReport = serde_json::from_str(&encoded).expect("deserialize report");
        assert_eq!(decoded, report);

        let verdict = AuditVerdict {
            passed: false,
            failed: 1,
            unmeasured: 2,
        };
        assert_eq!(
            serde_json::to_value(verdict).expect("serialize verdict"),
            serde_json::json!({"passed": false, "failed": 1, "unmeasured": 2})
        );
    }

    #[test]
    fn report_names_offenders_samples_failed_requests_and_withheld_notes() {
        let mut mobile = report(
            "mobile",
            375,
            CheckOutcome::Fail {
                reason: "1 element(s) cross the 375px viewport by up to 8.0px".to_owned(),
            },
        );
        mobile.offenders.push(ElementRect {
            reference: Some("e12".to_owned()),
            tag: "div".to_owned(),
            right: 383.0,
            bottom: 120.0,
            width: 375.0,
            height: 100.0,
        });
        mobile.console_errors = 1;
        mobile
            .console_samples
            .push("Uncaught Error: fixture console error".to_owned());
        mobile.failed_requests.push(FailedRequest {
            url: "http://127.0.0.1:9/missing.png".to_owned(),
            reason: "net::ERR_CONNECTION_REFUSED".to_owned(),
        });
        mobile.screenshot_withheld =
            Some("the model capability gate does not accept images".to_owned());

        let (text, verdict) = review_report(&[mobile]);
        assert!(!verdict.passed);
        assert!(text.contains("offender e12 <div> right=383.0"));
        assert!(text.contains("console sample: Uncaught Error: fixture console error"));
        assert!(text.contains(
            "failed request: http://127.0.0.1:9/missing.png (net::ERR_CONNECTION_REFUSED)"
        ));
        assert!(
            text.contains("screenshot withheld: the model capability gate does not accept images")
        );
    }

    #[test]
    fn report_truncation_keeps_the_verdict_line_and_a_character_boundary() {
        let mut report = report(
            "mobile",
            375,
            CheckOutcome::Fail {
                reason: "many elements cross".to_owned(),
            },
        );
        for index in 0..400 {
            report.console_samples.push(format!(
                "sample {index}: ünïcode console line repeated to grow the report"
            ));
        }
        let (text, verdict) = review_report(&[report]);
        assert!(!verdict.passed);
        assert!(text.starts_with("Browser review: not passed"));
        assert!(text.ends_with("[report truncated]"));
        assert!(text.len() <= 16 * 1024);
        assert!(text.is_char_boundary(text.len() - "[report truncated]".len()));
    }
}

use std::collections::HashMap;
use std::fmt::Write as _;

use chrono::Utc;

use crate::research::types::*;

/// Render retrieval completeness separately from claims so failed or
/// indeterminate collection cannot be mistaken for a negative finding.
pub fn render_retrieval_status(receipts: &[ResearchRetrievalReceipt]) -> String {
    if receipts.is_empty() {
        return String::new();
    }
    let mut out = String::from("## Retrieval Status\n\n");
    for receipt in receipts {
        let label = match receipt.state {
            RetrievalState::Complete => "complete",
            RetrievalState::Partial => "partial",
            RetrievalState::Failed => "failed",
            RetrievalState::Skipped => "skipped",
            RetrievalState::Unknown => "unknown",
            RetrievalState::Truncated => "truncated",
        };
        let _ = writeln!(
            out,
            "- **{}:** {label}; {} source(s).",
            receipt.adapter, receipt.source_count
        );
        if let Some(coverage) = &receipt.coverage {
            let _ = writeln!(out, "  Coverage: {coverage}.");
        }
        if !receipt.failed_providers.is_empty() {
            let _ = writeln!(
                out,
                "  Providers failed: {}.",
                receipt.failed_providers.join(", ")
            );
        }
        if !receipt.warning_codes.is_empty() {
            let _ = writeln!(out, "  Warnings: {}.", receipt.warning_codes.join(", "));
        }
        if !receipt.trust_markers.is_empty() {
            let _ = writeln!(
                out,
                "  Upstream trust markers: {} (descriptive only).",
                receipt.trust_markers.join(", ")
            );
        }
        if matches!(receipt.state, RetrievalState::Complete) && receipt.source_count == 0 {
            out.push_str("  No sources matched within the represented retrieval scope; this does not establish global absence.\n");
        }
        if !matches!(receipt.state, RetrievalState::Complete) {
            out.push_str("  Evidence coverage is incomplete or unconfirmed; absence of results is not a negative finding.\n");
        }
    }
    out
}

#[cfg(test)]
mod retrieval_status_tests {
    use super::*;

    #[test]
    fn retrieval_report_distinguishes_confirmed_empty_from_incomplete_empty() {
        let receipt = |state| ResearchRetrievalReceipt {
            adapter: "eggsearch".into(),
            state,
            source_count: 0,
            coverage: None,
            warning_codes: vec![],
            trust_markers: vec![],
            failed_providers: vec![],
            sources: vec![],
        };
        let complete = render_retrieval_status(&[receipt(RetrievalState::Complete)]);
        let failed = render_retrieval_status(&[receipt(RetrievalState::Failed)]);
        assert!(complete.contains("complete; 0 source(s)"));
        assert!(!complete.contains("absence of results is not a negative finding"));
        assert!(failed.contains("failed; 0 source(s)"));
        assert!(failed.contains("absence of results is not a negative finding"));
    }
}

/// Render a human-facing full report from claims, evidence, and sources.
pub fn render_human_full_report(
    request: &ResearchRequest,
    plan: &ResearchPlan,
    sources: &[SourceRecord],
    evidence: &[EvidenceSpan],
    claims: &[ClaimRecord],
    contradictions: &[ContradictionRecord],
) -> String {
    let mut out = String::with_capacity(4096);
    let ts = Utc::now().format("%Y-%m-%d %H:%M UTC");

    writeln!(out, "# Research Report").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "**Question:** {}", request.question).unwrap();
    writeln!(out, "**Mode:** {:?}", request.mode).unwrap();
    writeln!(out, "**Generated:** {ts}").unwrap();
    writeln!(out).unwrap();

    // Executive conclusion
    let top_recs: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| c.claim_type == ClaimType::Recommendation)
        .collect();
    if let Some(rec) = top_recs.first() {
        writeln!(out, "## Executive Conclusion").unwrap();
        writeln!(out).unwrap();
        writeln!(out, "{}", rec.text).unwrap();
        writeln!(out, "\n**Confidence:** {:?}", rec.confidence).unwrap();
        if !rec.caveats.is_empty() {
            writeln!(out).unwrap();
            writeln!(out, "**Caveats:**").unwrap();
            for c in &rec.caveats {
                writeln!(out, "- {c}").unwrap();
            }
        }
        writeln!(out).unwrap();
    }

    // Scope
    writeln!(out, "## Scope").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "{}", plan.scope).unwrap();
    writeln!(out).unwrap();

    // Method
    writeln!(out, "## Method").unwrap();
    writeln!(out).unwrap();
    let source_count = sources.len();
    let evidence_count = evidence.len();
    writeln!(
        out,
        "Reviewed {source_count} source(s), extracted {evidence_count} evidence span(s)."
    )
    .unwrap();
    writeln!(out).unwrap();

    // Sources reviewed
    if !sources.is_empty() {
        writeln!(out, "## Sources Reviewed").unwrap();
        writeln!(out).unwrap();
        for (i, src) in sources.iter().enumerate() {
            let num = i + 1;
            let title = src.title.as_deref().unwrap_or("Untitled");
            let quality = format!("{:?}", src.source_quality);
            writeln!(out, "{num}. **{title}** — quality: {quality}").unwrap();
            writeln!(out, "   URI: `{}`", src.uri).unwrap();
        }
        writeln!(out).unwrap();
    }

    // Decision matrix / comparison axes
    if !plan.comparison_axes.is_empty() {
        writeln!(out, "## Comparison Axes").unwrap();
        writeln!(out).unwrap();
        for axis in &plan.comparison_axes {
            writeln!(out, "- {axis}").unwrap();
        }
        writeln!(out).unwrap();
    }

    // Findings grouped by claim type
    let grouped = group_claims_by_type(claims);
    if !claims.is_empty() {
        writeln!(out, "## Findings").unwrap();
        writeln!(out).unwrap();

        let type_order = [
            ClaimType::Fact,
            ClaimType::Comparison,
            ClaimType::Inference,
            ClaimType::Recommendation,
        ];

        for ct in type_order {
            if let Some(group) = grouped.get(&ct) {
                let heading = match ct {
                    ClaimType::Fact => "Facts",
                    ClaimType::Comparison => "Comparisons",
                    ClaimType::Inference => "Inferences",
                    ClaimType::Recommendation => "Recommendations",
                    _ => continue,
                };
                writeln!(out, "### {heading}").unwrap();
                writeln!(out).unwrap();
                for claim in group {
                    let sid = short_id(&claim.id);
                    let conf = format!("{:?}", claim.confidence);
                    writeln!(out, "- **[{sid}]** {} (confidence: {conf})", claim.text).unwrap();
                    if !claim.evidence_ids.is_empty() {
                        let refs: Vec<String> = claim
                            .evidence_ids
                            .iter()
                            .map(|id| format!("[{}]", short_id(id)))
                            .collect();
                        writeln!(out, "  Evidence: {}", refs.join(", ")).unwrap();
                    }
                    if !claim.caveats.is_empty() {
                        for c in &claim.caveats {
                            writeln!(out, "  - Caveat: {c}").unwrap();
                        }
                    }
                }
                writeln!(out).unwrap();
            }
        }
    }

    // Risks and caveats
    let risks: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| matches!(c.claim_type, ClaimType::Risk | ClaimType::Caveat))
        .collect();
    if !risks.is_empty() {
        writeln!(out, "## Risks and Caveats").unwrap();
        writeln!(out).unwrap();
        for claim in &risks {
            let sid = short_id(&claim.id);
            writeln!(
                out,
                "- **[{sid}]** {} ({})",
                claim.text,
                claim.claim_type.as_str()
            )
            .unwrap();
        }
        writeln!(out).unwrap();
    }

    // Open questions
    let open: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| c.claim_type == ClaimType::OpenQuestion)
        .collect();
    if !open.is_empty() {
        writeln!(out, "## Open Questions").unwrap();
        writeln!(out).unwrap();
        for claim in &open {
            let sid = short_id(&claim.id);
            writeln!(out, "- **[{sid}]** {}", claim.text).unwrap();
        }
        writeln!(out).unwrap();
    }

    // Contradictions
    if !contradictions.is_empty() {
        writeln!(out, "## Contradictions").unwrap();
        writeln!(out).unwrap();
        for contra in contradictions {
            let refs: Vec<String> = contra
                .claim_ids
                .iter()
                .map(|id| format!("[{}]", short_id(id)))
                .collect();
            writeln!(
                out,
                "- **[{}]** {} — claims: {} (severity: {:?})",
                short_id(&contra.id),
                contra.description,
                refs.join(", "),
                contra.severity
            )
            .unwrap();
        }
        writeln!(out).unwrap();
    }

    // Recommended validation work
    writeln!(out, "## Recommended Validation").unwrap();
    writeln!(out).unwrap();
    for open_claim in &open {
        let sid = short_id(&open_claim.id);
        writeln!(
            out,
            "- Resolve open question [{}]: {}",
            sid, open_claim.text
        )
        .unwrap();
    }
    if let Some(cond) = plan.stopping_conditions.first() {
        writeln!(out, "- Validation criterion: {cond}").unwrap();
    }
    writeln!(out).unwrap();

    // Bibliography
    if !sources.is_empty() {
        writeln!(out, "## Bibliography").unwrap();
        writeln!(out).unwrap();
        for (i, src) in sources.iter().enumerate() {
            let num = i + 1;
            let title = src.title.as_deref().unwrap_or("Untitled");
            writeln!(out, "{num}. {title}").unwrap();
            writeln!(out, "   `{}`", src.uri).unwrap();
        }
    }

    out
}

/// Render a human-facing brief memo.
pub fn render_human_brief(
    request: &ResearchRequest,
    claims: &[ClaimRecord],
    contradictions: &[ContradictionRecord],
) -> String {
    let mut out = String::with_capacity(1024);

    writeln!(out, "# Research Memo").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "**Question:** {}", request.question).unwrap();
    writeln!(out).unwrap();

    // Top recommendation
    if let Some(rec) = claims
        .iter()
        .find(|c| c.claim_type == ClaimType::Recommendation)
    {
        writeln!(out, "## Recommendation").unwrap();
        writeln!(out).unwrap();
        writeln!(out, "{}", rec.text).unwrap();
        writeln!(out, "\n**Confidence:** {:?}", rec.confidence).unwrap();
    } else {
        writeln!(out, "## Recommendation").unwrap();
        writeln!(out).unwrap();
        writeln!(out, "_No recommendation derived._").unwrap();
    }
    writeln!(out).unwrap();

    // Key caveats
    let caveats: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| matches!(c.claim_type, ClaimType::Risk | ClaimType::Caveat))
        .collect();
    if !caveats.is_empty() {
        writeln!(out, "## Key Caveats").unwrap();
        writeln!(out).unwrap();
        for c in &caveats {
            writeln!(out, "- {}", c.text).unwrap();
        }
        writeln!(out).unwrap();
    }

    // Contradiction count
    if !contradictions.is_empty() {
        let count = contradictions.len();
        writeln!(
            out,
            "**{count} contradiction(s) detected** — see full report."
        )
        .unwrap();
    }

    out
}

/// Render an agent-facing compact answer.
pub fn render_agent_answer(
    request: &ResearchRequest,
    claims: &[ClaimRecord],
    contradictions: &[ContradictionRecord],
    sources: &[SourceRecord],
    evidence: &[EvidenceSpan],
) -> String {
    let mut out = String::with_capacity(2048);

    writeln!(out, "# Research Answer").unwrap();
    writeln!(out).unwrap();
    let network = if request.budget.allow_network {
        "enabled"
    } else {
        "disabled"
    };
    let (local, web) = count_sources_by_corpus(sources);
    writeln!(out, "**Mode:** {:?}", request.mode).unwrap();
    writeln!(out, "**Depth:** {:?}", request.depth).unwrap();
    writeln!(out, "**Network:** {network}").unwrap();
    writeln!(out, "**Sources searched:** local: {local}, web: {web}").unwrap();
    writeln!(out).unwrap();

    // Direct answer from recommendation
    let answer = claims
        .iter()
        .find(|c| c.claim_type == ClaimType::Recommendation)
        .or_else(|| claims.iter().find(|c| c.claim_type == ClaimType::Fact));
    writeln!(out, "## Answer").unwrap();
    writeln!(out).unwrap();
    match answer {
        Some(claim) => {
            writeln!(out, "{}", claim.text).unwrap();
            writeln!(out, "\n**Confidence:** {:?}", claim.confidence).unwrap();
        }
        None => {
            writeln!(
                out,
                "No verified answer was produced from the collected evidence."
            )
            .unwrap();
        }
    }
    writeln!(out).unwrap();

    if sources.is_empty() || (request.budget.allow_network && web == 0) {
        writeln!(out, "## Limitations").unwrap();
        writeln!(out).unwrap();
        if sources.is_empty() {
            writeln!(out, "- No sources were collected.").unwrap();
        }
        if request.budget.allow_network && web == 0 {
            writeln!(
                out,
                "- Network was enabled but no web sources were retrieved; the answer is limited to local evidence."
            )
            .unwrap();
        }
        writeln!(out).unwrap();
    }

    // Rationale with claim IDs
    let rationale: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| matches!(c.claim_type, ClaimType::Fact | ClaimType::Inference))
        .collect();
    if !rationale.is_empty() {
        writeln!(out, "## Rationale").unwrap();
        writeln!(out).unwrap();
        for c in &rationale {
            let sid = short_id(&c.id);
            writeln!(out, "- **[{sid}]** {}", c.text).unwrap();
        }
        writeln!(out).unwrap();
    }

    // Caveats
    let caveats: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| matches!(c.claim_type, ClaimType::Risk | ClaimType::Caveat))
        .collect();
    if !caveats.is_empty() {
        writeln!(out, "## Caveats").unwrap();
        writeln!(out).unwrap();
        for c in &caveats {
            let sid = short_id(&c.id);
            writeln!(out, "- **[{sid}]** {}", c.text).unwrap();
        }
        writeln!(out).unwrap();
    }

    // Contradictions / gaps
    if !contradictions.is_empty() {
        writeln!(out, "## Contradictions / Gaps").unwrap();
        writeln!(out).unwrap();
        for contra in contradictions {
            let refs: Vec<String> = contra
                .claim_ids
                .iter()
                .map(|id| format!("[{}]", short_id(id)))
                .collect();
            writeln!(
                out,
                "- **[{}]** {} — affecting: {}",
                short_id(&contra.id),
                contra.description,
                refs.join(", ")
            )
            .unwrap();
        }
        writeln!(out).unwrap();
    }

    // Do-not-assume list
    let open: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| c.claim_type == ClaimType::OpenQuestion)
        .collect();
    if !open.is_empty() {
        writeln!(out, "## Do Not Assume").unwrap();
        writeln!(out).unwrap();
        for c in &open {
            writeln!(out, "- {}", c.text).unwrap();
        }
        writeln!(out).unwrap();
    }

    // Validation tasks
    writeln!(out, "## Validation Tasks").unwrap();
    writeln!(out).unwrap();
    for c in &open {
        let sid = short_id(&c.id);
        writeln!(out, "- [{}] Verify: {}", sid, c.text).unwrap();
    }
    if !contradictions.is_empty() {
        writeln!(out, "- Resolve all contradictions listed above").unwrap();
    }
    writeln!(out).unwrap();

    // Evidence pointers
    if !evidence.is_empty() {
        writeln!(out, "## Evidence").unwrap();
        writeln!(out).unwrap();
        for e in evidence {
            let sid = short_id(&e.id);
            let source = sources
                .iter()
                .find(|s| s.id == e.source_id)
                .map(|s| format!("{} ({})", short_id(&s.id), s.uri.as_str()))
                .unwrap_or_else(|| "unknown".to_string());
            let preview = truncate_str(&e.text, 120);
            writeln!(out, "- **[{sid}]** {preview} — source: {source}").unwrap();
        }
    }

    out
}

/// Render an agent-facing handoff context package.
pub fn render_agent_handoff(
    request: &ResearchRequest,
    plan: &ResearchPlan,
    claims: &[ClaimRecord],
    contradictions: &[ContradictionRecord],
    artifact_dir: &std::path::Path,
) -> String {
    let mut out = String::with_capacity(2048);

    writeln!(out, "# Research Handoff").unwrap();
    writeln!(out).unwrap();

    // Decision / framing
    writeln!(out, "## Decision Context").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "**Question:** {}", request.question).unwrap();
    writeln!(out, "**Mode:** {:?}", request.mode).unwrap();
    writeln!(out, "**Audience:** {:?}", request.audience).unwrap();
    writeln!(out, "\n**Scope:** {}", plan.scope).unwrap();
    writeln!(out).unwrap();

    // Operational guidance
    writeln!(out, "## Operational Guidance").unwrap();
    writeln!(out).unwrap();
    if let Some(rec) = claims
        .iter()
        .find(|c| c.claim_type == ClaimType::Recommendation)
    {
        writeln!(out, "Recommend: {}", rec.text).unwrap();
        writeln!(out, "Confidence: {:?}", rec.confidence).unwrap();
    } else {
        writeln!(out, "No recommendation available.").unwrap();
    }
    writeln!(out).unwrap();

    // Constraints
    if !request.constraints.is_empty() {
        writeln!(out, "## Constraints").unwrap();
        writeln!(out).unwrap();
        for c in &request.constraints {
            writeln!(out, "- {c}").unwrap();
        }
        writeln!(out).unwrap();
    }

    // Relevant claims (facts, inferences, risks)
    let relevant: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| {
            matches!(
                c.claim_type,
                ClaimType::Fact | ClaimType::Inference | ClaimType::Risk
            )
        })
        .collect();
    if !relevant.is_empty() {
        writeln!(out, "## Relevant Claims").unwrap();
        writeln!(out).unwrap();
        for c in &relevant {
            let sid = short_id(&c.id);
            writeln!(out, "- **[{sid}]** ({}) {}", c.claim_type.as_str(), c.text).unwrap();
        }
        writeln!(out).unwrap();
    }

    // Caveats
    let caveats: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| matches!(c.claim_type, ClaimType::Caveat | ClaimType::Risk))
        .collect();
    if !caveats.is_empty() {
        writeln!(out, "## Caveats").unwrap();
        writeln!(out).unwrap();
        for c in &caveats {
            let sid = short_id(&c.id);
            writeln!(out, "- **[{sid}]** {}", c.text).unwrap();
        }
        writeln!(out).unwrap();
    }

    // Contradictions
    if !contradictions.is_empty() {
        writeln!(out, "## Contradictions").unwrap();
        writeln!(out).unwrap();
        for contra in contradictions {
            let refs: Vec<String> = contra
                .claim_ids
                .iter()
                .map(|id| format!("[{}]", short_id(id)))
                .collect();
            writeln!(
                out,
                "- [{}] {} (severity: {:?}) — claims: {}",
                short_id(&contra.id),
                contra.description,
                contra.severity,
                refs.join(", ")
            )
            .unwrap();
        }
        writeln!(out).unwrap();
    }

    // Suggested next actions
    let open: Vec<&ClaimRecord> = claims
        .iter()
        .filter(|c| c.claim_type == ClaimType::OpenQuestion)
        .collect();
    if !open.is_empty() {
        writeln!(out, "## Suggested Next Actions").unwrap();
        writeln!(out).unwrap();
        for c in &open {
            let sid = short_id(&c.id);
            writeln!(out, "- [{}] {}", sid, c.text).unwrap();
        }
        writeln!(out).unwrap();
    }

    // Artifact refs
    writeln!(out, "## Artifacts").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "`{}`", artifact_dir.display()).unwrap();
    if plan.comparison_axes.is_empty() {
        writeln!(out).unwrap();
    } else {
        writeln!(out).unwrap();
        writeln!(out, "## Comparison Axes").unwrap();
        writeln!(out).unwrap();
        for axis in &plan.comparison_axes {
            writeln!(out, "- {axis}").unwrap();
        }
    }

    out
}

/// Render evidence bundle as JSON string.
pub fn render_evidence_bundle(
    sources: &[SourceRecord],
    evidence: &[EvidenceSpan],
    claims: &[ClaimRecord],
    contradictions: &[ContradictionRecord],
) -> String {
    let bundle = serde_json::json!({
        "sources": sources,
        "evidence": evidence,
        "claims": claims,
        "contradictions": contradictions,
    });
    serde_json::to_string_pretty(&bundle).unwrap_or_else(|_| "{}".to_string())
}

// -- Internal helpers --

fn group_claims_by_type(claims: &[ClaimRecord]) -> HashMap<ClaimType, Vec<&ClaimRecord>> {
    let mut map: HashMap<ClaimType, Vec<&ClaimRecord>> = HashMap::new();
    for claim in claims {
        map.entry(claim.claim_type.clone()).or_default().push(claim);
    }
    map
}

fn short_id(id: &str) -> &str {
    if id.len() >= 8 {
        &id[..8]
    } else {
        id
    }
}

fn is_local_source(source: &SourceRecord) -> bool {
    matches!(
        source.source_type,
        SourceType::LocalFile | SourceType::LocalSearchResult
    )
}

fn count_sources_by_corpus(sources: &[SourceRecord]) -> (usize, usize) {
    let mut local = 0;
    let mut web = 0;
    for source in sources {
        if is_local_source(source) {
            local += 1;
        } else {
            web += 1;
        }
    }
    (local, web)
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut out = crate::util::truncate_prefix(s, max_chars).to_string();
    if out.len() < s.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod truncate_tests {
    use super::truncate_str;

    #[test]
    fn truncate_str_is_utf8_boundary_safe() {
        // Synthesized reports are highly likely to contain multi-byte
        // characters; a byte-offset cut must not split one.
        let s = "综合报告".repeat(150); // 1800 bytes
        let out = truncate_str(&s, 500);
        assert!(out.starts_with("综合报告"));
        assert!(out.ends_with('…'));
        assert_eq!(truncate_str(&s, s.len()), s);
    }
}

#[cfg(test)]
mod agent_answer_header_tests {
    use super::*;
    use chrono::Utc;

    fn test_request(allow_network: bool) -> ResearchRequest {
        ResearchRequest {
            id: "run-1".to_string(),
            question: "q".to_string(),
            mode: ResearchMode::NarrowAnswer,
            audience: ResearchAudience::AgentCoder,
            depth: ResearchDepth::Low,
            output_profiles: vec![],
            constraints: vec![],
            sources: vec![],
            existing_context_refs: vec![],
            budget: ResearchBudget {
                max_sources: 8,
                max_chunks_per_source: 20,
                max_evidence_spans: 200,
                max_model_calls: 0,
                max_output_tokens: None,
                allow_network,
            },
            created_at: Utc::now(),
        }
    }

    fn test_source(id: &str, source_type: SourceType) -> SourceRecord {
        SourceRecord {
            id: id.to_string(),
            run_id: "run-1".to_string(),
            uri: format!("uri:{id}"),
            title: None,
            source_type,
            source_quality: SourceQuality::Secondary,
            retrieved_at: Utc::now(),
            published_at: None,
            content_hash: None,
            locator: SourceLocator::TextSpan {
                label: "test".to_string(),
            },
            notes: vec![],
        }
    }

    #[test]
    fn answer_header_echoes_mode_depth_network_and_corpus_counts() {
        let request = test_request(false);
        let sources = vec![
            test_source("l1", SourceType::LocalSearchResult),
            test_source("w1", SourceType::Url),
        ];
        let out = render_agent_answer(&request, &[], &[], &sources, &[]);
        assert!(out.contains("**Mode:** NarrowAnswer"));
        assert!(out.contains("**Depth:** Low"));
        assert!(out.contains("**Network:** disabled"));
        assert!(out.contains("**Sources searched:** local: 1, web: 1"));
    }

    #[test]
    fn answer_header_reports_enabled_network_for_web_runs() {
        let request = test_request(true);
        let sources = vec![test_source("l1", SourceType::LocalFile)];
        let out = render_agent_answer(&request, &[], &[], &sources, &[]);
        assert!(out.contains("**Network:** enabled"));
        assert!(out.contains("local: 1, web: 0"));
    }

    #[test]
    fn answer_states_when_no_verified_claim_exists() {
        let request = test_request(false);
        let out = render_agent_answer(&request, &[], &[], &[], &[]);
        assert!(out.contains("## Answer"));
        assert!(out.contains("No verified answer was produced"));
        assert!(out.contains("## Limitations"));
        assert!(out.contains("No sources were collected"));
    }

    #[test]
    fn answer_notes_zero_web_sources_when_network_enabled() {
        let request = test_request(true);
        let sources = vec![test_source("l1", SourceType::LocalFile)];
        let out = render_agent_answer(&request, &[], &[], &sources, &[]);
        assert!(
            out.contains("Network was enabled but no web sources were retrieved"),
            "got: {out}"
        );
    }
}

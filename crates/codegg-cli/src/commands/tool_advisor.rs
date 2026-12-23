use crate::*;

pub(crate) async fn cmd_tool_advisor(command: &ToolAdvisorCommand) -> Result<(), AppError> {
    match command {
        ToolAdvisorCommand::Status { json } => {
            let config = Config::load_or_default();
            let (engine, resolution) = codegg::tool_advisor::decision_engine_from_config(
                config.tool_advisor.as_ref(),
                config.decision_engine.as_ref(),
            );
            let mode = config
                .tool_advisor
                .as_ref()
                .map(|advisor| codegg::tool_advisor::AdvisorMode::parse(advisor.mode.as_deref()))
                .unwrap_or(codegg::tool_advisor::AdvisorMode::Off);
            let status = serde_json::json!({
                "policy_mode": format!("{mode:?}").to_lowercase(),
                "backend": resolution.backend,
                "state": format!("{:?}", resolution.state),
                "capabilities": {
                    "rank": resolution.capabilities.rank,
                    "choice": resolution.capabilities.choice,
                    "max_candidates": resolution.capabilities.max_candidates,
                },
                "detail": resolution.detail,
                "promotion_qualified": resolution.promotion_qualified,
                "engine_state": format!("{:?}", engine.state()),
            });
            if *json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&status)
                        .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?
                );
            } else {
                println!(
                    "advisor policy: {}",
                    status["policy_mode"].as_str().unwrap_or("unknown")
                );
                println!(
                    "decision backend: {} ({})",
                    resolution.backend,
                    status["state"].as_str().unwrap_or("unknown")
                );
                println!(
                    "Rank: {}; Choice: {}; max candidates: {}",
                    resolution.capabilities.rank,
                    resolution.capabilities.choice,
                    resolution.capabilities.max_candidates
                );
                println!("{}", resolution.detail);
            }
        }
        ToolAdvisorCommand::Bench {
            dataset,
            bm25,
            json,
        } => {
            let mode = if *bm25 {
                codegg::tool::catalog::SearchMode::BM25
            } else {
                codegg::tool::catalog::SearchMode::Keyword
            };
            let report = codegg::tool_advisor::run_benchmark(
                dataset.as_deref().map(std::path::Path::new),
                mode,
            )
            .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?;
            if *json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report)
                        .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?
                );
            } else {
                print!("{}", codegg::tool_advisor::render_report(&report));
            }
        }
        ToolAdvisorCommand::Lint { dataset, json } => {
            let report = codegg::tool_advisor::lint_dataset(std::path::Path::new(dataset))
                .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?;
            if *json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report)
                        .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?
                );
            } else {
                println!(
                    "{} cases across {} semantic groups; tool-family holdout={} ({})",
                    report.cases,
                    report.semantic_groups,
                    report.tool_family_holdout_family,
                    report.tool_family_holdout_fingerprint
                );
            }
        }
        ToolAdvisorCommand::Inspect { model } => {
            #[cfg(feature = "decision-runtime-sdm")]
            {
                use codegg_core::decision::DecisionEngine;

                let engine = codegg::decision_sdm::SdmDecisionEngine::load(
                    std::path::Path::new(model),
                    None,
                )
                .map_err(|error| AppError::Other(anyhow::anyhow!(error)))?;
                let capabilities = engine.capabilities();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "digest": engine.digest(),
                        "state": "ready",
                        "capabilities": {
                            "rank": capabilities.rank,
                            "choice": capabilities.choice,
                            "binary": capabilities.binary,
                            "score": capabilities.score,
                            "max_candidates": capabilities.max_candidates,
                        },
                    }))
                    .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?
                );
            }
            #[cfg(not(feature = "decision-runtime-sdm"))]
            {
                let _ = model;
                return Err(AppError::Other(anyhow::anyhow!(
                    "artifact inspection requires the decision-runtime-sdm build feature"
                )));
            }
        }
        ToolAdvisorCommand::Data { command } => {
            let root_path = |root: &Option<String>| {
                root.clone()
                    .map(std::path::PathBuf::from)
                    .or_else(codegg::tool_advisor::training_data::default_spool_root)
                    .ok_or_else(|| {
                        AppError::Other(anyhow::anyhow!("cannot resolve local data directory"))
                    })
            };
            match command {
                ToolAdvisorDataCommand::Status { root } => {
                    let policy =
                        codegg::tool_advisor::training_data::TrainingDataPolicy::from_config(
                            Config::load_or_default().tool_advisor.as_ref(),
                        )
                        .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?;
                    println!(
                        "state: {:?}",
                        codegg::tool_advisor::training_data::status(&policy)
                    );
                    println!("root: {}", root_path(root)?.display());
                }
                ToolAdvisorDataCommand::Inspect { root } => {
                    let policy = codegg::tool_advisor::training_data::TrainingDataPolicy::default();
                    let spool = codegg::tool_advisor::training_data::LocalSpoolSink::new(
                        root_path(root)?,
                        &policy,
                    )
                    .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?;
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&spool.inspect().map_err(|error| {
                            AppError::Other(anyhow::anyhow!(error.to_string()))
                        })?)
                        .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?
                    );
                }
                ToolAdvisorDataCommand::Export { root, output } => {
                    let policy = codegg::tool_advisor::training_data::TrainingDataPolicy::default();
                    let spool = codegg::tool_advisor::training_data::LocalSpoolSink::new(
                        root_path(root)?,
                        &policy,
                    )
                    .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?;
                    println!(
                        "exported {} events",
                        spool
                            .export(std::path::Path::new(output))
                            .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?
                    );
                }
                ToolAdvisorDataCommand::Purge { root } => {
                    let policy = codegg::tool_advisor::training_data::TrainingDataPolicy::default();
                    let spool = codegg::tool_advisor::training_data::LocalSpoolSink::new(
                        root_path(root)?,
                        &policy,
                    )
                    .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?;
                    println!(
                        "purged {} events",
                        spool
                            .purge()
                            .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?
                    );
                }
            }
        }
    }
    Ok(())
}

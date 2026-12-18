use crate::*;

/// One `config show` run: the dump to print and the layers that failed.
pub(crate) struct ConfigShow {
    /// The dump. It names every discovered layer, broken or not.
    pub(crate) body: String,
    /// One diagnostic per layer that failed; empty means the dump is complete.
    pub(crate) failures: Vec<String>,
}

/// Render the `config show` dump from the discovered layers.
///
/// The merge is the engine's `analyze`, so values are the ones `Config::load`
/// produces and credentials are already `(set)`/`(unset)`. `--provenance`
/// selects the full text dump; JSON carries the attribution unconditionally,
/// because its shape is the stable `{ path, value, layer, shadowed }` array.
pub(crate) fn config_show(
    layers: &[codegg::config::provenance::Layer],
    provenance: bool,
    format: OutputFormat,
) -> Result<ConfigShow, AppError> {
    let report = codegg::config::provenance::analyze(layers)
        .map_err(|error| AppError::Other(anyhow::anyhow!(error)))?;

    let body = match (provenance, format) {
        (_, OutputFormat::Json) => codegg::config::provenance::render_json(&report),
        (true, OutputFormat::Text) => codegg::config::provenance::render_text(&report),
        (false, OutputFormat::Text) => render_effective_values(&report),
    };

    let failures = report
        .layers
        .iter()
        .filter_map(|layer| {
            layer.error.as_ref().map(|error| {
                format!(
                    "config layer {} {}: {error}",
                    layer.kind,
                    layer.path.display()
                )
            })
        })
        .collect();

    Ok(ConfigShow { body, failures })
}

/// The default `config show` text: one `path = value` line per effective key.
///
/// It is `render_text` without the layer header and shadowed values, which is
/// what `--provenance` adds. The values are already redacted.
pub(crate) fn render_effective_values(report: &codegg::config::provenance::Report) -> String {
    if report.entries.is_empty() {
        return if report.layers.is_empty() {
            "(no configuration file was found; every key is at its default)\n".to_string()
        } else {
            "effective keys: (none; every key is at its default)\n".to_string()
        };
    }
    let mut out = String::new();
    for entry in &report.entries {
        out.push_str(&format!("{} = {}\n", entry.path, entry.value));
    }
    out
}

/// Decide the exit status of a run that already printed `show`.
///
/// A broken layer must never present as a clean result, so the caller prints
/// the dump first and then fails here.
pub(crate) fn config_show_exit(show: &ConfigShow) -> Result<(), AppError> {
    if show.failures.is_empty() {
        return Ok(());
    }
    for failure in &show.failures {
        eprintln!("{failure}");
    }
    Err(AppError::Other(anyhow::anyhow!(
        "{} configuration layer(s) failed to parse; the dump above is incomplete",
        show.failures.len()
    )))
}

pub(crate) fn cmd_config(command: ConfigSubcommand) -> Result<(), AppError> {
    match command {
        ConfigSubcommand::Show { provenance, format } => {
            let layers = codegg::config::provenance::load_layers();
            let show = config_show(&layers, provenance, format)?;
            print!("{}", show.body);
            config_show_exit(&show)
        }
    }
}

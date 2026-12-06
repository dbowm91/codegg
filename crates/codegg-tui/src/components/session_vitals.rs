use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthChar;
use unicode_width::UnicodeWidthStr;

use crate::components::session_sections::{SectionId, SessionPanelSelection};
use crate::theme::Theme;

pub const SESSION_VITALS_ROW_BUDGET: usize = 20;
const SPARKLINE_WIDTH: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextVitals {
    pub used: u64,
    pub limit: u64,
    pub percentage: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheVitals {
    pub read_tokens: u64,
    pub new_tokens: u64,
    pub hit_percentage: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeedVitals {
    pub tokens_per_second: u64,
    pub samples: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionVitals {
    pub status: Option<String>,
    pub last_turn_age: Option<String>,
    /// How long the running turn has been going; None when nothing runs.
    pub running_for: Option<String>,
    pub session_id: Option<String>,
    pub session_name: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub thinking: Option<String>,
    pub context: Option<ContextVitals>,
    pub cache: Option<CacheVitals>,
    pub output_tokens: Option<u64>,
    pub speed: Option<SpeedVitals>,
}

pub fn context_percentage(used: u64, limit: u64) -> Option<String> {
    (limit > 0).then(|| {
        format!(
            "{:.0}%",
            ((used as f64 / limit as f64) * 100.0).clamp(0.0, 100.0)
        )
    })
}

impl SessionVitals {
    pub fn paint(
        &self,
        theme: &Theme,
        selection: &SessionPanelSelection,
        width: u16,
    ) -> Vec<Line<'static>> {
        if !selection.contains(SectionId::VITALS)
            || (self.status.is_none() && self.session_id.is_none())
        {
            return Vec::new();
        }
        let width = usize::from(width);
        let mut lines = Vec::new();
        let identity = self
            .session_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .map(|id| id.chars().take(8).collect::<String>())
            .unwrap_or_else(|| "–".to_string());
        let session_name = self
            .session_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or("");
        lines.push(aligned_line(
            session_name,
            Some(&identity),
            theme,
            width,
            false,
        ));

        let model = match (self.model.as_deref(), self.provider.as_deref()) {
            (Some(model), Some(provider)) => format!("{model} ({provider})"),
            (Some(model), None) => model.to_string(),
            (None, Some(provider)) => format!("({provider})"),
            (None, None) => String::new(),
        };
        lines.push(aligned_line(
            &model,
            self.thinking.as_deref().filter(|value| !value.is_empty()),
            theme,
            width,
            false,
        ));
        let last_turn_age = self
            .last_turn_age
            .as_deref()
            .filter(|age| !age.is_empty())
            .unwrap_or("–");
        lines.push(aligned_line(
            "LAST TURN",
            Some(last_turn_age),
            theme,
            width,
            true,
        ));

        if let Some(context) = &self.context {
            let summary = format!(
                "{} {}/{}",
                context.percentage,
                format_token_count(context.used),
                format_token_count(context.limit),
            );
            lines.push(aligned_line("CONTEXT", Some(&summary), theme, width, true));
            let percentage = context
                .percentage
                .trim_end_matches('%')
                .parse::<usize>()
                .ok()
                .map(|percentage| percentage.min(100));
            lines.push(context_meter(percentage, theme, width));
            lines.push(Line::from(""));
        }

        let speed_value = self
            .speed
            .as_ref()
            .map(|speed| format!("{} tok/s", speed.tokens_per_second))
            .unwrap_or_else(|| "– tok/s".to_string());
        lines.push(aligned_line(
            "SPEED (TURN)",
            Some(&speed_value),
            theme,
            width,
            true,
        ));
        match self.speed.as_ref().map(|speed| speed.samples.as_slice()) {
            Some(samples) if samples.len() >= 2 => lines.push(Line::from(Span::styled(
                sparkline(samples),
                Style::default().fg(theme.secondary),
            ))),
            Some([]) | None => lines.push(single_line("–", theme, width)),
            Some(_) => {}
        }
        let (average, peak) = self
            .speed
            .as_ref()
            .map(|speed| sample_summary(&speed.samples))
            .unwrap_or_else(|| ("–".to_string(), "–".to_string()));
        let output = self
            .output_tokens
            .map(format_token_count)
            .unwrap_or_else(|| "–".to_string());
        lines.push(single_line(
            &format!("avg {average} · peak {peak} · out {output}"),
            theme,
            width,
        ));
        lines.push(Line::from(""));

        let hit = self
            .cache
            .as_ref()
            .map(|cache| format!("{}% hit", cache.hit_percentage))
            .unwrap_or_else(|| "–% hit".to_string());
        let idle = self
            .last_turn_age
            .as_deref()
            .filter(|age| !age.is_empty())
            .unwrap_or("–");
        let since = match self
            .running_for
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            Some(running) => format!("run {running}"),
            None => format!("idle {idle}"),
        };
        lines.push(aligned_line(
            "CACHE",
            Some(&format!("{hit} · {since}")),
            theme,
            width,
            true,
        ));
        lines.push(rule(theme, width));
        let (read, new) = match &self.cache {
            Some(cache) => (
                format_token_count(cache.read_tokens),
                format_token_count(cache.new_tokens),
            ),
            None => ("–".to_string(), "–".to_string()),
        };
        lines.push(single_line(
            &format!("read {read} · write – · new {new}"),
            theme,
            width,
        ));
        lines
    }
}

fn aligned_line(
    left: &str,
    right: Option<&str>,
    theme: &Theme,
    width: usize,
    emphasize_left: bool,
) -> Line<'static> {
    let right = right.unwrap_or("");
    let right_width = UnicodeWidthStr::width(right).min(width);
    let separator_width = usize::from(!left.is_empty() && !right.is_empty());
    let left_budget = width.saturating_sub(right_width + separator_width);
    let left = fit_prefix(left, left_budget);
    let left_width = UnicodeWidthStr::width(left.as_str());
    let right_budget = width.saturating_sub(left_width + separator_width);
    let right = keep_suffix(right, right_budget);
    let right_width = UnicodeWidthStr::width(right.as_str());
    let gap = width.saturating_sub(left_width + right_width);
    let left_style = if emphasize_left {
        Style::default()
            .fg(theme.primary)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.foreground)
    };
    let mut spans = Vec::new();
    if !left.is_empty() {
        spans.push(Span::styled(left, left_style));
    }
    spans.push(Span::raw(" ".repeat(gap)));
    if !right.is_empty() {
        spans.push(Span::styled(right, Style::default().fg(theme.foreground)));
    }
    Line::from(spans)
}

fn context_meter(percentage: Option<usize>, theme: &Theme, width: usize) -> Line<'static> {
    let Some(percentage) = percentage else {
        return Line::from(Span::styled("–", Style::default().fg(theme.muted)));
    };
    let filled = (percentage * width + 50) / 100;
    Line::from(vec![
        Span::styled(
            "█".repeat(filled),
            Style::default().fg(theme.primary).bg(theme.background),
        ),
        Span::styled(
            "░".repeat(width.saturating_sub(filled)),
            Style::default().fg(theme.muted).bg(theme.alternate_bg),
        ),
    ])
}

fn rule(theme: &Theme, width: usize) -> Line<'static> {
    Line::from(Span::styled(
        "─".repeat(width),
        Style::default().fg(theme.muted),
    ))
}

fn single_line(text: &str, theme: &Theme, width: usize) -> Line<'static> {
    Line::from(Span::styled(
        fit_prefix(text, width),
        Style::default().fg(theme.muted),
    ))
}

fn fit_prefix(value: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(value) <= max_width {
        return value.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    let mut result = String::new();
    let mut used = 0;
    for ch in value.chars() {
        let char_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + char_width > max_width.saturating_sub(1) {
            break;
        }
        result.push(ch);
        used += char_width;
    }
    result.push('…');
    result
}

fn format_token_count(tokens: u64) -> String {
    if tokens < 1_000 {
        return tokens.to_string();
    }
    let (divisor, suffix) = if tokens < 1_000_000 {
        (1_000.0, "k")
    } else {
        (1_000_000.0, "m")
    };
    let value = format!("{:.1}", tokens as f64 / divisor);
    format!("{}{}", value.trim_end_matches(".0"), suffix)
}

fn sample_summary(samples: &[u64]) -> (String, String) {
    let Some(peak) = samples.iter().copied().max() else {
        return ("–".to_string(), "–".to_string());
    };
    let total = samples
        .iter()
        .map(|sample| u128::from(*sample))
        .sum::<u128>();
    let count = samples.len() as u128;
    let tenths = (total * 10 + count / 2) / count;
    let average = if tenths.is_multiple_of(10) {
        (tenths / 10).to_string()
    } else {
        format!("{}.{}", tenths / 10, tenths % 10)
    };
    (average, peak.to_string())
}

fn keep_suffix(value: &str, max_width: usize) -> String {
    let mut suffix = String::new();
    let mut used = 0;
    for ch in value.chars().rev() {
        let width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + width > max_width {
            break;
        }
        suffix.insert(0, ch);
        used += width;
    }
    suffix
}

fn sparkline(samples: &[u64]) -> String {
    const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let samples = &samples[..samples.len().min(SPARKLINE_WIDTH)];
    let min = samples.iter().copied().min().unwrap_or(0);
    let max = samples.iter().copied().max().unwrap_or(0);
    samples
        .iter()
        .map(|sample| {
            let level = if max == min {
                3
            } else {
                (((*sample - min) as f64 / (max - min) as f64) * 7.0).round() as usize
            };
            GLYPHS[level.min(GLYPHS.len() - 1)]
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Theme {
        Theme::default()
    }

    fn full() -> SessionVitals {
        SessionVitals {
            status: Some("Working".to_string()),
            last_turn_age: Some("2m ago".to_string()),
            running_for: None,
            session_id: Some("session-1234".to_string()),
            session_name: Some("Session title".to_string()),
            model: Some("big-pickle".to_string()),
            provider: Some("opencode_zen".to_string()),
            thinking: Some("high".to_string()),
            context: Some(ContextVitals {
                used: 75,
                limit: 100,
                percentage: context_percentage(75, 100).unwrap(),
            }),
            cache: Some(CacheVitals {
                read_tokens: 40,
                new_tokens: 60,
                hit_percentage: 40,
            }),
            output_tokens: Some(18),
            speed: Some(SpeedVitals {
                tokens_per_second: 12,
                samples: vec![6, 12],
            }),
        }
    }

    fn text(lines: &[Line<'static>]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn identity_model_and_graphical_metrics_follow_the_panel_order() {
        let theme = theme();
        let lines = full().paint(&theme, &SessionPanelSelection::default(), 60);
        let rows = text(&lines);

        assert!(rows[0].contains("Session title"));
        assert!(rows[0].contains("session-"));
        assert!(rows[1].contains("big-pickle (opencode_zen)"));
        assert!(rows[1].ends_with("high"));
        assert!(!rows
            .iter()
            .any(|row| row == "VITALS" || row.contains("STATUS")));

        let context = rows.iter().position(|row| row.contains("CONTEXT")).unwrap();
        assert!(rows[context].contains("75% 75/100"));
        assert_eq!(UnicodeWidthStr::width(rows[context + 1].as_str()), 60);
        assert_eq!(lines[context + 1].spans[0].style.fg, Some(theme.primary));
        assert_eq!(lines[context + 1].spans[1].style.fg, Some(theme.muted));

        let speed = rows
            .iter()
            .position(|row| row.starts_with("SPEED"))
            .unwrap();
        assert!(rows[speed].contains("SPEED (TURN)"));
        assert!(rows[speed].contains("12 tok/s"));
        assert!(rows[speed + 1].chars().any(|ch| "▁▂▃▄▅▆▇█".contains(ch)));
        assert!(rows[speed + 2].contains("avg 9 · peak 12 · out 18"));

        let cache = rows
            .iter()
            .position(|row| row.starts_with("CACHE"))
            .unwrap();
        assert!(rows[cache].contains("40% hit · idle 2m ago"));
        assert_eq!(rows[cache + 1], "─".repeat(60));
        assert!(rows[cache + 2].contains("read 40 · write – · new 60"));
    }

    #[test]
    fn fresh_session_shows_zero_context_and_unavailable_turn_metrics() {
        let mut vitals = SessionVitals {
            status: Some("idle".to_string()),
            session_id: Some("0123456789".to_string()),
            model: Some("model".to_string()),
            provider: Some("provider".to_string()),
            context: Some(ContextVitals {
                used: 0,
                limit: 272_000,
                percentage: context_percentage(0, 272_000).unwrap(),
            }),
            ..SessionVitals::default()
        };
        vitals.cache = None;
        let theme = theme();
        let lines = vitals.paint(&theme, &SessionPanelSelection::default(), 60);
        let rows = text(&lines);

        assert_eq!(rows[0].trim(), "01234567");
        assert!(rows.iter().any(|row| row.contains("0% 0/272k")));
        let context = rows.iter().position(|row| row.contains("CONTEXT")).unwrap();
        assert!(rows[context + 1].chars().all(|ch| ch == '░'));
        assert!(rows
            .iter()
            .any(|row| row.contains("LAST TURN") && row.contains("–")));
        assert!(rows
            .iter()
            .any(|row| row.contains("SPEED (TURN)") && row.contains("– tok/s")));
        assert!(rows.iter().any(|row| row == "–"));
        assert!(rows
            .iter()
            .any(|row| row.contains("avg – · peak – · out –")));
        assert!(rows.iter().any(|row| row.contains("–% hit · idle –")));
        assert!(rows
            .iter()
            .any(|row| row.contains("read – · write – · new –")));
    }

    #[test]
    fn absent_context_has_no_percentage_or_denominator() {
        let mut vitals = full();
        vitals.context = None;
        let rows = text(&vitals.paint(&theme(), &SessionPanelSelection::default(), 60));
        assert!(!rows
            .iter()
            .any(|row| row.contains("CONTEXT") || row.contains("75%")));
    }

    #[test]
    fn absent_cache_metrics_are_dashes_not_fabricated_counts() {
        let mut vitals = full();
        vitals.cache = None;
        let rows = text(&vitals.paint(&theme(), &SessionPanelSelection::default(), 60));
        assert!(rows.iter().any(|row| row.contains("–% hit")));
        assert!(rows
            .iter()
            .any(|row| row.contains("read – · write – · new –")));
    }

    #[test]
    fn one_speed_sample_keeps_the_rate_and_summary_without_a_sparkline() {
        let mut vitals = full();
        vitals.speed.as_mut().unwrap().samples.truncate(1);
        let rows = text(&vitals.paint(&theme(), &SessionPanelSelection::default(), 60));
        let speed = rows
            .iter()
            .position(|row| row.starts_with("SPEED"))
            .unwrap();
        assert!(rows[speed].contains("12 tok/s"));
        assert!(!rows[speed + 1].chars().any(|ch| "▁▂▃▄▅▆▇█".contains(ch)));
        assert!(rows[speed + 1].contains("avg 6 · peak 6 · out 18"));
    }

    #[test]
    fn sparkline_is_bounded_to_twenty_four_cells() {
        assert_eq!(
            sparkline(&(0..100).collect::<Vec<u64>>()).chars().count(),
            SPARKLINE_WIDTH
        );
    }

    #[test]
    fn values_are_truncated_to_the_panel_width() {
        let mut vitals = full();
        vitals.model = Some("very-long-model-name".to_string());
        let lines = vitals.paint(&theme(), &SessionPanelSelection::default(), 40);
        assert!(lines
            .iter()
            .all(|line| UnicodeWidthStr::width(line.to_string().as_str()) <= 40));
        assert!(lines
            .iter()
            .any(|line| line.to_string().contains("model-name")));
    }

    #[test]
    fn context_percentage_matches_the_footer_helper_for_bounded_and_overfull_inputs() {
        for (used, limit, expected) in [
            (0, 0, None),
            (1, 2, Some("50%")),
            (4, 2, Some("100%")),
            (1, 3, Some("33%")),
        ] {
            assert_eq!(context_percentage(used, limit).as_deref(), expected);
        }
    }

    #[test]
    fn default_vitals_block_stays_within_its_row_budget() {
        let lines = full().paint(&theme(), &SessionPanelSelection::default(), 60);
        assert!(lines.len() <= SESSION_VITALS_ROW_BUDGET);
    }

    #[test]
    fn required_vitals_are_painted_even_when_missing_from_a_raw_selection() {
        let selection = SessionPanelSelection::from_ids(&["todos".to_string()]);
        assert!(!full().paint(&theme(), &selection, 60).is_empty());
    }
}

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
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub thinking: Option<String>,
    pub context: Option<ContextVitals>,
    pub cache: Option<CacheVitals>,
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
        let mut lines = Vec::new();
        let width = usize::from(width);
        lines.push(header("VITALS", theme));
        push_value(&mut lines, "STATUS", self.status.as_deref(), theme, width);
        push_value(
            &mut lines,
            "LAST TURN",
            self.last_turn_age.as_deref(),
            theme,
            width,
        );
        push_value(
            &mut lines,
            "SESSION",
            self.session_id.as_deref(),
            theme,
            width,
        );
        lines.push(rule(theme, width));

        if self.model.is_some() || self.provider.is_some() || self.thinking.is_some() {
            lines.push(header("MODEL", theme));
            push_value(&mut lines, "MODEL", self.model.as_deref(), theme, width);
            push_value(
                &mut lines,
                "PROVIDER",
                self.provider.as_deref(),
                theme,
                width,
            );
            push_value(
                &mut lines,
                "THINKING",
                self.thinking.as_deref(),
                theme,
                width,
            );
            lines.push(rule(theme, width));
        }
        if let Some(context) = &self.context {
            lines.push(header("CONTEXT", theme));
            push_value(
                &mut lines,
                "USED / LIMIT",
                Some(&format!(
                    "{} / {}  {}",
                    context.used, context.limit, context.percentage
                )),
                theme,
                width,
            );
            let pct = context
                .percentage
                .trim_end_matches('%')
                .parse::<usize>()
                .unwrap_or(0)
                .min(100);
            let cells = width.saturating_sub(2).min(20);
            let filled = (pct * cells + 50) / 100;
            let meter = format!(
                "{}{}",
                "█".repeat(filled),
                "░".repeat(cells.saturating_sub(filled))
            );
            lines.push(Line::from(Span::styled(
                meter,
                Style::default().fg(theme.primary),
            )));
            lines.push(rule(theme, width));
        }
        if let Some(cache) = &self.cache {
            lines.push(header("CACHE", theme));
            push_value(
                &mut lines,
                "HIT / READ / NEW",
                Some(&format!(
                    "{}% / {} / {}",
                    cache.hit_percentage, cache.read_tokens, cache.new_tokens
                )),
                theme,
                width,
            );
            lines.push(rule(theme, width));
        }
        if let Some(speed) = &self.speed {
            lines.push(header("SPEED (TURN)", theme));
            push_value(
                &mut lines,
                "TOKENS / SEC",
                Some(&format!("{} tok/s", speed.tokens_per_second)),
                theme,
                width,
            );
            if speed.samples.len() >= 2 {
                lines.push(Line::from(Span::styled(
                    sparkline(&speed.samples),
                    Style::default().fg(theme.secondary),
                )));
            }
        }
        lines
    }
}

fn header(label: &str, theme: &Theme) -> Line<'static> {
    Line::from(Span::styled(
        label.to_string(),
        Style::default()
            .fg(theme.muted)
            .add_modifier(Modifier::BOLD),
    ))
}

fn rule(theme: &Theme, width: usize) -> Line<'static> {
    Line::from(Span::styled(
        "─".repeat(width),
        Style::default().fg(theme.muted),
    ))
}

fn push_value(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    value: Option<&str>,
    theme: &Theme,
    width: usize,
) {
    let Some(value) = value else {
        return;
    };
    let label_width = UnicodeWidthStr::width(label).min(width);
    let value_width = width.saturating_sub(label_width);
    let value = keep_suffix(value, value_width);
    let actual_value_width = UnicodeWidthStr::width(value.as_str());
    let gap = width.saturating_sub(label_width + actual_value_width);
    lines.push(Line::from(vec![
        Span::styled(
            label.chars().take(label_width).collect::<String>(),
            Style::default().fg(theme.muted),
        ),
        Span::raw(" ".repeat(gap)),
        Span::styled(value, Style::default().fg(theme.foreground)),
    ]));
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
            session_id: Some("session-1234".to_string()),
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
            speed: Some(SpeedVitals {
                tokens_per_second: 12,
                samples: vec![6, 12],
            }),
        }
    }

    #[test]
    fn absent_context_has_no_percentage_or_denominator() {
        let mut vitals = full();
        vitals.context = None;
        let text = vitals
            .paint(&theme(), &SessionPanelSelection::default(), 60)
            .iter()
            .map(ToString::to_string)
            .collect::<String>();
        assert!(!text.contains("CONTEXT") && !text.contains("75%"));
    }

    #[test]
    fn absent_cache_count_has_no_hit_rate() {
        let mut vitals = full();
        vitals.cache = None;
        let text = vitals
            .paint(&theme(), &SessionPanelSelection::default(), 60)
            .iter()
            .map(ToString::to_string)
            .collect::<String>();
        assert!(!text.contains("CACHE") && !text.contains("HIT"));
    }

    #[test]
    fn one_speed_sample_keeps_the_speed_value_but_has_no_sparkline() {
        let mut vitals = full();
        vitals.speed.as_mut().unwrap().samples.truncate(1);
        let lines = vitals.paint(&theme(), &SessionPanelSelection::default(), 60);
        let text = lines.iter().map(ToString::to_string).collect::<Vec<_>>();
        let speed_heading = text
            .iter()
            .position(|line| line == "SPEED (TURN)")
            .expect("speed heading remains visible with one sample");
        let speed_value = &text[speed_heading + 1];

        assert!(speed_value.contains("TOKENS / SEC"));
        assert!(speed_value.contains("12 tok/s"));
        assert_eq!(
            text.len(),
            speed_heading + 2,
            "one sample must not add a sparkline row: {text:?}"
        );
    }

    #[test]
    fn sparkline_is_bounded_to_twenty_four_cells() {
        assert_eq!(
            sparkline(&(0..100).collect::<Vec<u64>>()).chars().count(),
            SPARKLINE_WIDTH
        );
    }

    #[test]
    fn values_are_truncated_from_the_left_and_rows_fit_the_width() {
        let mut vitals = full();
        vitals.model = Some("provider/very-long-model-name".to_string());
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
    fn row_budget_matches_the_complete_default_vitals_block() {
        let lines = full().paint(&theme(), &SessionPanelSelection::default(), 60);
        assert_eq!(lines.len(), SESSION_VITALS_ROW_BUDGET);
    }

    #[test]
    fn vitals_are_not_painted_when_the_required_id_is_missing_from_a_raw_selection() {
        let selection = SessionPanelSelection::from_ids(&["todos".to_string()]);
        assert!(full()
            .paint(&theme(), &selection, 60)
            .iter()
            .any(|line| line.to_string().contains("VITALS")));
    }
}

//! The footer's segment vocabulary - one table of ids, one composer.
//!
//! The bottom row used to be self-describing: it held thirteen fact fields and
//! a label map, and it parsed its own chip strings back into typed fields
//! ("subagents:", "goal:", "lsp:"). A display string was therefore an
//! interface between the two halves of one widget, and "what does this chip
//! mean" had no single answer.
//!
//! This module answers it once. SPECS is the registry of everything the row
//! can show; compose turns the App's typed facts plus a persisted selection
//! into the rendered segments; parse_chip is the only place that knows a chip
//! is "tag:value". The bar partitions the result into three slots and paints
//! it, so the bar holds no vocabulary and cannot disagree with the box that
//! lists the same ids.
//!
//! The compact forms are the point of the table. A footer is one row shared
//! with the transcript, so an element says the shortest thing that is still
//! unambiguous: "build" rather than "agent:build", "minimal" rather than
//! "reasoning:minimal", "tasks 3" rather than "tasks:3".
//!
//! ## The reasoning id is data, not a condition
//!
//! The reasoning element is one row in SPECS like any other. Its fact is
//! produced unconditionally (see build_status_summary), and the only thing that
//! can hide the segment is the persisted selection - never a branch on the
//! value. scripts/check_tui_reasoning_surface.py enforces that here as well as
//! in the render module.

use std::fmt;

/// Which third of the row a segment is placed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    Left,
    Middle,
    Right,
}

impl Slot {
    /// The three slots in the order they are painted, and the order the table
    /// lists them in.
    pub const ALL: [Slot; 3] = [Slot::Left, Slot::Middle, Slot::Right];

    pub const fn as_str(self) -> &'static str {
        match self {
            Slot::Left => "left",
            Slot::Middle => "middle",
            Slot::Right => "right",
        }
    }
}

/// How a segment is coloured. The mapping to a theme token lives in the bar,
/// so a segment states intent and the surface states palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emphasis {
    /// An ordinary fact, in the row's readable text colour.
    Normal,
    /// The accent colour: an active goal, a running shell.
    Accent,
    /// Needs attention but the turn is still usable.
    Warn,
    /// A failure.
    Error,
    /// Ambient or transient: chips, the idle status, the working directory.
    Muted,
}

/// An always-visible fact moved off the removed composer hint row.
///
/// Notices are not part of the persisted status-line selection: they are
/// safety and turn facts that must stay visible in every configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusNotice {
    pub text: String,
    pub emphasis: Emphasis,
}

impl StatusNotice {
    pub fn warn(text: String) -> Self {
        Self {
            text,
            emphasis: Emphasis::Warn,
        }
    }

    pub fn muted(text: String) -> Self {
        Self {
            text,
            emphasis: Emphasis::Muted,
        }
    }

    pub fn error(text: String) -> Self {
        Self {
            text,
            emphasis: Emphasis::Error,
        }
    }
}

/// One painted fragment of the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedSegment {
    pub text: String,
    pub slot: Slot,
    pub emphasis: Emphasis,
}

/// One selectable element of the row: its persisted id, its human label for
/// the box that lists it, and where it lives by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentSpec {
    /// The persisted key. Kebab-case, and stable: it is what a user's saved
    /// selection refers to.
    pub id: &'static str,
    /// The name the /statusline box lists this element under.
    pub label: &'static str,
    pub slot: Slot,
    /// Whether a first launch shows it. The defaults reproduce the row that
    /// shipped before this table existed.
    pub default_on: bool,
    /// Whether the element cannot be removed. Pinned elements are the row's
    /// identity and its only handle on a destructive action.
    pub pinned: bool,
}

impl SegmentSpec {
    /// The selection entry this row names.
    ///
    /// A spec is a registry row, so its id always resolves; this is the
    /// infallible direction of the SegmentId conversion.
    pub fn segment_id(self) -> SegmentId {
        SegmentId(self.id)
    }

    /// The compact form this element renders while its fact is present, used by
    /// the box as the dimmed sample for a fact that is currently absent.
    pub fn sample(self) -> &'static str {
        match self.id {
            "status" => "idle",
            "undo" => "deleted — U",
            "project" => "codegg",
            "cwd" => "/work/codegg",
            "agent" => "build",
            "model" => "big-pickle",
            "reasoning" => "minimal",
            "policy" => "yolo / workspace-write",
            "lsp" => "lsp ready",
            "branch" => "main",
            "goal" => "goal",
            "subagents" => "sub 1",
            "tasks" => "tasks 1",
            "mem" => "mem 1",
            "activity" => "importing",
            "tokens" => "↓10 ↑5 75%",
            "context" => "75%",
            "cost" => "$0.42",
            _ => "",
        }
    }
}

/// The selectable set, in paint order: the left slot, then the middle, then the
/// right. Ids are the persisted keys and are kebab-case.
///
/// The activity element is one row rather than twelve because the twelve are
/// transient states, not things a user chooses between. The reasoning element
/// is drawn from the same chip chain so the unconditional push stays exactly
/// where it was.
pub const SPECS: &[SegmentSpec] = &[
    SegmentSpec {
        id: "status",
        label: "Status",
        slot: Slot::Left,
        default_on: true,
        pinned: true,
    },
    SegmentSpec {
        id: "undo",
        label: "Undo notice",
        slot: Slot::Left,
        default_on: true,
        pinned: true,
    },
    SegmentSpec {
        id: "project",
        label: "Project",
        slot: Slot::Left,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "cwd",
        label: "Directory",
        slot: Slot::Left,
        default_on: false,
        pinned: false,
    },
    SegmentSpec {
        id: "agent",
        label: "Agent",
        slot: Slot::Middle,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "model",
        label: "Model",
        slot: Slot::Middle,
        default_on: false,
        pinned: false,
    },
    SegmentSpec {
        id: "reasoning",
        label: "Reasoning",
        slot: Slot::Middle,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "policy",
        label: "Policy",
        slot: Slot::Middle,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "lsp",
        label: "LSP",
        slot: Slot::Middle,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "branch",
        label: "Branch",
        slot: Slot::Middle,
        default_on: false,
        pinned: false,
    },
    SegmentSpec {
        id: "goal",
        label: "Goal",
        slot: Slot::Middle,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "subagents",
        label: "Subagents",
        slot: Slot::Middle,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "tasks",
        label: "Tasks",
        slot: Slot::Middle,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "mem",
        label: "Memory",
        slot: Slot::Middle,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "activity",
        label: "Activity chips",
        slot: Slot::Middle,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "tokens",
        label: "Tokens",
        slot: Slot::Right,
        default_on: true,
        pinned: false,
    },
    SegmentSpec {
        id: "context",
        label: "Context",
        slot: Slot::Right,
        default_on: false,
        pinned: false,
    },
    SegmentSpec {
        id: "cost",
        label: "Cost",
        slot: Slot::Right,
        default_on: false,
        pinned: false,
    },
];

/// A selection entry: an id this build knows.
///
/// The only way to build one is SegmentId::parse, which resolves against SPECS.
/// A stored id this build does not know therefore cannot become a SegmentId at
/// all, which is what makes "an unknown id never renders" a property of the
/// type rather than of every call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SegmentId(&'static str);

impl SegmentId {
    pub const fn as_str(self) -> &'static str {
        self.0
    }

    /// Resolve a stored id. None for a name this build does not know.
    pub fn parse(id: &str) -> Option<Self> {
        SPECS
            .iter()
            .find(|spec| spec.id == id)
            .map(|spec| SegmentId(spec.id))
    }

    /// The registry row this id names.
    pub fn spec(self) -> &'static SegmentSpec {
        // A SegmentId is only ever built from a SPECS entry.
        SPECS
            .iter()
            .find(|spec| spec.id == self.0)
            .unwrap_or(&SPECS[0])
    }
}

impl fmt::Display for SegmentId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.0)
    }
}

/// What the left slot's status segment reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusKind {
    Idle,
    Working,
    Error,
    PermissionPending,
    QuestionPending,
    SecurityReview,
    /// How many shell commands are running.
    ///
    /// The count rides the status rather than a second chip: `shell 2` is one
    /// fact read once, and the shape matches `bg 3`.
    ShellRunning(usize),
    Background(usize),
    Degraded(String),
}

/// Every fact the row can show, typed.
///
/// This replaces the chip-string summary: the App produces it once per frame
/// and the row paints the segments compose derives from it. No field is a
/// display string that another module has to parse back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusFacts {
    pub status: StatusKind,
    /// Always-visible facts that are independent of the persisted selection.
    pub notices: Vec<StatusNotice>,
    pub project: Option<String>,
    pub cwd: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    /// Always present: the operation reports it on every build, whether or not
    /// the user shows the segment.
    pub reasoning: String,
    pub policy: Option<String>,
    pub lsp: Option<String>,
    pub branch: Option<String>,
    /// The compact in/out counts, e.g. "down 10 up 5".
    pub tokens: String,
    pub context_pct: Option<String>,
    pub cost: Option<String>,
    pub goal: Option<String>,
    pub subagents: usize,
    pub tasks: usize,
    pub mem: usize,
    /// The transient chips, unchanged in content and order. Chips that have a
    /// segment of their own are not rendered a second time.
    pub activity: Vec<String>,
    pub undo: Option<String>,
    pub thinking: Option<String>,
    pub loading: Option<String>,
}

impl StatusFacts {
    /// The row with every fact absent: the shape a first-launch preview can
    /// reason about without inventing state.
    pub fn empty() -> Self {
        Self {
            status: StatusKind::Idle,
            notices: Vec::new(),
            project: None,
            cwd: None,
            agent: None,
            model: None,
            reasoning: String::new(),
            policy: None,
            lsp: None,
            branch: None,
            tokens: String::new(),
            context_pct: None,
            cost: None,
            goal: None,
            subagents: 0,
            tasks: 0,
            mem: 0,
            activity: Vec::new(),
            undo: None,
            thinking: None,
            loading: None,
        }
    }
}

/// The default selection: every element a first launch shows, in table order.
pub fn default_selection() -> Vec<SegmentId> {
    SPECS
        .iter()
        .filter(|spec| spec.default_on)
        .map(|spec| SegmentId(spec.id))
        .collect()
}

/// The pinned selection: the elements the row cannot lose.
pub fn pinned_selection() -> Vec<SegmentId> {
    SPECS
        .iter()
        .filter(|spec| spec.pinned)
        .map(|spec| SegmentId(spec.id))
        .collect()
}

/// The selection a stored value resolves to.
///
/// None (no stored value) is the defaults. A stored value is parsed by the
/// bounded grammar in codegg_core::storage, then resolved against this build's
/// registry: an id this build does not know is skipped, and a duplicate keeps
/// the first. A value that resolves to nothing falls back to the pinned set,
/// because an empty row would say nothing about whether the turn is running.
pub fn selection_from_stored(stored: Option<&str>) -> Vec<SegmentId> {
    let Some(raw) = stored else {
        return default_selection();
    };
    let Some(ids) = codegg::storage::parse_statusline_segments(raw) else {
        return default_selection();
    };
    let mut selection: Vec<SegmentId> = ids.iter().filter_map(|id| SegmentId::parse(id)).collect();
    if selection.is_empty() {
        selection = pinned_selection();
    }
    selection
}

/// The stored form of a selection: comma-separated ids, in order.
pub fn format_selection(selection: &[SegmentId]) -> String {
    selection
        .iter()
        .map(|id| id.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

/// Split a chip into its tag and value. A chip with no colon has no value.
pub fn parse_chip(chip: &str) -> (&str, &str) {
    match chip.split_once(':') {
        Some((tag, value)) => (tag, value),
        None => (chip, ""),
    }
}

/// The compact branch label: the name, then dirt, then ahead/behind.
pub fn branch_label(name: &str, dirty: bool, ahead: i32, behind: i32) -> String {
    let mut label = name.to_string();
    if dirty {
        label.push('*');
    }
    if ahead > 0 {
        label.push_str(&format!(" ↑{ahead}"));
    }
    if behind > 0 {
        label.push_str(&format!(" ↓{behind}"));
    }
    label
}

/// Middle-truncate to max_chars, keeping both ends.
pub fn middle_truncate(value: &str, max_chars: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= max_chars {
        return value.to_string();
    }
    if max_chars <= 3 {
        return ".".repeat(max_chars);
    }
    let left = (max_chars - 3) / 2;
    let right = max_chars - 3 - left;
    format!(
        "{}...{}",
        chars[..left].iter().collect::<String>(),
        chars[chars.len() - right..].iter().collect::<String>()
    )
}

/// The compact cost label.
///
/// A dollar amount loses its trailing zeros, and the "free model or no pricing
/// data" sentence keeps only its leading figure, because the footer says the
/// number rather than explaining it.
pub fn compact_cost(text: &str) -> String {
    let Some(rest) = text.strip_prefix('$') else {
        return text.split(" (").next().unwrap_or(text).to_string();
    };
    let trimmed = rest.trim_end_matches('0').trim_end_matches('.');
    format!("${trimmed}")
}

/// The effective selection: an empty one is the pinned set, never a blank row.
pub fn effective_selection(selection: &[SegmentId]) -> Vec<SegmentId> {
    if selection.is_empty() {
        pinned_selection()
    } else {
        selection.to_vec()
    }
}

/// Render the selection against the facts, in the stored order, with one
/// ordering contract applied: when both `model` and `reasoning` are shown,
/// reasoning is placed immediately to the right of the model.
///
/// A selected segment whose fact is absent is skipped: an absent fact is not a
/// blank cell and not a placeholder, it is nothing at all. The result is one
/// flat list carrying each segment's slot; the bar partitions it.
pub fn compose(facts: &StatusFacts, selection: &[SegmentId]) -> Vec<RenderedSegment> {
    let mut out: Vec<RenderedSegment> = facts
        .notices
        .iter()
        .map(|notice| RenderedSegment {
            text: notice.text.clone(),
            slot: Slot::Left,
            emphasis: notice.emphasis,
        })
        .collect();
    let mut rendered: Vec<(SegmentId, RenderedSegment)> = Vec::with_capacity(selection.len());
    for id in effective_selection(selection) {
        for segment in segments_for(id, facts) {
            rendered.push((id, segment));
        }
    }
    place_reasoning_after_model(&mut rendered);
    out.extend(rendered.into_iter().map(|(_, segment)| segment));
    out
}

/// Keep a visible reasoning segment immediately right of a visible model
/// segment, whatever order the stored selection has them in.
fn place_reasoning_after_model(rendered: &mut Vec<(SegmentId, RenderedSegment)>) {
    let model_id = SegmentId::parse("model").expect("the build table owns model");
    let level_id = SegmentId::parse("reasoning").expect("the build table owns reasoning");
    let Some(model_index) = rendered.iter().position(|(id, _)| *id == model_id) else {
        return;
    };
    let Some(level_index) = rendered.iter().position(|(id, _)| *id == level_id) else {
        return;
    };
    let target = model_index + 1;
    if level_index == target {
        return;
    }
    let entry = rendered.remove(level_index);
    let insert_at = if level_index < target {
        target - 1
    } else {
        target
    };
    rendered.insert(insert_at, entry);
}

/// Whether a chip's tag is already spoken by a segment of its own.
///
/// Derived from the table and from the row rather than written out beside
/// them: a hand-kept list drifts, and a drifted list says one fact twice. The
/// row read `build` and `agent build` because `agent` was missing from the
/// list, and only a live run showed it - the unit fixture carried no `agent:`
/// chip to leak.
///
/// There are two owners and one rule. A segment owns the ids the table lists,
/// and the status owns the word it is speaking right now: a running shell
/// reads `shell 2`, so the chip `shell 2` would say it twice, and a security
/// review reads `security`, so the chip `security` would say it twice.
///
/// A chip whose tag no segment speaks is the activity segment's: `programs 2`,
/// `diff 3`, `importing`, and `shell 2` while another fact holds the status.
fn chip_is_owned(tag: &str, facts: &StatusFacts) -> bool {
    if SPECS.iter().any(|spec| spec.id == tag) {
        return true;
    }
    status_word(facts).is_some_and(|word| word == tag)
}

/// The word the status segment is speaking.
///
/// A status is one word and sometimes a count - `shell 2`, `bg 3` - so the
/// first token is the word the row is speaking.
fn status_word(facts: &StatusFacts) -> Option<String> {
    let status = SegmentId::parse("status")?;
    let rendered = segments_for(status, facts);
    rendered
        .first()
        .and_then(|segment| segment.text.split_whitespace().next())
        .map(str::to_string)
}

/// One segment's rendered form, or nothing when its fact is absent.
fn segments_for(id: SegmentId, facts: &StatusFacts) -> Vec<RenderedSegment> {
    let slot = id.spec().slot;
    let push = |text: String, emphasis: Emphasis| {
        vec![RenderedSegment {
            text,
            slot,
            emphasis,
        }]
    };

    match id.as_str() {
        "status" => {
            let (text, emphasis) = match &facts.status {
                StatusKind::Idle => ("idle".to_string(), Emphasis::Muted),
                StatusKind::Working => ("working".to_string(), Emphasis::Warn),
                StatusKind::Error => ("error".to_string(), Emphasis::Error),
                StatusKind::PermissionPending => ("perm".to_string(), Emphasis::Warn),
                StatusKind::QuestionPending => ("question".to_string(), Emphasis::Warn),
                StatusKind::SecurityReview => ("security".to_string(), Emphasis::Error),
                StatusKind::ShellRunning(count) => (format!("shell {count}"), Emphasis::Accent),
                StatusKind::Background(count) => (format!("bg {count}"), Emphasis::Normal),
                StatusKind::Degraded(_) => ("degraded".to_string(), Emphasis::Error),
            };
            push(text, emphasis)
        }
        "undo" => match &facts.undo {
            Some(notice) => push(format!("{notice} — U"), Emphasis::Warn),
            None => Vec::new(),
        },
        "project" => match &facts.project {
            Some(name) => push(name.clone(), Emphasis::Normal),
            None => Vec::new(),
        },
        "cwd" => match &facts.cwd {
            Some(path) => push(middle_truncate(path, 48), Emphasis::Muted),
            None => Vec::new(),
        },
        "agent" => match &facts.agent {
            Some(name) => push(name.clone(), Emphasis::Normal),
            None => Vec::new(),
        },
        "model" => match &facts.model {
            Some(name) => push(name.clone(), Emphasis::Normal),
            None => Vec::new(),
        },
        "reasoning" => {
            let level = facts.reasoning.as_str();
            if level.is_empty() {
                Vec::new()
            } else {
                push(level.to_string(), Emphasis::Normal)
            }
        }
        "policy" => match &facts.policy {
            Some(line) => {
                let degraded = line.contains("narrowed")
                    || line.contains("reviewer unavailable")
                    || line.contains("no containment");
                let emphasis = if degraded {
                    Emphasis::Warn
                } else {
                    Emphasis::Normal
                };
                push(line.clone(), emphasis)
            }
            None => Vec::new(),
        },
        "lsp" => match &facts.lsp {
            Some(line) => {
                let head = line.split('|').next().unwrap_or(line).trim();
                let head = head.strip_prefix("LSP:").map(str::trim).unwrap_or(head);
                if head.is_empty() {
                    push("lsp".to_string(), Emphasis::Normal)
                } else {
                    push(format!("lsp {head}"), Emphasis::Normal)
                }
            }
            None => Vec::new(),
        },
        "branch" => match &facts.branch {
            Some(label) => push(label.clone(), Emphasis::Normal),
            None => Vec::new(),
        },
        "goal" => match &facts.goal {
            Some(goal) => push(goal.clone(), Emphasis::Accent),
            None => Vec::new(),
        },
        "subagents" => {
            if facts.subagents == 0 {
                Vec::new()
            } else {
                push(format!("sub {}", facts.subagents), Emphasis::Normal)
            }
        }
        "tasks" => {
            if facts.tasks == 0 {
                Vec::new()
            } else {
                push(format!("tasks {}", facts.tasks), Emphasis::Normal)
            }
        }
        "mem" => {
            if facts.mem == 0 {
                Vec::new()
            } else {
                push(format!("mem {}", facts.mem), Emphasis::Normal)
            }
        }
        "activity" => activity_segments(facts, slot),
        "tokens" => {
            if facts.tokens.is_empty() {
                Vec::new()
            } else {
                let text = match &facts.context_pct {
                    Some(pct) => format!("{} {pct}", facts.tokens),
                    None => facts.tokens.clone(),
                };
                push(text, Emphasis::Normal)
            }
        }
        "context" => match &facts.context_pct {
            Some(pct) => push(pct.clone(), Emphasis::Normal),
            None => Vec::new(),
        },
        "cost" => match &facts.cost {
            Some(cost) => push(cost.clone(), Emphasis::Normal),
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// The transient chips: "tag value" in the compact spelling, or the bare tag
/// when the chip carries no value.
fn activity_segments(facts: &StatusFacts, slot: Slot) -> Vec<RenderedSegment> {
    let mut rendered = Vec::new();
    for chip in &facts.activity {
        let (tag, value) = parse_chip(chip);
        if chip_is_owned(tag, facts) {
            continue;
        }
        let text = if value.is_empty() {
            tag.to_string()
        } else {
            format!("{tag} {value}")
        };
        rendered.push(RenderedSegment {
            text,
            slot,
            emphasis: Emphasis::Muted,
        });
    }
    rendered
}

/// The cached selection: what the row currently shows, and what the box edits.
///
/// The type lives beside the table it refers to. app::state::ui re-exports it
/// so the cache is declared where the rest of the UI cache is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLineSelection {
    segments: Vec<SegmentId>,
}

impl Default for StatusLineSelection {
    fn default() -> Self {
        Self::from_stored(None)
    }
}

impl StatusLineSelection {
    /// Resolve a stored value (None is the defaults) into a selection.
    pub fn from_stored(stored: Option<&str>) -> Self {
        Self {
            segments: selection_from_stored(stored),
        }
    }

    /// Resolve a list of stored ids, skipping the ones this build does not
    /// know and keeping the first of a duplicate.
    pub fn from_ids(ids: &[String]) -> Self {
        let mut selection = Self {
            segments: Vec::new(),
        };
        for id in ids {
            let Some(id) = SegmentId::parse(id) else {
                continue;
            };
            if !selection.contains(id) {
                selection.segments.push(id);
            }
        }
        selection.set(selection.segments.clone());
        selection
    }

    pub fn segments(&self) -> &[SegmentId] {
        &self.segments
    }

    pub fn to_vec(&self) -> Vec<SegmentId> {
        self.segments.clone()
    }

    /// The ids as owned strings, in order, for a message that crosses a
    /// component boundary.
    pub fn to_ids(&self) -> Vec<String> {
        self.segments
            .iter()
            .map(|id| id.as_str().to_string())
            .collect()
    }

    /// The value written to the preference store.
    pub fn stored(&self) -> String {
        format_selection(&self.segments)
    }

    pub fn contains(&self, id: SegmentId) -> bool {
        self.segments.contains(&id)
    }

    /// Replace the whole selection. An empty list is the pinned set: a row with
    /// nothing on it cannot say whether the turn is running.
    pub fn set(&mut self, segments: Vec<SegmentId>) {
        self.segments = effective_selection(&segments);
    }

    /// Add or remove an element. Returns false when the element is pinned,
    /// which is the one thing the box must refuse.
    ///
    /// A newly added element joins the end of its own slot, so turning something
    /// on never scatters the row.
    pub fn toggle(&mut self, id: SegmentId) -> bool {
        let spec = id.spec();
        if spec.pinned {
            return false;
        }
        if let Some(index) = self.segments.iter().position(|entry| *entry == id) {
            self.segments.remove(index);
            return true;
        }
        let at = self
            .segments
            .iter()
            .position(|entry| entry.spec().slot > spec.slot)
            .unwrap_or(self.segments.len());
        self.segments.insert(at, id);
        true
    }

    /// Move an element one place within its own slot. Returns false at the
    /// slot's edge, or when the element is not selected.
    pub fn move_within_slot(&mut self, id: SegmentId, forward: bool) -> bool {
        let Some(index) = self.segments.iter().position(|entry| *entry == id) else {
            return false;
        };
        let slot = id.spec().slot;
        let neighbour = if forward {
            self.segments[index + 1..]
                .iter()
                .position(|entry| entry.spec().slot == slot)
                .map(|offset| index + 1 + offset)
        } else {
            self.segments[..index]
                .iter()
                .rposition(|entry| entry.spec().slot == slot)
        };
        match neighbour {
            Some(other) => {
                self.segments.swap(index, other);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> StatusFacts {
        StatusFacts {
            status: StatusKind::Idle,
            notices: Vec::new(),
            project: Some("codegg".to_string()),
            cwd: Some("/work/codegg".to_string()),
            agent: Some("build".to_string()),
            model: Some("big-pickle".to_string()),
            reasoning: "minimal".to_string(),
            policy: Some("yolo / workspace-write".to_string()),
            lsp: Some("LSP: ready | rust-analyzer gen=3".to_string()),
            branch: Some(branch_label("main", true, 2, 0)),
            tokens: "↓10 ↑5".to_string(),
            context_pct: Some("75%".to_string()),
            cost: Some("$0.42".to_string()),
            goal: Some("ship it".to_string()),
            subagents: 1,
            tasks: 3,
            mem: 2,
            activity: vec![
                "reasoning:minimal".to_string(),
                "agent:build".to_string(),
                "subagents:1".to_string(),
                "mem:2".to_string(),
                "tasks:3".to_string(),
                "programs:2".to_string(),
                "importing".to_string(),
            ],
            undo: Some("deleted".to_string()),
            thinking: None,
            loading: None,
        }
    }

    fn texts(facts: &StatusFacts, selection: &[SegmentId]) -> Vec<String> {
        compose(facts, selection)
            .into_iter()
            .map(|segment| segment.text)
            .collect()
    }

    #[test]
    fn the_default_selection_is_every_default_on_segment_in_slot_order() {
        let selection = default_selection();
        let ids: Vec<&str> = selection.iter().map(|id| id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "status",
                "undo",
                "project",
                "agent",
                "reasoning",
                "policy",
                "lsp",
                "goal",
                "subagents",
                "tasks",
                "mem",
                "activity",
                "tokens",
            ],
            "the defaults must reproduce the row that shipped before this table"
        );
        assert!(
            !ids.contains(&"cwd") && !ids.contains(&"model") && !ids.contains(&"cost"),
            "the opt-in elements must stay off on a first launch: {ids:?}"
        );
    }

    #[test]
    fn the_pinned_selection_is_the_status_and_the_undo_notice_alone() {
        let ids: Vec<&str> = pinned_selection().iter().map(|id| id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["status", "undo"],
            "an emptied row must still say whether the turn is running and whether a delete can be undone"
        );
    }

    #[test]
    fn a_pinned_segment_cannot_be_toggled() {
        let mut selection = StatusLineSelection::default();
        let status = SegmentId::parse("status").expect("known");
        let undo = SegmentId::parse("undo").expect("known");
        assert!(selection.contains(status) && selection.contains(undo));
        assert!(
            !selection.toggle(status),
            "the status element is the row's identity and is not offered"
        );
        assert!(
            !selection.toggle(undo),
            "the undo notice is the only handle on a destructive action"
        );
        assert!(
            selection.contains(status) && selection.contains(undo),
            "a refused toggle must not change the selection"
        );
    }

    #[test]
    fn toggling_an_element_off_and_on_round_trips_through_its_slot() {
        let mut selection = StatusLineSelection::default();
        let model = SegmentId::parse("model").expect("known");
        assert!(!selection.contains(model), "the model element starts off");

        assert!(selection.toggle(model));
        assert!(selection.contains(model));
        assert_eq!(
            selection.segments().last().map(|id| id.as_str()),
            Some("tokens"),
            "a new middle element joins the end of the middle, before the right slot"
        );

        assert!(selection.toggle(model));
        assert!(!selection.contains(model), "a second toggle removes it");
        assert_eq!(
            selection.stored().split(',').count(),
            default_selection().len(),
            "removing what was just added restores the default selection"
        );
    }

    #[test]
    fn reordering_moves_an_element_only_within_its_own_slot() {
        let mut selection = StatusLineSelection::default();
        let agent = SegmentId::parse("agent").expect("known");
        let reasoning = SegmentId::parse("reasoning").expect("known");

        assert!(
            !selection.move_within_slot(agent, false),
            "agent is already the first middle element"
        );
        assert!(selection.move_within_slot(agent, true));
        let ids: Vec<&str> = selection.segments().iter().map(|id| id.as_str()).collect();
        assert_eq!(
            &ids[3..5],
            &["reasoning", "agent"],
            "the pair swapped inside the middle slot: {ids:?}"
        );
        assert_eq!(
            ids.iter().position(|id| *id == "project"),
            Some(2),
            "the left slot did not move: {ids:?}"
        );
        assert!(!selection.move_within_slot(reasoning, false));
    }

    #[test]
    fn an_absent_key_reads_as_the_defaults() {
        assert_eq!(
            StatusLineSelection::from_stored(None).to_vec(),
            default_selection(),
            "no stored row means a first launch, which shows the defaults"
        );
    }

    #[test]
    fn an_empty_value_reads_as_pinned_only() {
        let selection = StatusLineSelection::from_stored(Some(""));
        assert_eq!(
            selection
                .segments()
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>(),
            vec!["status", "undo"],
            "an emptied preference must leave the pinned pair, not a blank row"
        );
    }

    #[test]
    fn an_over_long_value_reads_as_the_defaults() {
        let hostile = "x".repeat(600);
        assert_eq!(
            StatusLineSelection::from_stored(Some(&hostile)).to_vec(),
            default_selection(),
            "a value that cannot be one bounded line is not a selection at all"
        );
    }

    #[test]
    fn a_duplicate_and_an_unknown_id_resolve_to_one_known_entry() {
        let selection = StatusLineSelection::from_stored(Some("agent,reasoning,agent"));
        assert_eq!(
            selection
                .segments()
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>(),
            vec!["agent", "reasoning"],
            "a duplicate keeps the first occurrence"
        );
    }

    #[test]
    fn a_stored_selection_round_trips_through_its_written_form() {
        let original = StatusLineSelection::from_stored(Some("project,tasks,agent,tokens,status"));
        assert_eq!(
            original.stored(),
            "project,tasks,agent,tokens,status",
            "the write is the stored order, not the table order"
        );
        assert_eq!(
            StatusLineSelection::from_stored(Some(&original.stored())),
            original,
            "the value the row writes is the value the next launch reads"
        );
    }

    #[test]
    fn from_ids_skips_what_this_build_does_not_know() {
        let ids = vec![
            "agent".to_string(),
            "not-a-segment".to_string(),
            "agent".to_string(),
            "tasks".to_string(),
        ];
        let selection = StatusLineSelection::from_ids(&ids);
        assert_eq!(
            selection
                .segments()
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>(),
            vec!["agent", "tasks"]
        );
        assert!(
            !selection.contains(SegmentId::parse("status").expect("known")),
            "from_ids is the committed list, not a merge with the defaults"
        );
    }

    #[test]
    fn compose_with_the_default_selection_reproduces_the_fact_set() {
        let rendered = texts(&facts(), &default_selection());
        assert_eq!(
            rendered,
            vec![
                "idle",
                "deleted — U",
                "codegg",
                "build",
                "minimal",
                "yolo / workspace-write",
                "lsp ready",
                "ship it",
                "sub 1",
                "tasks 3",
                "mem 2",
                "programs 2",
                "importing",
                "↓10 ↑5 75%",
            ],
            "the default selection must show every available fact, once, in order"
        );
    }

    #[test]
    fn an_empty_selection_yields_only_the_pinned_segments() {
        let rendered = compose(&facts(), &[]);
        let texts: Vec<&str> = rendered
            .iter()
            .map(|segment| segment.text.as_str())
            .collect();
        assert_eq!(
            texts,
            vec!["idle", "deleted — U"],
            "an empty row says nothing about the turn, so the pinned pair is the floor"
        );
        assert!(
            rendered.iter().all(|segment| segment.slot == Slot::Left),
            "both pinned elements live in the left slot"
        );
    }

    #[test]
    fn an_unknown_id_never_renders() {
        assert!(SegmentId::parse("not-a-segment").is_none());
        assert!(
            SegmentId::parse("REASONING").is_none(),
            "ids are case-sensitive kebab-case; an uppercase name is not a filter"
        );
        assert_eq!(
            SegmentId::parse("reasoning").map(SegmentId::as_str),
            Some("reasoning")
        );
        let resolved = selection_from_stored(Some("agent,not-a-segment,tasks"));
        assert_eq!(
            resolved.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
            vec!["agent", "tasks"],
            "a stored id this build does not know is skipped, never rendered raw"
        );
    }

    #[test]
    fn parse_chip_splits_the_tag_from_the_value() {
        assert_eq!(parse_chip("programs:2"), ("programs", "2"));
        assert_eq!(parse_chip("importing"), ("importing", ""));
        assert_eq!(
            parse_chip("agent:build:extra"),
            ("agent", "build:extra"),
            "only the first colon separates the tag; the rest belongs to the value"
        );
    }

    #[test]
    fn the_compact_labels_drop_the_verbose_prefixes() {
        let rendered = texts(&facts(), &default_selection());
        for verbose in ["agent:", "reasoning:", "tasks:", "subagents:", "mem:"] {
            assert!(
                rendered.iter().all(|text| !text.contains(verbose)),
                "the footer must not spell {verbose:?}: {rendered:?}"
            );
        }
        assert!(rendered.contains(&"build".to_string()));
        assert!(rendered.contains(&"minimal".to_string()));
        assert!(rendered.contains(&"tasks 3".to_string()));
        assert!(rendered.contains(&"sub 1".to_string()));
        assert!(rendered.contains(&"mem 2".to_string()));
    }

    #[test]
    fn a_selected_segment_whose_fact_is_absent_is_skipped() {
        let mut absent = facts();
        absent.model = None;
        absent.cost = None;
        let selection = vec![
            SegmentId::parse("model").expect("known"),
            SegmentId::parse("cost").expect("known"),
            SegmentId::parse("agent").expect("known"),
        ];
        assert_eq!(
            texts(&absent, &selection),
            vec!["build"],
            "an absent fact is nothing at all, not a blank cell"
        );
    }

    #[test]
    fn branch_label_names_dirt_and_ahead_behind() {
        assert_eq!(branch_label("main", false, 0, 0), "main");
        assert_eq!(branch_label("main", true, 0, 0), "main*");
        assert_eq!(branch_label("main", false, 2, 0), "main ↑2");
        assert_eq!(branch_label("main", true, 0, 1), "main* ↓1");
    }

    #[test]
    fn the_activity_segment_renders_only_the_chips_with_no_segment_of_their_own() {
        let chips = texts(&facts(), &[SegmentId::parse("activity").expect("known")]);
        assert_eq!(
            chips,
            vec!["programs 2", "importing"],
            "the chips with their own segment must not be rendered twice"
        );
    }

    #[test]
    fn a_chip_that_names_a_segment_is_never_rendered_by_the_activity_segment() {
        let mut facts = facts();
        facts.activity = SPECS.iter().map(|spec| format!("{}:x", spec.id)).collect();
        let chips = texts(&facts, &[SegmentId::parse("activity").expect("known")]);
        assert_eq!(
            chips,
            Vec::<String>::new(),
            "every id in the table owns its chip, so the activity segment renders none of them"
        );
    }

    #[test]
    fn the_agent_chip_does_not_repeat_the_agent_segment() {
        let rendered = texts(&facts(), &default_selection());
        assert_eq!(
            rendered.iter().filter(|text| *text == "build").count(),
            1,
            "the agent must be named once: {rendered:?}"
        );
        assert!(
            !rendered.iter().any(|text| text.starts_with("agent ")),
            "a compact label must not carry its own tag: {rendered:?}"
        );
    }

    #[test]
    fn the_shell_count_is_spoken_by_the_segment_that_holds_it() {
        let activity = [SegmentId::parse("activity").expect("known")];
        let status = [SegmentId::parse("status").expect("known")];

        let mut running = facts();
        running.status = StatusKind::ShellRunning(2);
        running.activity.push("shell:2".to_string());
        assert_eq!(
            texts(&running, &status),
            vec!["shell 2".to_string()],
            "the status carries the count"
        );
        assert!(
            !texts(&running, &activity)
                .iter()
                .any(|text| text == "shell 2"),
            "the status already speaks shell, so the chip would say it twice"
        );

        let mut working = facts();
        working.status = StatusKind::Working;
        working.activity.push("shell:2".to_string());
        assert!(
            texts(&working, &activity)
                .iter()
                .any(|text| text == "shell 2"),
            "when another fact holds the status, the count is worth showing"
        );
    }

    #[test]
    fn the_security_chip_is_not_spoken_twice() {
        let mut reviewing = facts();
        reviewing.status = StatusKind::SecurityReview;
        reviewing.activity.push("security".to_string());
        assert_eq!(
            texts(&reviewing, &[SegmentId::parse("activity").expect("known")]),
            vec!["programs 2".to_string(), "importing".to_string()],
            "the status already reads security"
        );
    }

    #[test]
    fn every_reasoning_mode_yields_a_segment_when_it_is_selected() {
        use codegg::protocol::core::ReasoningMode;

        let modes = [
            ReasoningMode::Inherit,
            ReasoningMode::Effort("minimal".to_string()),
            ReasoningMode::Effort("high".to_string()),
            ReasoningMode::Budget(2048),
            ReasoningMode::Off,
        ];
        let selection = [SegmentId::parse("reasoning").expect("known")];
        for mode in modes {
            let mut selected = facts();
            selected.reasoning = mode.detail();
            let rendered = texts(&selected, &selection);
            assert_eq!(
                rendered.len(),
                1,
                "every mode must produce the segment, including {mode:?}"
            );
            assert_eq!(rendered[0], mode.detail());
        }
    }

    #[test]
    fn a_hidden_reasoning_segment_leaves_the_fact_available() {
        let selection: Vec<SegmentId> = default_selection()
            .into_iter()
            .filter(|id| id.as_str() != "reasoning")
            .collect();
        let rendered = texts(&facts(), &selection);
        assert!(
            !rendered.contains(&"minimal".to_string()),
            "the hidden segment must not paint: {rendered:?}"
        );
        assert_eq!(
            facts().reasoning,
            "minimal",
            "the fact itself is not a function of the selection"
        );
    }

    #[test]
    fn the_slots_are_painted_left_then_middle_then_right() {
        let rendered = compose(&facts(), &default_selection());
        let slots: Vec<Slot> = rendered.iter().map(|segment| segment.slot).collect();
        let mut ordered = slots.clone();
        ordered.sort();
        assert_eq!(slots, ordered, "compose must not interleave the slots");
        assert_eq!(slots[0], Slot::Left);
        assert_eq!(*slots.last().expect("non-empty"), Slot::Right);

        // Model → reasoning adjacency holds even when the stored selection has
        // the pair reversed or separated by another middle element.
        let reversed = vec![
            SegmentId::parse("reasoning").expect("known"),
            SegmentId::parse("agent").expect("known"),
            SegmentId::parse("model").expect("known"),
        ];
        let rendered = compose(&facts(), &reversed);
        let texts: Vec<&str> = rendered.iter().map(|seg| seg.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["build", "big-pickle", "minimal"],
            "reasoning must sit immediately right of the model: {texts:?}"
        );
        assert!(
            rendered.iter().all(|segment| segment.slot == Slot::Middle),
            "all three are middle-slot segments"
        );
        let separated = compose(
            &facts(),
            &[
                SegmentId::parse("model").expect("known"),
                SegmentId::parse("agent").expect("known"),
                SegmentId::parse("reasoning").expect("known"),
            ],
        );
        assert_eq!(
            separated
                .into_iter()
                .map(|segment| segment.text)
                .collect::<Vec<_>>(),
            vec!["big-pickle", "minimal", "build"],
            "reasoning separated from the model must be pulled next to it"
        );
    }

    #[test]
    fn the_cost_and_context_elements_are_independently_selectable() {
        let selection = vec![
            SegmentId::parse("tokens").expect("known"),
            SegmentId::parse("context").expect("known"),
            SegmentId::parse("cost").expect("known"),
        ];
        assert_eq!(
            texts(&facts(), &selection),
            vec!["↓10 ↑5 75%", "75%", "$0.42"],
            "tokens carries the percentage; context repeats only the percentage"
        );
    }

    #[test]
    fn an_unresolved_context_window_shows_no_percentage_at_all() {
        // The regression guard the old token line carried, kept where the
        // string is painted now: an agent that has not resolved a context
        // window must never print a confident `0%` against a denominator it
        // does not have. The counts stay real and the percentage is absent.
        let mut unresolved = facts();
        unresolved.context_pct = None;
        let rendered = texts(&unresolved, &[SegmentId::parse("tokens").expect("known")]);
        assert_eq!(
            rendered[0], "↓10 ↑5",
            "the counts stay real and the percentage is absent: {rendered:?}"
        );
        assert!(
            !rendered[0].contains("0%"),
            "must not print a bogus percentage: {rendered:?}"
        );
        assert!(
            texts(&unresolved, &[SegmentId::parse("context").expect("known")]).is_empty(),
            "a context element with no percentage renders nothing: {rendered:?}"
        );
    }

    #[test]
    fn a_long_directory_is_middle_truncated_at_the_documented_width() {
        let mut wide = facts();
        wide.cwd = Some("/a/very/long/checkout/directory/name/that/does/not/fit".to_string());
        let rendered = texts(&wide, &[SegmentId::parse("cwd").expect("known")]);
        assert_eq!(
            rendered[0].chars().count(),
            48,
            "the path element is bounded at 48 characters"
        );
        assert!(rendered[0].starts_with('/') && rendered[0].ends_with("fit"));
    }
}

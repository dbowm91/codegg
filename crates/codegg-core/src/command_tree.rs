//! Immutable command-tree projection and typed-input resolver.
//!
//! The tree is derived once from the daemon-owned command catalog and holds
//! no command definitions of its own.

use std::cmp::Ordering;
use std::sync::OnceLock;

use crate::command_catalog::{
    the_catalog, ArgumentSource, CommandCapability, CommandCatalog, CommandDescriptor, CommandForm,
    CommandKind,
};

/// One node in the catalog's command/form path projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// The command name at the top level, or one path segment below it.
    pub segment: &'static str,
    /// The catalog's stable identity for the command containing this node.
    pub command_id: &'static str,
    /// The full form path represented by this node; empty at the command itself.
    pub form: &'static str,
    /// One-line discovery summary for this form.
    pub summary: &'static str,
    /// The kind declared by this form, or the command kind for synthetic parents.
    pub kind: CommandKind,
    /// The capability declared by this form; never inherited from a parent.
    pub capability: Option<CommandCapability>,
    /// Argument information for an exact form.
    pub argument_hint: &'static str,
    /// Whether an exact form requires an argument.
    pub argument_required: bool,
    /// The declared source of an exact form's argument values, when the
    /// catalog names one instead of the values themselves (ADR-0077).
    pub argument_source: Option<ArgumentSource>,
    /// The next path level.
    pub children: Vec<Node>,
    declared_form: bool,
}

impl Node {
    /// Whether this node is a declared form of its own command.
    pub fn declares_form(&self) -> bool {
        self.declared_form
    }
}

/// The result of resolving a typed slash-command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// A declared form was selected; argument begins at the first token not
    /// consumed by a declared form path.
    Exact {
        command_id: &'static str,
        form: &'static str,
        argument: String,
        summary: &'static str,
        kind: CommandKind,
        capability: Option<CommandCapability>,
        argument_hint: &'static str,
        argument_required: bool,
        /// The declared source of this form's argument values, when the
        /// catalog names one.
        argument_source: Option<ArgumentSource>,
    },
    /// The input ends at or partially types a path level. Level is zero for
    /// top-level commands, one for their first form segment, and so on.
    Prefix { candidates: Vec<Node>, level: usize },
    /// No catalog command or form path matches the input.
    Unknown,
}

static COMMAND_TREE: OnceLock<Vec<Node>> = OnceLock::new();

fn tree() -> &'static [Node] {
    COMMAND_TREE
        .get_or_init(|| build_tree(the_catalog()))
        .as_slice()
}

/// The visible top-level commands, in deterministic alphabetical order.
pub fn top_level() -> &'static [Node] {
    tree()
}

/// Return the next level below path for a command, or an empty slice when the
/// command or path is not in the catalog; an empty path returns the first form.
pub fn children_of(command_id: &str, path: &str) -> &'static [Node] {
    static EMPTY: [Node; 0] = [];
    let Some(mut node) = tree().iter().find(|node| node.command_id == command_id) else {
        return &EMPTY;
    };
    for segment in path.split_whitespace() {
        let Some(child) = node
            .children
            .iter()
            .find(|child| child.segment.eq_ignore_ascii_case(segment))
        else {
            return &EMPTY;
        };
        node = child;
    }
    &node.children
}

/// Resolve a slash-command line using canonical names, aliases, and declared
/// form paths. Unknown command or form paths return Resolution::Unknown.
pub fn resolve(input: &str) -> Resolution {
    resolve_in(the_catalog(), tree(), input)
}

fn build_tree(catalog: &CommandCatalog) -> Vec<Node> {
    let mut roots = Vec::with_capacity(catalog.commands.len());
    for command in catalog.commands {
        let default_form = command
            .forms
            .iter()
            .find(|form| form.form.trim().is_empty());
        let mut root = Node {
            segment: command.name,
            command_id: command.command_id,
            form: default_form.map_or("", |form| form.form),
            summary: default_form.map_or("", |form| form.summary),
            kind: default_form.map_or(command.kind, |form| form.kind),
            capability: default_form.and_then(|form| form.capability),
            argument_hint: default_form.map_or("", |form| form.argument_hint),
            argument_required: default_form.is_some_and(|form| form.argument_required),
            argument_source: default_form.and_then(|form| form.argument_source),
            children: Vec::new(),
            declared_form: default_form.is_some(),
        };
        for form in command.forms {
            if !form.form.trim().is_empty() {
                insert_form_path(&mut root, command, form);
            }
        }
        sort_nodes(&mut root.children);
        roots.push(root);
    }
    roots.sort_by(|left, right| segment_order(left.segment, right.segment));
    roots
}

fn insert_form_path(root: &mut Node, command: &CommandDescriptor, form: &CommandForm) {
    let path: &'static str = form.form;
    let segments = token_spans(path);
    let mut current = root;
    for (index, token) in segments.iter().enumerate() {
        let child_index = current
            .children
            .iter()
            .position(|child| child.segment.eq_ignore_ascii_case(token.value));
        let child_index = child_index.unwrap_or_else(|| {
            let prefix = path[..token.end].trim();
            current.children.push(Node {
                segment: token.value,
                command_id: command.command_id,
                form: prefix,
                summary: "",
                kind: command.kind,
                capability: None,
                argument_hint: "",
                argument_required: false,
                argument_source: None,
                children: Vec::new(),
                declared_form: false,
            });
            current.children.len() - 1
        });
        current = &mut current.children[child_index];
        if index + 1 == segments.len() {
            current.form = form.form;
            current.summary = form.summary;
            current.kind = form.kind;
            current.capability = form.capability;
            current.argument_hint = form.argument_hint;
            current.argument_required = form.argument_required;
            current.argument_source = form.argument_source;
            current.declared_form = true;
        }
    }
}

fn sort_nodes(nodes: &mut [Node]) {
    nodes.sort_by(|left, right| segment_order(left.segment, right.segment));
    for node in nodes {
        sort_nodes(&mut node.children);
    }
}

fn segment_order(left: &str, right: &str) -> Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| left.cmp(right))
}

#[derive(Clone, Copy)]
struct TokenSpan<'a> {
    value: &'a str,
    start: usize,
    end: usize,
}

fn token_spans(input: &str) -> Vec<TokenSpan<'_>> {
    let mut spans = Vec::new();
    let mut start = None;
    for (index, character) in input.char_indices() {
        if character.is_whitespace() {
            if let Some(token_start) = start.take() {
                spans.push(TokenSpan {
                    value: &input[token_start..index],
                    start: token_start,
                    end: index,
                });
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(token_start) = start {
        spans.push(TokenSpan {
            value: &input[token_start..],
            start: token_start,
            end: input.len(),
        });
    }
    spans
}

fn unprefixed(token: &str) -> &str {
    token.strip_prefix('/').unwrap_or(token)
}

fn name_matches(token: &str, name: &str) -> bool {
    unprefixed(token).eq_ignore_ascii_case(unprefixed(name))
}

fn name_starts_with(name: &str, prefix: &str) -> bool {
    unprefixed(name)
        .get(..unprefixed(prefix).len())
        .is_some_and(|start| start.eq_ignore_ascii_case(unprefixed(prefix)))
}

fn command_matches(command: &CommandDescriptor, token: &str) -> bool {
    name_matches(token, command.name)
        || command
            .aliases
            .iter()
            .any(|alias| name_matches(token, alias))
}

fn command_starts_with(command: &CommandDescriptor, prefix: &str) -> bool {
    name_starts_with(command.name, prefix)
}

fn resolve_in(catalog: &CommandCatalog, roots: &[Node], input: &str) -> Resolution {
    let tokens = token_spans(input);
    if tokens.is_empty() {
        return Resolution::Prefix {
            candidates: roots.to_vec(),
            level: 0,
        };
    }
    let command_token = tokens[0].value;
    let command = catalog
        .commands
        .iter()
        .find(|command| command_matches(command, command_token));
    let Some(command) = command else {
        let candidates = catalog
            .commands
            .iter()
            .filter(|command| command_starts_with(command, command_token))
            .filter_map(|command| {
                roots
                    .iter()
                    .find(|node| node.command_id == command.command_id)
            })
            .cloned()
            .collect::<Vec<_>>();
        return if candidates.is_empty() {
            Resolution::Unknown
        } else {
            Resolution::Prefix {
                candidates,
                level: 0,
            }
        };
    };
    let Some(root) = roots
        .iter()
        .find(|node| node.command_id == command.command_id)
    else {
        return Resolution::Unknown;
    };

    let trailing_space = input.chars().last().is_some_and(char::is_whitespace);
    if tokens.len() == 1 {
        if trailing_space && !root.children.is_empty() {
            return Resolution::Prefix {
                candidates: root.children.clone(),
                level: 1,
            };
        }
        return if root.declared_form {
            exact(root, String::new())
        } else if root.children.is_empty() {
            Resolution::Unknown
        } else {
            Resolution::Prefix {
                candidates: root.children.clone(),
                level: 1,
            }
        };
    }

    let mut current = root;
    let mut depth = 0;
    for token in tokens.iter().skip(1) {
        if let Some(child) = current
            .children
            .iter()
            .find(|child| child.segment.eq_ignore_ascii_case(token.value))
        {
            current = child;
            depth += 1;
            continue;
        }
        let candidates = current
            .children
            .iter()
            .filter(|child| name_starts_with(child.segment, token.value))
            .cloned()
            .collect::<Vec<_>>();
        if !candidates.is_empty() {
            return Resolution::Prefix {
                candidates,
                level: depth + 1,
            };
        }
        // A declared form takes the rest of the line as its argument when it
        // requires one, when it has no child for the token to be, **and when
        // it declares where its values come from**. That last arm is what
        // makes `/worktree <name>` reach the form once the form has a `new`
        // child of its own: a worktree name is never a catalog path segment,
        // so without it the name would resolve to `Unknown` and the form
        // would be reachable only while it had no children at all.
        if current.declared_form
            && (current.children.is_empty()
                || current.argument_required
                || current.argument_source.is_some())
        {
            return exact(current, input[token.start..].trim().to_owned());
        }
        return Resolution::Unknown;
    }

    if trailing_space && !current.children.is_empty() {
        return Resolution::Prefix {
            candidates: current.children.clone(),
            level: depth + 1,
        };
    }
    if current.declared_form {
        exact(current, String::new())
    } else if current.children.is_empty() {
        Resolution::Unknown
    } else {
        Resolution::Prefix {
            candidates: current.children.clone(),
            level: depth + 1,
        }
    }
}

fn exact(node: &Node, argument: String) -> Resolution {
    Resolution::Exact {
        command_id: node.command_id,
        form: node.form,
        argument,
        summary: node.summary,
        kind: node.kind,
        capability: node.capability,
        argument_hint: node.argument_hint,
        argument_required: node.argument_required,
        argument_source: node.argument_source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_catalog::{catalog_forms, CommandCategory, CommandDomain};

    static FIXTURE_FORMS: &[CommandForm] = &[
        CommandForm {
            form: "preview",
            kind: CommandKind::FrontendEffect,
            argument_hint: "",
            argument_required: false,
            summary: "Preview",
            capability: None,
            argument_source: None,
        },
        CommandForm {
            form: "preview apply",
            kind: CommandKind::DaemonEffect,
            argument_hint: "<id>",
            argument_required: true,
            summary: "Apply preview",
            capability: Some(CommandCapability::CommandExecute),
            argument_source: None,
        },
        CommandForm {
            form: "alpha",
            kind: CommandKind::FrontendEffect,
            argument_hint: "",
            argument_required: false,
            ..CommandForm::DEFAULT
        },
        CommandForm {
            form: "zeta",
            kind: CommandKind::FrontendEffect,
            argument_hint: "",
            argument_required: false,
            ..CommandForm::DEFAULT
        },
    ];
    static FIXTURE_COMMANDS: &[CommandDescriptor] = &[CommandDescriptor {
        command_id: "fixture",
        name: "/fixture",
        aliases: &["/f"],
        description: "Fixture command",
        category: CommandCategory::System,
        domain: CommandDomain::System,
        kind: CommandKind::DaemonEffect,
        capability: Some(CommandCapability::CommandExecute),
        forms: FIXTURE_FORMS,
    }];
    static FIXTURE_CATALOG: CommandCatalog = CommandCatalog {
        version: 1,
        commands: FIXTURE_COMMANDS,
    };

    #[test]
    fn level_zero_candidates_equal_catalog_command_names() {
        let Resolution::Prefix { candidates, level } = resolve("/") else {
            panic!("a bare slash lists level-zero commands");
        };
        assert_eq!(level, 0);

        let candidate_names = candidates
            .iter()
            .map(|node| node.segment)
            .collect::<Vec<_>>();
        let catalog_names = the_catalog()
            .commands
            .iter()
            .map(|command| command.name)
            .collect::<Vec<_>>();
        assert_eq!(candidate_names, catalog_names);
        assert!(
            candidates
                .iter()
                .any(|node| node.command_id == "snippet" && node.segment == "/snippet"),
            "the level-zero tree includes the catalog's /snippet command"
        );
        assert_eq!(top_level().len(), catalog_names.len());

        for command in the_catalog().commands {
            assert_eq!(
                candidates
                    .iter()
                    .filter(|node| node.command_id == command.command_id)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn a_titled_argument_reaches_the_form_that_declares_its_source() {
        // A snippet title is not a catalog path segment, so the resolver has
        // to hand the rest of the line to the form that declares a source.
        let Resolution::Exact {
            command_id,
            argument,
            argument_source,
            ..
        } = resolve("/snippet weekly report")
        else {
            panic!("a titled snippet argument resolves exactly");
        };
        assert_eq!(command_id, "snippet");
        assert_eq!(argument, "weekly report");
        assert_eq!(
            argument_source,
            Some(crate::command_catalog::ArgumentSource::SnippetTitles)
        );
    }

    #[test]
    fn parent_trailing_space_resolves_to_level_one_children() {
        let Resolution::Prefix { candidates, level } = resolve("/lsp ") else {
            panic!("a parent followed by a space lists its children");
        };
        assert_eq!(level, 1);
        assert_eq!(candidates.as_slice(), children_of("lsp", ""));
        assert!(!candidates.is_empty());
    }

    #[test]
    fn default_forms_are_empty_and_unspaced() {
        for command in the_catalog().commands {
            for form in command
                .forms
                .iter()
                .filter(|form| form.form.trim().is_empty())
            {
                assert_eq!(
                    form.form, "",
                    "default form for {} must be empty, not whitespace",
                    command.name
                );
            }
        }
    }

    #[test]
    fn level_zero_ordering_is_alphabetical_and_stable() {
        let names = || {
            top_level()
                .iter()
                .map(|node| node.segment)
                .collect::<Vec<_>>()
        };

        let first = names();
        let second = names();
        assert_eq!(first, second);
        assert!(first
            .windows(2)
            .all(|pair| segment_order(pair[0], pair[1]) != Ordering::Greater));
    }

    #[test]
    fn tree_sorts_children_and_preserves_nested_path_data() {
        let tree = build_tree(&FIXTURE_CATALOG);
        let root = &tree[0];
        assert_eq!(root.segment, "/fixture");
        assert_eq!(
            root.children
                .iter()
                .map(|node| node.segment)
                .collect::<Vec<_>>(),
            ["alpha", "preview", "zeta"]
        );
        let preview = &root.children[1];
        assert_eq!(preview.form, "preview");
        assert_eq!(preview.summary, "Preview");
        assert_eq!(preview.children[0].segment, "apply");
        assert_eq!(preview.children[0].form, "preview apply");
        assert_eq!(
            preview.children[0].capability,
            Some(CommandCapability::CommandExecute)
        );
    }

    #[test]
    fn empty_catalog_builds_an_empty_tree() {
        let catalog = CommandCatalog {
            version: 1,
            commands: &[],
        };
        assert!(build_tree(&catalog).is_empty());
    }

    #[test]
    fn children_of_returns_only_the_requested_level() {
        assert!(!children_of("agents", "").is_empty());
        assert!(children_of("agents", "show").is_empty());
        assert!(children_of("not-a-command", "").is_empty());
        assert!(children_of("agents", "not-a-form").is_empty());
    }

    #[test]
    fn resolver_handles_exact_prefix_unknown_and_arguments() {
        assert!(matches!(
            resolve("/edit undo"),
            Resolution::Exact {
                command_id: "edit",
                form: "undo",
                ..
            }
        ));
        assert!(matches!(
            resolve("/q"),
            Resolution::Exact {
                command_id: "exit",
                ..
            }
        ));
        assert!(matches!(
            resolve("/agents sho"),
            Resolution::Prefix { candidates, level: 1 }
                if candidates.iter().any(|node| node.segment == "show")
        ));
        assert!(matches!(resolve("/not-a-command"), Resolution::Unknown));
        assert!(matches!(resolve("/agents not-a-form"), Resolution::Unknown));
        assert!(matches!(
            resolve("/tool backends"),
            Resolution::Exact {
                command_id: "tool",
                form: "backends",
                ..
            }
        ));
        assert!(matches!(
            resolve("/agents "),
            Resolution::Prefix { candidates, level: 1 } if !candidates.is_empty()
        ));
    }

    /// Each retired spelling reaches no command. The eight that are not
    /// a prefix of a surviving name are `Unknown`; `/agent` and `/task` are
    /// proper prefixes of `/agents` and `/tasks`, so they narrow to the
    /// surviving parent and dispatch nothing — no catalog identity answers
    /// either one.
    #[test]
    fn the_ten_retired_spellings_reach_no_command() {
        for spelling in [
            "/tests",
            "/thinking",
            "/toggle-thinking",
            "/task-del",
            "/task-view",
            "/edit-undo",
            "/edit-reapply",
            "/edit-checkpoints",
            "/checkpoints",
            "/history",
            "/tool-backends",
            "/tools",
            "/backends",
            "/tool-contracts",
        ] {
            assert!(
                matches!(resolve(spelling), Resolution::Unknown),
                "{spelling} is retired"
            );
        }

        for (spelling, survivor, command_id) in [
            ("/agent", "/agents", "agents"),
            ("/task", "/tasks", "tasks"),
        ] {
            let Resolution::Prefix { candidates, level } = resolve(spelling) else {
                panic!("{spelling} is a prefix of {survivor}, not an unknown command");
            };
            assert_eq!(level, 0, "{spelling} narrows at the top level");
            assert_eq!(
                candidates
                    .iter()
                    .map(|node| node.command_id)
                    .collect::<Vec<_>>(),
                vec![command_id],
                "{spelling} names no identity of its own; it only narrows to {survivor}"
            );
        }
    }

    #[test]
    fn resolver_takes_the_longest_declared_path_and_its_capability() {
        let tree = build_tree(&FIXTURE_CATALOG);
        assert!(matches!(
            resolve_in(&FIXTURE_CATALOG, &tree, "/f preview"),
            Resolution::Exact {
                form: "preview",
                capability: None,
                ..
            }
        ));
        assert!(matches!(
            resolve_in(&FIXTURE_CATALOG, &tree, "/fixture preview a"),
            Resolution::Prefix { candidates, level: 2 }
                if candidates.len() == 1 && candidates[0].segment == "apply"
        ));
        assert!(matches!(
            resolve_in(&FIXTURE_CATALOG, &tree, "/fixture preview apply 42"),
            Resolution::Exact {
                form: "preview apply",
                argument,
                capability: Some(CommandCapability::CommandExecute),
                ..
            } if argument == "42"
        ));
        assert!(matches!(
            resolve_in(&FIXTURE_CATALOG, &tree, "/fixture unknown"),
            Resolution::Unknown
        ));
    }

    /// `/worktree` declares where its argument values come from, so a name
    /// that is not a catalog path still reaches the form, and the bare
    /// spelling still resolves to the form itself (ADR-0077).
    #[test]
    fn the_worktree_form_resolves_bare_and_by_name() {
        assert!(matches!(
            resolve("/worktree"),
            Resolution::Exact {
                command_id: "worktree",
                form: "",
                argument,
                argument_required: false,
                argument_source: Some(ArgumentSource::WorktreeNames),
                ..
            } if argument.is_empty()
        ));
        assert!(matches!(
            resolve("/worktree feature-x"),
            Resolution::Exact {
                command_id: "worktree",
                form: "",
                argument,
                ..
            } if argument == "feature-x"
        ));
        // The `new` form is a path segment: it wins over a name, and it takes
        // the rest of the line as the name the user chose.
        assert!(matches!(
            resolve("/worktree new"),
            Resolution::Exact { form: "new", argument, .. } if argument.is_empty()
        ));
        assert!(matches!(
            resolve("/worktree new mine"),
            Resolution::Exact { form: "new", argument, .. } if argument == "mine"
        ));
        // A name that merely begins with the subcommand is still a name.
        assert!(matches!(
            resolve("/worktree new-feature"),
            Resolution::Exact { form: "", argument, .. } if argument == "new-feature"
        ));
        // And the listing the user types into has the subcommand as its row.
        assert_eq!(
            children_of("worktree", "")
                .iter()
                .map(|node| node.segment)
                .collect::<Vec<_>>(),
            vec!["new"]
        );
    }

    /// A declared source outlives the form gaining a child of its own.
    ///
    /// `/worktree` gains a `new` child in the next milestone. Without the
    /// source arm in the resolver, that single child makes every worktree
    /// name answer `Unknown`, because a name is never a path segment and the
    /// only remaining arm required the form to have no children at all.
    #[test]
    fn a_declared_source_keeps_its_names_reachable_beside_a_declared_child() {
        static FORMS: &[CommandForm] = &[
            CommandForm {
                form: "",
                kind: CommandKind::FrontendEffect,
                argument_hint: "<name>",
                summary: "Switch to a worktree",
                argument_source: Some(ArgumentSource::WorktreeNames),
                ..CommandForm::DEFAULT
            },
            CommandForm {
                form: "new",
                kind: CommandKind::FrontendEffect,
                argument_hint: "<name>",
                summary: "Create a worktree",
                ..CommandForm::DEFAULT
            },
        ];
        let commands: &'static [CommandDescriptor] = Box::leak(Box::new([CommandDescriptor {
            forms: FORMS,
            ..FIXTURE_COMMANDS[0]
        }]));
        let catalog: &'static CommandCatalog = Box::leak(Box::new(CommandCatalog {
            version: 1,
            commands,
        }));
        let tree = build_tree(catalog);

        assert!(matches!(
            resolve_in(catalog, &tree, "/fixture"),
            Resolution::Exact { form: "", argument, .. } if argument.is_empty()
        ));
        assert!(matches!(
            resolve_in(catalog, &tree, "/fixture new"),
            Resolution::Exact { form: "new", argument, .. } if argument.is_empty()
        ));
        assert!(matches!(
            resolve_in(catalog, &tree, "/fixture new mine"),
            Resolution::Exact { form: "new", argument, .. } if argument == "mine"
        ));
        assert!(matches!(
            resolve_in(catalog, &tree, "/fixture feature-x"),
            Resolution::Exact { form: "", argument, .. } if argument == "feature-x"
        ));
        // A name that is not a prefix of the child is still a name.
        assert!(matches!(
            resolve_in(catalog, &tree, "/fixture night"),
            Resolution::Exact { form: "", argument, .. } if argument == "night"
        ));
        // A genuine prefix is a `Prefix`, and the frontend's exact-name rule
        // is what keeps a worktree called `n` selectable: the resolver cannot
        // know which of the two the user meant, so it must not guess.
        assert!(matches!(
            resolve_in(catalog, &tree, "/fixture n"),
            Resolution::Prefix { candidates, level: 1 }
                if candidates.len() == 1 && candidates[0].segment == "new"
        ));
    }

    #[test]
    fn every_catalog_form_resolves_to_its_declared_path_and_metadata() {
        for (command, form) in catalog_forms() {
            let input = if form.form.is_empty() {
                command.name.to_owned()
            } else {
                format!("{} {}", command.name, form.form)
            };
            assert!(
                matches!(
                    resolve(&input),
                    Resolution::Exact {
                        command_id,
                        form: resolved_form,
                        kind,
                        capability,
                        summary,
                        ..
                    } if command_id == command.command_id
                        && resolved_form == form.form
                        && kind == form.kind
                        && capability == form.capability
                        && summary == form.summary
                ),
                "catalog form {}/{} must resolve to itself",
                command.command_id,
                form.form
            );
        }
    }

    #[test]
    fn lsp_cache_group_is_a_prefix_and_its_leaf_resolves_exactly() {
        let Resolution::Prefix { candidates, .. } = resolve("lsp cache") else {
            panic!("lsp cache is a navigation group, not an executable form");
        };
        assert_eq!(
            candidates
                .iter()
                .map(|node| node.segment)
                .collect::<Vec<_>>(),
            ["clear", "status"]
        );
        assert!(matches!(
            resolve("lsp cache clear"),
            Resolution::Exact {
                command_id: "lsp",
                form: "cache clear",
                ..
            }
        ));
    }

    #[test]
    fn folded_family_forms_resolve_before_their_multi_token_arguments() {
        let cases = [
            (
                "/memory search deep query",
                "memory",
                "search",
                "deep query",
                CommandKind::DaemonEffect,
            ),
            (
                "/chat send hello all",
                "chat",
                "send",
                "hello all",
                CommandKind::DaemonEffect,
            ),
            (
                "/terminal send term-1 run this",
                "terminal",
                "send",
                "term-1 run this",
                CommandKind::DaemonEffect,
            ),
            (
                "/shell rerun last",
                "shell",
                "rerun",
                "last",
                CommandKind::DaemonEffect,
            ),
            (
                "/plugin install /tmp/local plugin",
                "plugin",
                "install",
                "/tmp/local plugin",
                CommandKind::DaemonEffect,
            ),
            (
                "/research show report run-1",
                "research",
                "show",
                "report run-1",
                CommandKind::FrontendEffect,
            ),
            (
                "/skill proposal publish p-1 global",
                "skill",
                "proposal",
                "publish p-1 global",
                CommandKind::DaemonEffect,
            ),
            (
                "/habit dismiss habit-1",
                "habit",
                "dismiss",
                "habit-1",
                CommandKind::DaemonEffect,
            ),
        ];
        for (input, command_id, form, argument, kind) in cases {
            assert!(
                matches!(
                    resolve(input),
                    Resolution::Exact {
                        command_id: actual_id,
                        form: actual_form,
                        argument: actual_argument,
                        kind: actual_kind,
                        ..
                    } if actual_id == command_id
                        && actual_form == form
                        && actual_argument == argument
                        && actual_kind == kind
                ),
                "{input} must resolve to {command_id}/{form} with its argument"
            );
        }
    }

    #[test]
    fn retired_leaf_spellings_and_renamed_parents_are_unknown() {
        for spelling in [
            "/memory-search query",
            "/memory-remember text",
            "/chat-read",
            "/chat-send text",
            "/terminal-list",
            "/terminal-send handle text",
            "/shell-rerun last",
            "/plugins",
            "/plugin-disable id",
            "/plugin-enable id",
            "/plugin-install path",
            "/plugin-remove id",
            "/plugin-info id",
            "/plugin-doctor",
            "/research-open id",
            "/research-runs",
            "/research-show report id",
            "/skills",
            "/skill-promote id",
            "/skill-proposal id",
            "/skill-proposals",
            "/habits",
            "/habit-dismiss id",
        ] {
            assert!(
                matches!(resolve(spelling), Resolution::Unknown),
                "{spelling} is retired"
            );
        }
        assert!(matches!(
            resolve("/skills-refresh"),
            Resolution::Exact {
                command_id: "reload",
                ..
            }
        ));
    }
}

//! Agent names that are genuinely names.
//!
//! A literal that is really a *property* does not belong here: planning,
//! exploration and "whichever agent is the default" are answered by the property
//! itself ([`super::Agent::is_planner`],
//! [`super::file_agents::find_default_agent`]), so a renamed or project-authored
//! agent keeps its behaviour instead of losing it with the name it was born with.
//!
//! What is left is the small set of places that hold a name and nothing else —
//! raw tool arguments, where no roster is in scope to resolve one against.
//! `scripts/check_agent_identity_literals.py` treats this module as the one
//! permitted home for such a comparison.

/// The agent a task spawns when the caller names none.
pub const GENERAL: &str = "general";

/// The agent the convergence loop spawns to judge a producer's work.
pub const VERIFIER: &str = "verifier";

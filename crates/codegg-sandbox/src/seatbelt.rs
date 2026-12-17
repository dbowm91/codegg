//! macOS Seatbelt backend.
//!
//! The header is marked deprecated and App Sandbox is the blessed path for
//! shipped applications — but App Sandbox is entitlement-gated and means
//! nothing for a CLI tool. Seatbelt remains the only OS-provided,
//! non-entitlement filesystem confinement available to a terminal process,
//! and it is what Claude Code and the OpenAI Codex CLI ship for exactly this
//! reason.
//!
//! ## Evaluation model
//!
//! SBPL is **last-rule-wins**, which is what makes the tool-compatible
//! policy expressible: start from `(allow default)`, deny reads of sensitive
//! material, then deny *all* writes and re-allow exactly the writable roots.
//! Confinement lands on writes — the operation that damages a host — while
//! reads stay broad enough that the toolchain still runs.
//!
//! ## Honest limits
//!
//! Seatbelt has no `no_new_privs` equivalent, so this backend deliberately
//! reports **fewer** guarantees than Landlock. In particular a setuid binary
//! reachable inside an allowed read root may regain privilege; pre-open file
//! descriptors survive; and Apple Events / Launch Services remain a
//! cross-process channel the profile does not close. These are reported in
//! [`BackendEnforcement::limits`] rather than papered over.

use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use super::backend::BackendEnforcement;
use super::policy::BackendPolicy;
use super::SandboxLaunchSpec;

/// What Seatbelt actually provides.
const SEATBELT_GUARANTEES: &[&str] = &[
    "writes confined to the workspace and scratch space",
    "credential material denied by path",
    "inherited by exec'd target",
];

/// Escapes that survive a Seatbelt profile.
const SEATBELT_LIMITS: &[&str] = &[
    "no network isolation",
    "no no_new_privs equivalent: a setuid binary in an allowed read root may regain privilege",
    "open file descriptors inherited before the profile apply remain usable",
    "Apple Events and Launch Services remain a cross-process channel",
    "reads are broadly allowed: containment is write-confined, not read-allowlisted",
];

/// Path of the shipped front end for the Seatbelt facility.
#[cfg(target_os = "macos")]
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// The FFI symbol the helper links and applies.
#[cfg(target_os = "macos")]
const SANDBOX_INIT_SYMBOL: &str = "sandbox_init";

/// `true` when `name` resolves in this process's already-loaded images.
///
/// Resolution is a linker answer, never an application: `dlsym` returns the
/// address without invoking it. That is what lets the probe name the facility
/// the helper uses — `sandbox_init` is one-shot per process, so a probe that
/// *called* it would consume the helper's only application and every later
/// launch in that process would fail with a second-call error.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn symbol_resolves(name: &str) -> bool {
    let Ok(symbol) = std::ffi::CString::new(name) else {
        return false;
    };
    // The library's `#![deny(unsafe_code)]` is narrowed here rather than
    // lifted: `dlsym` is the only way to ask the loader what it bound, and it
    // resolves a name without applying anything.
    !unsafe { libc::dlsym(libc::RTLD_DEFAULT, symbol.as_ptr()) }.is_null()
}

/// Availability probe.
///
/// The helper `exec`s a process that links `sandbox_init`, so availability is
/// the presence of **that symbol**; the `sandbox-exec` CLI existing said
/// nothing about the facility the helper applies.
///
/// The probe is side-effect free — it resolves the symbol and never calls it,
/// so the helper's one-shot application survives. The front end is still
/// required as a serviceability signal for the SBPL compiler, and neither
/// check proves a profile compiles: [`apply_profile`] is the real gate.
#[cfg(target_os = "macos")]
pub fn probe() -> Result<(), String> {
    if !symbol_resolves(SANDBOX_INIT_SYMBOL) {
        return Err(format!(
            "Seatbelt is unavailable: the {SANDBOX_INIT_SYMBOL} symbol does not resolve in \
             this process, so no profile can be applied here"
        ));
    }
    if !Path::new(SANDBOX_EXEC).exists() {
        return Err(format!(
            "Seatbelt is unavailable: {SANDBOX_EXEC} is not present, so the SBPL profile \
             compiler is not serviceable"
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn probe() -> Result<(), String> {
    Err("Seatbelt is a macOS sandbox and is not available on this platform".to_string())
}

/// Compile a policy into an SBPL profile.
///
/// Last-rule-wins, so the order below is the whole semantics:
/// allow everything, take back sensitive reads, take back *all* writes, then
/// re-allow exactly the writable roots.
pub fn sbpl_profile(policy: &BackendPolicy) -> String {
    let mut profile = String::with_capacity(1024);
    profile.push_str("(version 1)\n");
    // Baseline: read is broadly permitted. Tool compatibility lives here;
    // writes are what we actually take back below.
    profile.push_str("(allow default)\n");

    if policy.write_roots.is_empty() {
        // ReadOnly: no writes at all, anywhere.
        profile.push_str("(deny file-write*)\n");
    } else {
        profile.push_str("(deny file-write*)\n");
        for path in &policy.write_roots {
            push_subpath(&mut profile, "allow", "file-write*", path);
        }
    }
    // Seatbelt's profile evaluation is order-sensitive: emit sensitive
    // exclusions after every broad deny and writable-root reallow so a
    // workspace/cache ancestor cannot re-enable credential access.
    for path in &policy.denied_roots {
        push_subpath(&mut profile, "deny", "file-read*", path);
        push_subpath(&mut profile, "deny", "file-write*", path);
    }
    profile
}

/// Append one `(op operation* (subpath "path"))` rule.
///
/// Paths are escaped because they are interpolated into a quoted Scheme
/// string: a workspace directory containing a quote or backslash would
/// otherwise produce a profile that parses as a different rule.
fn push_subpath(profile: &mut String, op: &str, operation: &str, path: &Path) {
    // An empty subpath compiles cleanly and matches nothing, so it would
    // silently turn a real allowance into a no-op that reads as if it
    // granted something. A policy can be built by hand, so the renderer
    // defends itself rather than trusting normalization upstream.
    if path.as_os_str().is_empty() {
        return;
    }
    profile.push('(');
    profile.push_str(op);
    profile.push(' ');
    profile.push_str(operation);
    profile.push_str(" (subpath \"");
    for ch in path.to_string_lossy().chars() {
        if ch == '"' || ch == '\\' {
            profile.push('\\');
        }
        profile.push(ch);
    }
    profile.push_str("\"))\n");
}

/// Apply the spec's policy in the current process.
///
/// The `sandbox_init` FFI is `unsafe`, and the root library denies
/// `unsafe_code`; the only place allowed to make that call is the one-shot
/// helper binary. This module therefore owns the profile *text* and the
/// enforcement report, and the helper installs the applier at startup with
/// [`install_apply_hook`] before the helper resolves a backend.
///
/// An uninstalled hook is a hard failure, not a fallback: it can only happen
/// if containment was requested outside the helper, and running the target
/// uncontained there would silently launder a `Required` request.
#[cfg(target_os = "macos")]
pub fn apply_profile(spec: &SandboxLaunchSpec) -> Result<BackendEnforcement, String> {
    let apply = apply_hook().ok_or_else(|| {
        "Seatbelt containment was requested outside the sandbox helper".to_string()
    })?;
    apply(spec)
}

#[cfg(target_os = "macos")]
type ApplyHook = fn(&SandboxLaunchSpec) -> Result<BackendEnforcement, String>;

#[cfg(target_os = "macos")]
static APPLY_HOOK: std::sync::OnceLock<ApplyHook> = std::sync::OnceLock::new();

/// Install the process-local Seatbelt applier. Called once by the sandbox
/// helper at startup. Idempotent: a second call is ignored rather than
/// panicking, because "already installed" is not an error condition worth
/// failing a launch over.
#[cfg(target_os = "macos")]
pub fn install_apply_hook(apply: ApplyHook) {
    let _ = APPLY_HOOK.set(apply);
}

#[cfg(target_os = "macos")]
fn apply_hook() -> Option<ApplyHook> {
    APPLY_HOOK.get().copied()
}

/// Apply the spec's policy in the current process.
#[cfg(not(target_os = "macos"))]
pub fn apply_profile(_spec: &SandboxLaunchSpec) -> Result<BackendEnforcement, String> {
    Err("Seatbelt is a macOS sandbox and is not available on this platform".to_string())
}

/// The generated profile for a launch spec. Exposed so the caller can render
/// it and hand the text to the helper.
pub fn profile_for(spec: &SandboxLaunchSpec) -> String {
    sbpl_profile(&BackendPolicy::for_spec(spec))
}

/// Assurance descriptor for a profile this backend applied.
///
/// Seatbelt exposes no versioned policy ABI, so `abi` is `None` — reported
/// as absent rather than invented.
pub fn enforcement() -> BackendEnforcement {
    BackendEnforcement::new(None, SEATBELT_GUARANTEES, SEATBELT_LIMITS)
}

/// The static guarantees plus the **obtained** writable roots, in the same
/// structured form the protected mount view reports, so a post-launch grant
/// assertion reads one format on every backend.
pub fn enforcement_for(spec: &SandboxLaunchSpec) -> BackendEnforcement {
    let mut enforcement = enforcement();
    // Device nodes are writable everywhere and hold no persistent state, so
    // they are not part of the grant.
    let devices = crate::policy::device_write_allowances()
        .into_iter()
        .filter(|path| path.exists())
        .filter_map(|path| path.canonicalize().ok())
        .collect::<Vec<_>>();
    let roots = spec
        .write_paths
        .iter()
        .filter(|path| !devices.contains(path))
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if !roots.is_empty() {
        enforcement
            .guarantees
            .push(format!("writable grant roots: {roots}"));
    }
    enforcement
}

/// Paths a generated profile must never contain empty.
#[cfg(test)]
fn malformed_subpaths(profile: &str) -> Vec<String> {
    profile
        .lines()
        .filter(|line| line.contains("(subpath \"\")"))
        .map(|line| line.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn policy(dir: &TempDir, writable: bool) -> BackendPolicy {
        let read = vec![dir.path().to_path_buf()];
        let write = if writable {
            vec![dir.path().to_path_buf()]
        } else {
            Vec::new()
        };
        BackendPolicy::new(read, write, vec![PathBuf::from("/etc/ssh")])
    }

    #[cfg(unix)]
    #[test]
    fn read_only_profile_re_allows_only_the_device_nodes() {
        let dir = TempDir::new().expect("workspace fixture");
        let devices = crate::policy::device_write_allowances();
        let profile = sbpl_profile(&BackendPolicy::new(
            vec![dir.path().to_path_buf()],
            devices.clone(),
            vec![PathBuf::from("/etc/ssh")],
        ));
        assert!(
            profile.contains("(deny file-write*)"),
            "read-only must deny writes wholesale: {profile}"
        );
        let allows: Vec<&str> = profile
            .lines()
            .filter(|line| line.starts_with("(allow file-write*"))
            .collect();
        let mut expected: Vec<String> = devices
            .iter()
            .filter_map(|path| path.canonicalize().ok())
            .map(|path| path.display().to_string())
            .collect();
        expected.sort();
        expected.dedup();
        assert_eq!(
            allows.len(),
            expected.len(),
            "every re-allow must be a device node and every device node must be \
             re-allowed: {allows:?} vs {expected:?}\n{profile}"
        );
        for device in &expected {
            assert!(
                allows.iter().any(|line| line.contains(device.as_str())),
                "production ReadOnly always re-allows {device}: {allows:?}"
            );
        }
        let workspace = dir.path().canonicalize().expect("canonical root");
        assert!(
            !allows
                .iter()
                .any(|line| line.contains(workspace.display().to_string().as_str())),
            "read-only must re-allow no workspace write root: {allows:?}"
        );
    }

    #[test]
    fn workspace_write_profile_re_allows_only_the_workspace() {
        let dir = TempDir::new().expect("workspace fixture");
        let profile = sbpl_profile(&policy(&dir, true));
        let canonical = dir.path().canonicalize().expect("canonical root");
        assert!(profile.contains("(deny file-write*)"), "{profile}");
        assert!(
            profile.contains(&format!(
                "(allow file-write* (subpath \"{}\"))",
                canonical.display()
            )),
            "the workspace must be re-allowed: {profile}"
        );
    }

    #[test]
    fn enforcement_for_reports_the_obtained_writable_roots() {
        let spec = SandboxLaunchSpec {
            env: Vec::new(),
            linux_protected_mount_view: false,
            linux_process_isolation: false,
            linux_offline_network: false,
            protected_readonly_paths: Vec::new(),
            path_identities: Vec::new(),
            expected_created_git_pointers: Vec::new(),
            target: PathBuf::from("/bin/sh"),
            args: Vec::new(),
            read_paths: Vec::new(),
            write_paths: vec![PathBuf::from("/checkout"), PathBuf::from("/scratch")],
            deny_paths: Vec::new(),
        };
        let enforcement = enforcement_for(&spec);
        assert!(
            enforcement
                .guarantees
                .iter()
                .any(|entry| entry == "writable grant roots: /checkout, /scratch"),
            "the obtained roots must use the shared form: {:?}",
            enforcement.guarantees
        );
        assert!(
            enforcement.guarantees.len() > SEATBELT_GUARANTEES.len(),
            "the roots are additive to the static guarantees"
        );
    }

    #[test]
    fn profile_always_starts_from_the_allow_default_baseline() {
        // Last-rule-wins evaluation means a missing baseline silently
        // turns every later deny into a dead rule.
        let dir = TempDir::new().expect("workspace fixture");
        let profile = sbpl_profile(&policy(&dir, true));
        assert!(profile.starts_with("(version 1)"));
        assert!(profile.contains("(allow default)"), "{profile}");
    }

    #[test]
    fn denied_paths_are_removed_from_both_directions() {
        let dir = TempDir::new().expect("workspace fixture");
        let profile = sbpl_profile(&policy(&dir, true));
        // Rendered paths are the *resolved* ones: `/etc` is a symlink to
        // `/private/etc` on macOS and Seatbelt matches on the resolved
        // path, so a rule has to name what the filesystem actually reports.
        let denied = Path::new("/etc/ssh")
            .canonicalize()
            .expect("canonical denied root");
        assert!(
            profile.contains(&format!(
                "(deny file-read* (subpath \"{}\"))",
                denied.display()
            )),
            "{profile}"
        );
        assert!(
            profile.contains(&format!(
                "(deny file-write* (subpath \"{}\"))",
                denied.display()
            )),
            "a denied path must be denied for writes too: {profile}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn private_sibling_stays_denied_through_a_workspace_symlink() {
        use std::os::unix::fs::symlink;

        let lane = TempDir::new().expect("lane fixture");
        let workspace = lane.path().join("case00");
        let private = lane.path().join("private");
        std::fs::create_dir_all(&workspace).expect("workspace directory");
        std::fs::create_dir_all(&private).expect("private directory");
        let canary = private.join("case-metadata.canary");
        std::fs::write(&canary, "publicly harmless canary").expect("canary file");
        let escape = workspace.join("private-canary");
        symlink(&canary, &escape).expect("workspace symlink");

        let workspace = workspace.canonicalize().expect("canonical workspace");
        let private = private.canonicalize().expect("canonical private root");
        assert_eq!(
            escape.canonicalize().expect("resolved symlink"),
            canary.canonicalize().unwrap()
        );

        let profile = sbpl_profile(&BackendPolicy::new(
            vec![workspace.clone()],
            vec![workspace.clone()],
            vec![private.clone()],
        ));
        let workspace_write = format!("(allow file-write* (subpath \"{}\"))", workspace.display());
        let private_read_deny = format!("(deny file-read* (subpath \"{}\"))", private.display());
        let write_allow_at = profile
            .find(&workspace_write)
            .expect("workspace write grant");
        let private_deny_at = profile
            .find(&private_read_deny)
            .expect("private root read deny");

        assert!(
            private_deny_at > write_allow_at,
            "private deny must follow grants: {profile}"
        );
        assert!(
            profile.contains("(allow default)"),
            "profile has broad reads: {profile}"
        );
    }

    #[test]
    fn credential_denies_follow_writable_reallow_rules() {
        let dir = TempDir::new().expect("workspace fixture");
        let profile = sbpl_profile(&policy(&dir, true));
        let deny_at = profile
            .rfind("(deny file-write* (subpath")
            .expect("credential deny present");
        let allow_at = profile
            .rfind("(allow file-write*")
            .expect("write reallow present");
        assert!(
            deny_at > allow_at,
            "SBPL is last-rule-wins; credential denies must follow re-allows:\n{profile}"
        );
    }

    #[test]
    fn quoted_paths_cannot_break_out_of_the_rule() {
        let mut escaped = String::new();
        let weird = PathBuf::from("/tmp/a\") (allow default)");
        push_subpath(&mut escaped, "deny", "file-read*", &weird);
        assert!(
            !escaped.contains("/tmp/a\") (allow default)"),
            "an unescaped quote would inject a second rule: {escaped}"
        );
        assert!(
            escaped.contains("\\\""),
            "the quote must be escaped: {escaped}"
        );
    }

    #[test]
    fn generated_never_contains_an_empty_subpath() {
        let dir = TempDir::new().expect("workspace fixture");
        // Deliberately bypasses `BackendPolicy::new`: a hand-built policy is
        // reachable, and the renderer must never emit a rule that matches
        // nothing while appearing to grant access.
        let mut p = policy(&dir, true);
        p.write_roots.push(PathBuf::new());
        p.denied_roots.push(PathBuf::from(""));
        p.read_roots.push(PathBuf::new());
        let profile = sbpl_profile(&p);
        assert!(
            malformed_subpaths(&profile).is_empty(),
            "an empty subpath compiles but matches nothing: {profile}"
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn seatbelt_reports_a_readable_reason_off_macos() {
        let reason = probe().expect_err("Seatbelt must be unavailable off macOS");
        assert!(reason.contains("Seatbelt"), "{reason}");
        let err = apply_profile(&SandboxLaunchSpec {
            env: Vec::new(),
            linux_protected_mount_view: false,
            linux_process_isolation: false,
            linux_offline_network: false,
            protected_readonly_paths: Vec::new(),
            path_identities: Vec::new(),
            expected_created_git_pointers: Vec::new(),
            target: PathBuf::from("/bin/sh"),
            args: vec![],
            read_paths: vec![],
            write_paths: vec![],
            deny_paths: vec![],
        })
        .expect_err("Seatbelt must be unavailable off macOS");
        assert!(err.contains("Seatbelt"), "{err}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn seatbelt_probe_answers_on_macos() {
        // Either it is usable or it names why; never a silent false.
        if let Err(reason) = probe() {
            assert!(!reason.trim().is_empty(), "{reason}");
        }
    }

    /// The probe must resolve the symbol the applier calls, and resolving it
    /// must not spend the one-shot application.
    ///
    /// The negative control proves the lookup is a real resolution rather than
    /// an unconditional `true`; two probes in one process must agree, because a
    /// probe that had applied a profile would have consumed the one-shot and
    /// every later launch in this process would fail.
    #[cfg(target_os = "macos")]
    #[test]
    fn probe_resolves_the_applied_symbol_without_consuming_the_one_shot() {
        assert!(
            symbol_resolves(SANDBOX_INIT_SYMBOL),
            "Seatbelt availability depends on the {SANDBOX_INIT_SYMBOL} symbol resolving"
        );
        assert!(
            !symbol_resolves("codegg_symbol_that_does_not_exist"),
            "the resolution must be able to answer no, or the positive case proves nothing"
        );
        let first = probe();
        let second = probe();
        assert_eq!(
            first.is_ok(),
            second.is_ok(),
            "a probe that consumed the one-shot application would answer differently \
             the second time: {first:?} then {second:?}"
        );
    }
}

#[cfg(test)]
mod strict_read_candidate {
    use super::*;

    // Candidate text only. No launch path may select it before native qualification.
    fn compile(policy: &BackendPolicy) -> Result<String, &'static str> {
        for root in policy
            .read_roots
            .iter()
            .chain(&policy.read_dir_roots)
            .chain(&policy.write_roots)
            .chain(&policy.denied_roots)
        {
            let text = root.to_str().ok_or("non-UTF-8 policy path")?;
            if !text.starts_with('/')
                || text.split('/').skip(1).any(|part| {
                    part.is_empty()
                        || part == "."
                        || part == ".."
                        || part.chars().any(char::is_control)
                })
            {
                return Err("expected a non-root normalized absolute policy path");
            }
        }

        let mut profile =
            String::from("(version 1)\n(allow default)\n(deny file-read*)\n(deny file-write*)\n");
        for root in &policy.read_roots {
            push_subpath(&mut profile, "allow", "file-read*", root);
        }
        for root in &policy.read_dir_roots {
            let mut rule = String::new();
            push_subpath(&mut rule, "allow", "file-read-metadata", root);
            profile.push_str(&rule.replacen("(subpath ", "(literal ", 1));
        }
        for root in &policy.write_roots {
            push_subpath(&mut profile, "allow", "file-write*", root);
        }
        for root in &policy.denied_roots {
            push_subpath(&mut profile, "deny", "file-read*", root);
            push_subpath(&mut profile, "deny", "file-write*", root);
        }
        Ok(profile)
    }

    #[test]
    fn renders_distinct_rules_without_changing_the_shipped_profile() {
        let paths = |path: &str| vec![std::path::PathBuf::from(path)];
        let policy = BackendPolicy {
            read_roots: paths("/fixture/repo"),
            read_dir_roots: paths("/fixture"),
            write_roots: paths("/fixture/repo/out"),
            denied_roots: paths("/fixture/repo/private"),
        };
        assert_eq!(
            compile(&policy).unwrap(),
            concat!(
                "(version 1)\n(allow default)\n(deny file-read*)\n(deny file-write*)\n",
                "(allow file-read* (subpath \"/fixture/repo\"))\n",
                "(allow file-read-metadata (literal \"/fixture\"))\n",
                "(allow file-write* (subpath \"/fixture/repo/out\"))\n",
                "(deny file-read* (subpath \"/fixture/repo/private\"))\n",
                "(deny file-write* (subpath \"/fixture/repo/private\"))\n",
            )
        );
        assert!(!sbpl_profile(&policy).contains("(deny file-read*)"));
    }

    #[test]
    fn rejects_ambiguous_paths_instead_of_rendering_a_partial_candidate() {
        for path in [
            "", "/", "relative", "/a/../b", "/a/./b", "/a//b", "/a/", "/a\nb",
        ] {
            let policy = BackendPolicy {
                read_roots: vec![path.into()],
                ..Default::default()
            };
            assert!(compile(&policy).is_err(), "accepted {path:?}");
        }
    }
}

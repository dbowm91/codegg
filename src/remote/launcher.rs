use std::{
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command},
    time::timeout,
};

use super::{
    classify_stderr, trust, ConfigSource, HostDescriptor, IdentityReference, RemoteFailure,
    RemoteFailureCode, ASKPASS_FILE_ENV,
};

const OUTPUT_LIMIT: usize = 16 * 1024;
const OPERATION_DEADLINE: Duration = Duration::from_secs(30);
static CONFIG_NONCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostKeyPolicy {
    Strict,
    AcceptNew,
}

pub(crate) struct ProcessOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
#[derive(Debug)]
pub(crate) struct ScannedKey {
    pub fingerprint: String,
}

pub(crate) enum NodeAuth<'a> {
    Passwordless,
    PasswordFallback(&'a str),
}

struct AskpassFileGuard {
    path: PathBuf,
}
impl Drop for AskpassFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// A live streaming SSH child (node proxy). Dropping without waiting kills the
/// whole process group and removes any askpass handoff file.
pub(crate) struct RemoteProcess {
    pub child: Child,
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<ChildStdout>,
    pub stderr: Option<ChildStderr>,
    pid: Option<u32>,
    group: ProcessGroupDropGuard,
    askpass: Option<AskpassFileGuard>,
    config: Option<ConfigFileGuard>,
}

impl RemoteProcess {
    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait().await;
        self.group.armed = false;
        self.askpass = None;
        self.config = None;
        status
    }

    pub async fn terminate(&mut self) {
        terminate_child(&mut self.child, self.pid).await;
        self.group.armed = false;
        self.askpass = None;
        self.config = None;
    }
}

pub(crate) struct RemoteLauncher {
    data_dir: PathBuf,
    ssh_program: PathBuf,
    keyscan_program: PathBuf,
}

impl RemoteLauncher {
    pub(crate) fn new(data_dir: PathBuf) -> Self {
        let bin = openssh_bin_dir();
        Self {
            data_dir,
            ssh_program: bin.join(executable_name("ssh")),
            keyscan_program: bin.join(executable_name("ssh-keyscan")),
        }
    }

    #[cfg(test)]
    pub(super) fn with_programs(
        data_dir: PathBuf,
        ssh_program: PathBuf,
        keyscan_program: PathBuf,
    ) -> Self {
        Self {
            data_dir,
            ssh_program,
            keyscan_program,
        }
    }

    pub(crate) fn known_hosts_path(&self, source: ConfigSource) -> Result<PathBuf, RemoteFailure> {
        match source {
            ConfigSource::Codegg => Ok(trust::known_hosts_path(&self.data_dir)),
            ConfigSource::System => dirs::home_dir()
                .map(|home| home.join(".ssh").join("known_hosts"))
                .ok_or_else(|| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid)),
        }
    }

    pub(crate) async fn run_probe(
        &self,
        host: &HostDescriptor,
        target: &str,
        script: &[u8],
    ) -> Result<ProcessOutput, RemoteFailure> {
        if target.is_empty() || target.len() > 4096 || target.contains(['\n', '\r', '\0']) {
            return Err(RemoteFailure::new(RemoteFailureCode::ProbeIncomplete));
        }
        let newline = script
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or_else(|| RemoteFailure::new(RemoteFailureCode::ProbeIncomplete))?;
        let prelude = &script[..newline];
        let body = &script[newline + 1..];
        let mut input = Vec::with_capacity(target.len() + script.len() + 2);
        input.extend_from_slice(prelude);
        input.push(b'\n');
        input.extend_from_slice(target.as_bytes());
        input.push(b'\n');
        input.extend_from_slice(body);
        self.run_ssh(host, &input, HostKeyPolicy::Strict, &["/bin/sh", "-s"])
            .await
    }

    pub(crate) async fn trust_connection(
        &self,
        host: &HostDescriptor,
    ) -> Result<ProcessOutput, RemoteFailure> {
        self.run_ssh(host, &[], HostKeyPolicy::AcceptNew, &["true"])
            .await
    }

    /// Spawn the remote node proxy over SSH stdio. The caller first uses
    /// `NodeAuth::Passwordless` (BatchMode=yes); only after a typed auth
    /// failure with a stored password does it retry once with
    /// `NodeAuth::PasswordFallback`, which creates the 0600 askpass handoff.
    pub(crate) async fn spawn_node_proxy(
        &self,
        host: &HostDescriptor,
        node_binary: Option<&str>,
        auth: NodeAuth<'_>,
    ) -> Result<RemoteProcess, RemoteFailure> {
        self.validate_trust_store(host.config_source)?;
        let known_hosts = self.known_hosts_path(host.config_source)?;
        let node = node_command(node_binary)?;
        let remote_args: Vec<&str> = node.iter().map(String::as_str).collect();
        let (password_fallback, askpass) = match auth {
            NodeAuth::Passwordless => (false, None),
            NodeAuth::PasswordFallback(password) => {
                (true, Some(self.create_askpass_handoff(password)?))
            }
        };
        let (args, config_guard) = self.build_ssh_args_for_auth(
            host,
            &known_hosts,
            HostKeyPolicy::Strict,
            &remote_args,
            password_fallback,
        )?;
        let mut extra_env: Vec<(String, std::ffi::OsString)> = Vec::new();
        if let Some(handoff) = &askpass {
            let executable = std::env::current_exe()
                .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
            extra_env.push(("SSH_ASKPASS".to_string(), executable.into_os_string()));
            extra_env.push(("SSH_ASKPASS_REQUIRE".to_string(), "force".into()));
            extra_env.push(("DISPLAY".to_string(), "codegg:0".into()));
            extra_env.push((
                ASKPASS_FILE_ENV.to_string(),
                handoff.path.as_os_str().to_os_string(),
            ));
        }
        let mut command = Command::new(&self.ssh_program);
        command
            .args(&args)
            .env_clear()
            .env(
                "HOME",
                dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")),
            )
            .env("PATH", openssh_path())
            .env("LC_ALL", "C")
            .env("LANG", "C");
        for (key, value) in &extra_env {
            command.env(key, value);
        }
        command
            .current_dir(&self.data_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.as_std_mut().process_group(0);
        }
        let mut child = command
            .spawn()
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
        let pid = child.id();
        let group = ProcessGroupDropGuard { pid, armed: true };
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        if stdin.is_none() || stdout.is_none() || stderr.is_none() {
            let mut child = child;
            terminate_child(&mut child, pid).await;
            return Err(RemoteFailure::new(RemoteFailureCode::TransportFailure));
        }
        Ok(RemoteProcess {
            child,
            stdin,
            stdout,
            stderr,
            pid,
            group,
            askpass,
            config: config_guard,
        })
    }

    fn create_askpass_handoff(&self, password: &str) -> Result<AskpassFileGuard, RemoteFailure> {
        if password.is_empty() || password.contains('\0') {
            return Err(RemoteFailure::new(RemoteFailureCode::AuthFailed));
        }
        let dir = self.ensure_remote_directory()?.join("askpass");
        create_private_dir(&dir)
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
        let nonce = CONFIG_NONCE.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("handoff-{}-{nonce}.secret", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let guard = AskpassFileGuard { path: path.clone() };
        let mut file = options
            .open(&path)
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
        set_private_file(&file)?;
        use std::io::Write;
        file.write_all(password.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
        Ok(guard)
    }

    pub(crate) async fn scan_host_keys(
        &self,
        host: &HostDescriptor,
    ) -> Result<Vec<ScannedKey>, RemoteFailure> {
        self.ensure_remote_directory()?;
        let args = vec![
            "-T".into(),
            "5".into(),
            "-p".into(),
            host.port.to_string().into(),
            host.host.clone().into(),
        ];
        let output = run_child(
            &self.keyscan_program,
            &args,
            &[],
            &self.data_dir,
            Duration::from_secs(8),
        )
        .await?;
        if !output.status.success() {
            return Err(RemoteFailure::new(classify_stderr(&output.stderr)));
        }
        parse_keyscan_output(&output.stdout)
    }

    pub(crate) fn ensure_remote_directory(&self) -> Result<PathBuf, RemoteFailure> {
        trust::ensure_remote_directory(&self.data_dir)
    }

    pub(crate) fn validate_trust_store(&self, source: ConfigSource) -> Result<(), RemoteFailure> {
        if source == ConfigSource::Codegg {
            trust::validate_store(&trust::known_hosts_path(&self.data_dir))?;
        }
        Ok(())
    }

    async fn run_ssh(
        &self,
        host: &HostDescriptor,
        input: &[u8],
        policy: HostKeyPolicy,
        remote_command: &[&str],
    ) -> Result<ProcessOutput, RemoteFailure> {
        self.validate_trust_store(host.config_source)?;
        let known_hosts = self.known_hosts_path(host.config_source)?;
        let (args, config_guard) =
            self.build_ssh_args_for_auth(host, &known_hosts, policy, remote_command, false)?;
        let output = run_child(
            &self.ssh_program,
            &args,
            input,
            &self.data_dir,
            OPERATION_DEADLINE,
        )
        .await?;
        drop(config_guard);
        if output.status.success() {
            return Ok(output);
        }
        let mut code = classify_stderr(&output.stderr);
        if host.config_source == ConfigSource::Codegg
            && host.identity.is_none()
            && matches!(
                code,
                RemoteFailureCode::AuthFailed | RemoteFailureCode::AuthRequiresInteraction
            )
        {
            code = RemoteFailureCode::AuthNotConfigured;
        }
        Err(RemoteFailure::new(code))
    }

    fn build_ssh_args_for_auth(
        &self,
        host: &HostDescriptor,
        known_hosts: &Path,
        policy: HostKeyPolicy,
        remote_command: &[&str],
        password_fallback: bool,
    ) -> Result<(Vec<std::ffi::OsString>, Option<ConfigFileGuard>), RemoteFailure> {
        use std::ffi::OsString;
        let mut args = Vec::<OsString>::new();
        let config_guard = if host.config_source == ConfigSource::Codegg {
            let config = self.write_host_config(host)?;
            args.extend([
                "-F".into(),
                config.path.as_os_str().to_owned(),
                "-p".into(),
                host.port.to_string().into(),
            ]);
            Some(config)
        } else {
            if host.port != 22 {
                args.extend(["-p".into(), host.port.to_string().into()]);
            }
            None
        };
        args.extend(["-o".into(), option_path("UserKnownHostsFile", known_hosts)?]);
        args.extend(["-o".into(), "GlobalKnownHostsFile=/dev/null".into()]);
        match (&host.identity, host.config_source) {
            (Some(IdentityReference::File(path)), _) => args.extend([
                "-i".into(),
                path.as_os_str().to_owned(),
                "-o".into(),
                "IdentityAgent=none".into(),
                "-o".into(),
                "IdentitiesOnly=yes".into(),
            ]),
            (Some(IdentityReference::AgentSocket(path)), ConfigSource::Codegg) => args.extend([
                "-o".into(),
                "IdentityFile=none".into(),
                "-o".into(),
                option_path("IdentityAgent", path)?,
                "-o".into(),
                "IdentitiesOnly=no".into(),
            ]),
            (Some(IdentityReference::AgentSocket(path)), ConfigSource::System) => {
                args.extend(["-o".into(), option_path("IdentityAgent", path)?])
            }
            (None, ConfigSource::Codegg) => args.extend([
                "-o".into(),
                "IdentityFile=none".into(),
                "-o".into(),
                "IdentityAgent=none".into(),
                "-o".into(),
                "IdentitiesOnly=yes".into(),
            ]),
            (None, ConfigSource::System) => {}
        }
        args.extend(["-o".into(), "UpdateHostKeys=no".into()]);
        if host.config_source == ConfigSource::Codegg {
            args.extend(["-o".into(), "HashKnownHosts=no".into()]);
        }
        let control_path = self.control_path(host)?;
        args.extend(pinned_options(policy, &control_path, password_fallback)?);
        let mut target = host
            .user
            .as_ref()
            .map(|user| format!("{user}@"))
            .unwrap_or_default();
        target.push_str(&host.host);
        args.push(target.into());
        args.extend(remote_command.iter().map(OsString::from));
        Ok((args, config_guard))
    }

    fn write_host_config(&self, host: &HostDescriptor) -> Result<ConfigFileGuard, RemoteFailure> {
        let remote_dir = self.ensure_remote_directory()?;
        let config_dir = remote_dir.join("config");
        create_private_dir(&config_dir)?;
        let nonce = CONFIG_NONCE.fetch_add(1, Ordering::Relaxed);
        let path = config_dir.join(format!("connection-{}-{nonce}.conf", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&path)
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
        set_private_file(&file)?;
        use std::io::Write;
        writeln!(
            file,
            "Host *\n  HostName {}\n  Port {}",
            host.host, host.port
        )
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
        if let Some(user) = &host.user {
            writeln!(file, "  User {user}")
                .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
        }
        file.sync_all()
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
        Ok(ConfigFileGuard { path })
    }

    fn control_path(&self, host: &HostDescriptor) -> Result<PathBuf, RemoteFailure> {
        let directory = self.ensure_remote_directory()?.join("control");
        create_private_dir(&directory)?;
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        digest.update(host.host.as_bytes());
        digest.update([0]);
        digest.update(host.port.to_be_bytes());
        digest.update([0]);
        digest.update(host.user.as_deref().unwrap_or("").as_bytes());
        digest.update([0]);
        digest.update(match host.config_source {
            ConfigSource::Codegg => b"codegg" as &[u8],
            ConfigSource::System => b"system",
        });
        digest.update([0]);
        match &host.identity {
            None => digest.update(b"no-identity"),
            Some(IdentityReference::File(path)) => {
                digest.update(b"identity-file");
                digest.update(path.as_os_str().as_encoded_bytes());
            }
            Some(IdentityReference::AgentSocket(path)) => {
                digest.update(b"identity-agent");
                digest.update(path.as_os_str().as_encoded_bytes());
            }
        };
        Ok(directory.join(&hex::encode(digest.finalize())[..20]))
    }
}

struct ConfigFileGuard {
    path: PathBuf,
}
impl Drop for ConfigFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn pinned_options(
    policy: HostKeyPolicy,
    control_path: &Path,
    password_fallback: bool,
) -> Result<Vec<std::ffi::OsString>, RemoteFailure> {
    let strict = match policy {
        HostKeyPolicy::Strict => "StrictHostKeyChecking=yes",
        HostKeyPolicy::AcceptNew => "StrictHostKeyChecking=accept-new",
    };
    let mut values: Vec<&str> = vec![
        if password_fallback {
            "BatchMode=no"
        } else {
            "BatchMode=yes"
        },
        strict,
        "PermitLocalCommand=no",
        "ForwardAgent=no",
        "ForwardX11=no",
        "ControlMaster=auto",
        "ControlPersist=60",
        "ConnectTimeout=10",
        "ServerAliveInterval=5",
        "ServerAliveCountMax=2",
        "RequestTTY=no",
        "ClearAllForwardings=yes",
        if password_fallback {
            "PasswordAuthentication=yes"
        } else {
            "PasswordAuthentication=no"
        },
        "KbdInteractiveAuthentication=no",
        "PubkeyAuthentication=yes",
    ];
    if password_fallback {
        values.push("NumberOfPasswordPrompts=1");
        values.push("PreferredAuthentications=password");
    }
    let mut args = Vec::with_capacity(values.len() * 2 + 2);
    for value in values {
        args.push("-o".into());
        args.push(value.into());
    }
    args.extend(["-o".into(), option_path("ControlPath", control_path)?]);
    Ok(args)
}

/// Resolve the fixed remote node command. The executable is either the
/// default `codegg` on the remote login PATH or a validated absolute path.
fn node_command(node_binary: Option<&str>) -> Result<Vec<String>, RemoteFailure> {
    let binary = node_binary.unwrap_or("codegg").trim();
    codegg_core::remote_host::validate_node_binary(binary)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::InvalidHost))?;
    Ok(vec![
        binary.to_string(),
        "node".to_string(),
        "--proxy".to_string(),
    ])
}

fn option_path(option: &str, path: &Path) -> Result<std::ffi::OsString, RemoteFailure> {
    let path = path
        .to_str()
        .ok_or_else(|| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
    if path
        .chars()
        .any(|character| matches!(character, '\n' | '\r' | '\0'))
    {
        return Err(RemoteFailure::new(RemoteFailureCode::TransportFailure));
    }
    let mut value = String::with_capacity(option.len() + path.len() + 4);
    value.push_str(option);
    value.push_str("=\"");
    for character in path.chars() {
        if matches!(character, '\"' | '\\') {
            value.push('\\');
        }
        value.push(character);
    }
    value.push('\"');
    Ok(value.into())
}
async fn run_child(
    program: &Path,
    args: &[std::ffi::OsString],
    stdin_bytes: &[u8],
    working_dir: &Path,
    deadline: Duration,
) -> Result<ProcessOutput, RemoteFailure> {
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .env(
            "HOME",
            dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")),
        )
        .env("PATH", openssh_path())
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .current_dir(working_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
    let pid = child.id();
    let mut group_guard = ProcessGroupDropGuard { pid, armed: true };
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
    if !stdin_bytes.is_empty() && stdin.write_all(stdin_bytes).await.is_err() {
        let _ = stdin.shutdown().await;
        terminate_child(&mut child, pid).await;
        group_guard.armed = false;
        return Err(RemoteFailure::new(RemoteFailureCode::TransportFailure));
    }
    drop(stdin);
    let stdout_task = tokio::spawn(read_capped(stdout));
    let stderr_task = tokio::spawn(read_capped(stderr));
    let completed = timeout(deadline, async {
        let status = child.wait().await;
        let (stdout, stderr) = tokio::join!(stdout_task, stderr_task);
        // A join error and an IO error are both a transport failure; flatten
        // both layers so the match below has one arm per outcome.
        (
            status,
            stdout.ok().and_then(|result| result.ok()),
            stderr.ok().and_then(|result| result.ok()),
        )
    })
    .await;
    match completed {
        Ok((Ok(status), Some(stdout), Some(stderr))) => {
            group_guard.armed = false;
            Ok(ProcessOutput {
                status,
                stdout,
                stderr,
            })
        }
        Ok(_) => Err(RemoteFailure::new(RemoteFailureCode::TransportFailure)),
        Err(_) => {
            terminate_child(&mut child, pid).await;
            group_guard.armed = false;
            Err(RemoteFailure::new(RemoteFailureCode::Timeout))
        }
    }
}

async fn read_capped<R: AsyncRead + Unpin>(mut reader: R) -> io::Result<Vec<u8>> {
    let mut kept = Vec::with_capacity(4096);
    let mut buffer = [0u8; 4096];
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        let remaining = OUTPUT_LIMIT.saturating_sub(kept.len());
        kept.extend_from_slice(&buffer[..count.min(remaining)]);
    }
    Ok(kept)
}

/// A process-group signal expressed as intent, so no call site names a platform constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupSignal {
    Terminate,
    Kill,
}

async fn terminate_child(child: &mut Child, pid: Option<u32>) {
    signal_group(pid, GroupSignal::Terminate);
    let _ = timeout(Duration::from_millis(100), child.wait()).await;
    signal_group(pid, GroupSignal::Kill);
    if timeout(Duration::from_secs(1), child.wait()).await.is_err() {
        let _ = child.start_kill();
        let _ = timeout(Duration::from_secs(1), child.wait()).await;
    }
}

struct ProcessGroupDropGuard {
    pid: Option<u32>,
    armed: bool,
}
impl Drop for ProcessGroupDropGuard {
    fn drop(&mut self) {
        if self.armed {
            signal_group(self.pid, GroupSignal::Kill);
        }
    }
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn signal_group(pid: Option<u32>, intent: GroupSignal) {
    let signal = match intent {
        GroupSignal::Terminate => libc::SIGTERM,
        GroupSignal::Kill => libc::SIGKILL,
    };
    if let Some(pid) = pid {
        let _ = unsafe { libc::kill(-(pid as libc::pid_t), signal) };
    }
}
#[cfg(not(unix))]
fn signal_group(_pid: Option<u32>, _signal: GroupSignal) {}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> Result<(), RemoteFailure> {
    fs::create_dir_all(path)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let metadata = fs::symlink_metadata(path)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
    let metadata = fs::symlink_metadata(path)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
    if metadata.mode() & 0o077 != 0 {
        return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid));
    }
    Ok(())
}
#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> Result<(), RemoteFailure> {
    fs::create_dir_all(path)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?;
    if !fs::symlink_metadata(path)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))?
        .is_dir()
    {
        return Err(RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid));
    }
    Ok(())
}

#[cfg(unix)]
fn set_private_file(file: &fs::File) -> Result<(), RemoteFailure> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TrustStoreInvalid))
}
#[cfg(not(unix))]
fn set_private_file(_file: &fs::File) -> Result<(), RemoteFailure> {
    Ok(())
}

#[cfg(target_os = "windows")]
fn executable_name(name: &str) -> String {
    format!("{name}.exe")
}
#[cfg(not(target_os = "windows"))]
fn executable_name(name: &str) -> String {
    name.to_owned()
}
#[cfg(target_os = "windows")]
fn openssh_bin_dir() -> PathBuf {
    std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:/Windows"))
        .join("System32")
        .join("OpenSSH")
}
#[cfg(not(target_os = "windows"))]
fn openssh_bin_dir() -> PathBuf {
    PathBuf::from("/usr/bin")
}
#[cfg(target_os = "windows")]
fn openssh_path() -> &'static str {
    "C:/Windows/System32/OpenSSH;C:/Windows/System32"
}
#[cfg(unix)]
fn openssh_path() -> &'static str {
    "/usr/bin:/bin:/usr/sbin:/sbin"
}
#[cfg(not(any(unix, target_os = "windows")))]
fn openssh_path() -> &'static str {
    "/usr/bin:/bin"
}

fn parse_keyscan_output(output: &[u8]) -> Result<Vec<ScannedKey>, RemoteFailure> {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    let text = std::str::from_utf8(output)
        .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
    let mut keys = Vec::new();
    for line in text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let mut fields = line.split_whitespace();
        let (Some(_host), Some(_kind), Some(encoded)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let key = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| RemoteFailure::new(RemoteFailureCode::TransportFailure))?;
        if key.is_empty() {
            continue;
        }
        let digest = Sha256::digest(key);
        keys.push(ScannedKey {
            fingerprint: format!(
                "SHA256:{}",
                base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
            ),
        });
    }
    if keys.is_empty() {
        return Err(RemoteFailure::new(RemoteFailureCode::UnknownHostKey));
    }
    keys.sort_by(|a, b| a.fingerprint.cmp(&b.fingerprint));
    keys.dedup_by(|a, b| a.fingerprint == b.fingerprint);
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn process_is_running(pid: i32) -> bool {
        let pid = pid.to_string();
        let Ok(output) = std::process::Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", &pid])
            .output()
        else {
            return true;
        };
        let state = String::from_utf8_lossy(&output.stdout);
        !state.trim().is_empty() && !state.trim().starts_with('Z')
    }

    #[test]
    fn keyscan_fingerprints_are_sha256_and_hide_key_material() {
        let parsed = parse_keyscan_output(b"example.invalid ssh-ed25519 AQIDBA==\n").unwrap();
        assert_eq!(parsed.len(), 1);
        assert!(parsed[0].fingerprint.starts_with("SHA256:"));
        assert!(!parsed[0].fingerprint.contains("AQIDBA=="));
    }
    #[test]
    fn keyscan_without_keys_is_not_trust_evidence() {
        assert_eq!(
            parse_keyscan_output(b"# empty\n").unwrap_err().code,
            RemoteFailureCode::UnknownHostKey
        );
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn fake_ssh_receives_pinned_argv_for_both_config_sources() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::Builder::new()
            .prefix("remote ssh ")
            .tempdir()
            .unwrap();
        let fake = tmp.path().join("ssh-fake");
        let fake_script = r#"#!/bin/sh
printf '%s\n' "$@"
"#;
        fs::write(&fake, fake_script).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        let launcher = RemoteLauncher::with_programs(
            tmp.path().to_path_buf(),
            fake,
            PathBuf::from("/usr/bin/ssh-keyscan"),
        );

        let mut codegg = HostDescriptor::new("codegg.invalid");
        codegg.port = 2222;
        codegg.user = Some("builder".into());
        codegg.identity = Some(IdentityReference::File(PathBuf::from("/keys/build")));
        let mut codegg_agent = codegg.clone();
        codegg_agent.identity = Some(IdentityReference::AgentSocket(PathBuf::from(
            "/run/codegg agent\"sock",
        )));
        let mut system = HostDescriptor::new("ssh-alias");
        system.config_source = ConfigSource::System;
        let cases = [
            (codegg, true, false),
            (codegg_agent, true, true),
            (system, false, false),
        ];
        let mut control_paths = Vec::new();
        for (host, uses_codegg_config, uses_agent) in cases {
            let output = launcher
                .run_ssh(&host, &[], HostKeyPolicy::Strict, &["true"])
                .await
                .unwrap();
            let args = String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let has_option = |value: &str| {
                args.windows(2)
                    .any(|pair| pair[0] == "-o" && pair[1] == value)
            };
            for pin in [
                "BatchMode=yes",
                "StrictHostKeyChecking=yes",
                "PermitLocalCommand=no",
                "ForwardAgent=no",
                "ForwardX11=no",
                "ControlMaster=auto",
                "ControlPersist=60",
                "ConnectTimeout=10",
                "ServerAliveInterval=5",
                "ServerAliveCountMax=2",
                "GlobalKnownHostsFile=/dev/null",
                "RequestTTY=no",
                "ClearAllForwardings=yes",
                "PasswordAuthentication=no",
                "KbdInteractiveAuthentication=no",
                "PubkeyAuthentication=yes",
            ] {
                assert!(has_option(pin), "missing {pin}: {args:?}");
            }
            let known_hosts = launcher.known_hosts_path(host.config_source).unwrap();
            assert!(has_option(&format!(
                "UserKnownHostsFile=\"{}\"",
                known_hosts.display()
            )));
            assert!(!args.iter().any(|arg| arg.contains("accept-new")
                || arg.contains("StrictHostKeyChecking=no")
                || arg == "ForwardAgent=yes"));
            assert_eq!(args.last().map(String::as_str), Some("true"));
            if uses_codegg_config {
                assert!(args
                    .windows(2)
                    .any(|pair| pair[0] == "-F" && pair[1].contains("remote/config/connection-")));
                assert!(args
                    .windows(2)
                    .any(|pair| pair[0] == "-p" && pair[1] == "2222"));
                control_paths.push(
                    args.iter()
                        .find(|arg| arg.starts_with("ControlPath="))
                        .unwrap()
                        .clone(),
                );
                if uses_agent {
                    assert!(has_option("IdentityFile=none"));
                    assert!(has_option("IdentityAgent=\"/run/codegg agent\\\"sock\""));
                    assert!(has_option("IdentitiesOnly=no"));
                } else {
                    assert!(has_option("IdentitiesOnly=yes"));
                    assert!(has_option("IdentityAgent=none"));
                }
            } else {
                assert!(!args.iter().any(|arg| arg == "-F"));
                assert!(!args.windows(2).any(|pair| pair[0] == "-p"));
            }
        }
        assert_ne!(
            control_paths[0], control_paths[1],
            "credential references must not share a master"
        );
    }
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn future_drop_kills_forked_process_group() {
        use std::{os::unix::fs::PermissionsExt, time::Instant};
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("ssh-fake");
        let pid_file = tmp.path().join("child.pid");
        fs::write(
            &fake,
            format!(
                "#!/bin/sh\nsleep 30 &\necho $! > '{}'\nwait\n",
                pid_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        let launcher = RemoteLauncher::with_programs(
            tmp.path().to_path_buf(),
            fake,
            PathBuf::from("/usr/bin/ssh-keyscan"),
        );
        let task = tokio::spawn(async move {
            let host = HostDescriptor::new("example.invalid");
            launcher
                .run_ssh(&host, &[], HostKeyPolicy::Strict, &["true"])
                .await
        });
        let start = Instant::now();
        while !pid_file.exists() && start.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let pid: i32 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        task.abort();
        let _ = task.await;
        let stop = Instant::now() + Duration::from_secs(2);
        while Instant::now() < stop {
            if !process_is_running(pid) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        panic!("forked SSH child {pid} survived cancellation");
    }

    #[cfg(unix)]
    fn write_fake_ssh(path: &Path, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(unix)]
    fn capture_lines(output: &[u8]) -> Vec<String> {
        String::from_utf8_lossy(output)
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[cfg(unix)]
    fn arg_values(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .filter_map(|line| line.strip_prefix("ARG="))
            .map(str::to_owned)
            .collect()
    }

    #[cfg(unix)]
    fn env_value(lines: &[String], key: &str) -> Option<String> {
        let prefix = format!("ENV_{key}=");
        lines
            .iter()
            .find_map(|line| line.strip_prefix(&prefix))
            .map(str::to_owned)
    }

    #[cfg(unix)]
    fn has_option(args: &[String], value: &str) -> bool {
        args.windows(2)
            .any(|pair| pair[0] == "-o" && pair[1] == value)
    }

    #[cfg(unix)]
    fn config_path_from_args(args: &[String]) -> Option<PathBuf> {
        args.windows(2)
            .find(|pair| pair[0] == "-F")
            .map(|pair| PathBuf::from(&pair[1]))
    }

    #[test]
    fn node_command_defaults_to_path_codegg_and_refuses_injection() {
        assert_eq!(
            node_command(None).unwrap(),
            vec!["codegg", "node", "--proxy"]
        );
        assert_eq!(
            node_command(Some("/opt/codegg/bin/codegg")).unwrap(),
            vec!["/opt/codegg/bin/codegg", "node", "--proxy"]
        );
        for bad in [
            "",
            "   ",
            "bin/codegg",
            "codegg node",
            "/opt/../codegg",
            "/opt//codegg",
            "/opt/codegg;rm -rf /",
            "/opt/code\ngg",
            "/opt/codegg && true",
        ] {
            assert_eq!(
                node_command(Some(bad)).unwrap_err().code,
                RemoteFailureCode::InvalidHost,
                "node binary should be refused"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn node_proxy_passwordless_pins_batch_mode_without_askpass() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("ssh-fake");
        write_fake_ssh(
            &fake,
            r#"#!/bin/sh
for a in "$@"; do printf 'ARG=%s\n' "$a"; done
printf 'ENV_SSH_ASKPASS=%s\n' "${SSH_ASKPASS-<unset>}"
printf 'ENV_SSH_ASKPASS_REQUIRE=%s\n' "${SSH_ASKPASS_REQUIRE-<unset>}"
printf 'ENV_DISPLAY=%s\n' "${DISPLAY-<unset>}"
printf 'ENV_CODEGG_REMOTE_ASKPASS_FILE=%s\n' "${CODEGG_REMOTE_ASKPASS_FILE-<unset>}"
"#,
        );
        let launcher = RemoteLauncher::with_programs(
            tmp.path().to_path_buf(),
            fake,
            PathBuf::from("/usr/bin/ssh-keyscan"),
        );
        let mut host = HostDescriptor::new("node.invalid");
        host.user = Some("builder".into());
        host.identity = Some(IdentityReference::File(PathBuf::from("/keys/build")));
        let mut process = launcher
            .spawn_node_proxy(
                &host,
                Some("/opt/codegg/bin/codegg"),
                NodeAuth::Passwordless,
            )
            .await
            .unwrap();
        let mut stdout = process.stdout.take().unwrap();
        let mut output = Vec::new();
        stdout.read_to_end(&mut output).await.unwrap();
        let status = process.wait().await.unwrap();
        assert!(status.success());
        let lines = capture_lines(&output);
        let args = arg_values(&lines);
        for pin in [
            "BatchMode=yes",
            "StrictHostKeyChecking=yes",
            "PasswordAuthentication=no",
            "KbdInteractiveAuthentication=no",
            "PubkeyAuthentication=yes",
            "PermitLocalCommand=no",
            "ForwardAgent=no",
            "GlobalKnownHostsFile=/dev/null",
            "RequestTTY=no",
            "ClearAllForwardings=yes",
        ] {
            assert!(has_option(&args, pin), "missing {pin}: {args:?}");
        }
        assert!(!has_option(&args, "BatchMode=no"));
        assert!(!has_option(&args, "PasswordAuthentication=yes"));
        assert!(!args.iter().any(|arg| {
            arg.starts_with("NumberOfPasswordPrompts=")
                || arg == "PreferredAuthentications=password"
                || arg.contains("accept-new")
                || arg == "StrictHostKeyChecking=no"
        }));
        let tail: Vec<&str> = args[args.len() - 3..].iter().map(String::as_str).collect();
        assert_eq!(tail, ["/opt/codegg/bin/codegg", "node", "--proxy"]);
        assert_eq!(env_value(&lines, "SSH_ASKPASS").as_deref(), Some("<unset>"));
        assert_eq!(
            env_value(&lines, "SSH_ASKPASS_REQUIRE").as_deref(),
            Some("<unset>")
        );
        assert_eq!(env_value(&lines, "DISPLAY").as_deref(), Some("<unset>"));
        assert_eq!(
            env_value(&lines, "CODEGG_REMOTE_ASKPASS_FILE").as_deref(),
            Some("<unset>")
        );
        assert!(!tmp.path().join("remote").join("askpass").exists());
        let config = config_path_from_args(&args).expect("codegg config writes -F");
        assert!(config
            .to_string_lossy()
            .contains("remote/config/connection-"));
        assert!(!config.exists(), "config guard must remove its temp file");
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn node_proxy_password_fallback_sets_bounded_askpass_and_cleans_on_terminate() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::Instant;
        use tokio::io::{AsyncBufReadExt, BufReader};
        const SECRET: &str = "unit-test-fallback-value";
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("ssh-fake");
        let pid_file = tmp.path().join("child.pid");
        let script = format!(
            r#"#!/bin/sh
for a in "$@"; do printf 'ARG=%s\n' "$a"; done
printf 'ENV_SSH_ASKPASS=%s\n' "${{SSH_ASKPASS-<unset>}}"
printf 'ENV_SSH_ASKPASS_REQUIRE=%s\n' "${{SSH_ASKPASS_REQUIRE-<unset>}}"
printf 'ENV_DISPLAY=%s\n' "${{DISPLAY-<unset>}}"
printf 'ENV_CODEGG_REMOTE_ASKPASS_FILE=%s\n' "${{CODEGG_REMOTE_ASKPASS_FILE-<unset>}}"
sleep 30 &
echo $! > "{}"
wait
"#,
            pid_file.display()
        );
        write_fake_ssh(&fake, &script);
        let launcher = RemoteLauncher::with_programs(
            tmp.path().to_path_buf(),
            fake,
            PathBuf::from("/usr/bin/ssh-keyscan"),
        );
        let mut host = HostDescriptor::new("node.invalid");
        host.user = Some("builder".into());
        host.identity = Some(IdentityReference::File(PathBuf::from("/keys/build")));
        let mut process = launcher
            .spawn_node_proxy(&host, None, NodeAuth::PasswordFallback(SECRET))
            .await
            .unwrap();
        let stdout = process.stdout.take().unwrap();
        let mut reader = BufReader::new(stdout).lines();
        let mut lines = Vec::new();
        let mut handoff = None;
        while let Some(line) = tokio::time::timeout(Duration::from_secs(2), reader.next_line())
            .await
            .unwrap()
            .unwrap()
        {
            if let Some(path) = line.strip_prefix("ENV_CODEGG_REMOTE_ASKPASS_FILE=") {
                handoff = Some(PathBuf::from(path));
                lines.push(line);
                break;
            }
            lines.push(line);
        }
        let handoff = handoff.expect("fallback must pass a handoff path");
        let args = arg_values(&lines);
        for pin in [
            "BatchMode=no",
            "NumberOfPasswordPrompts=1",
            "PasswordAuthentication=yes",
            "KbdInteractiveAuthentication=no",
            "PreferredAuthentications=password",
            "StrictHostKeyChecking=yes",
            "PubkeyAuthentication=yes",
            "PermitLocalCommand=no",
            "ForwardAgent=no",
            "GlobalKnownHostsFile=/dev/null",
            "RequestTTY=no",
            "ClearAllForwardings=yes",
        ] {
            assert!(has_option(&args, pin), "missing {pin}: {args:?}");
        }
        assert!(!has_option(&args, "BatchMode=yes"));
        assert!(!has_option(&args, "PasswordAuthentication=no"));
        assert!(!args.iter().any(|arg| arg.contains("accept-new")
            || arg == "StrictHostKeyChecking=no"
            || arg == "ForwardAgent=yes"));
        let tail: Vec<&str> = args[args.len() - 3..].iter().map(String::as_str).collect();
        assert_eq!(tail, ["codegg", "node", "--proxy"]);
        let askpass = env_value(&lines, "SSH_ASKPASS").unwrap();
        assert_eq!(
            Path::new(&askpass),
            std::env::current_exe().unwrap().as_path()
        );
        assert_eq!(
            env_value(&lines, "SSH_ASKPASS_REQUIRE").as_deref(),
            Some("force")
        );
        assert_eq!(env_value(&lines, "DISPLAY").as_deref(), Some("codegg:0"));
        let captured = lines.join("\n");
        assert!(
            !captured.contains(SECRET),
            "secret leaked into child output"
        );
        assert!(!args.iter().any(|arg| arg.contains(SECRET)));
        assert!(handoff.starts_with(tmp.path().join("remote").join("askpass")));
        let file_meta = fs::symlink_metadata(&handoff).unwrap();
        assert!(file_meta.is_file());
        assert_eq!(file_meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read(&handoff).unwrap(), SECRET.as_bytes());
        let dir_meta = fs::symlink_metadata(handoff.parent().unwrap()).unwrap();
        assert_eq!(dir_meta.permissions().mode() & 0o777, 0o700);
        let config = config_path_from_args(&args).expect("codegg config writes -F");
        assert!(config.exists());
        let start = Instant::now();
        while !pid_file.exists() && start.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let pid: i32 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        process.terminate().await;
        assert!(!handoff.exists(), "terminate must remove the handoff file");
        assert!(!config.exists(), "terminate must remove the config guard");
        let stop = Instant::now() + Duration::from_secs(2);
        while Instant::now() < stop {
            if !process_is_running(pid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        assert!(!process_is_running(pid), "forked SSH child {pid} survived");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn node_proxy_fallback_handoff_is_removed_after_exit() {
        const SECRET: &str = "unit-test-exit-value";
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("ssh-fake");
        write_fake_ssh(
            &fake,
            r#"#!/bin/sh
printf 'ENV_CODEGG_REMOTE_ASKPASS_FILE=%s\n' "${CODEGG_REMOTE_ASKPASS_FILE-<unset>}"
exit 0
"#,
        );
        let launcher = RemoteLauncher::with_programs(
            tmp.path().to_path_buf(),
            fake,
            PathBuf::from("/usr/bin/ssh-keyscan"),
        );
        let mut host = HostDescriptor::new("node.invalid");
        host.identity = Some(IdentityReference::File(PathBuf::from("/keys/build")));
        let mut process = launcher
            .spawn_node_proxy(&host, None, NodeAuth::PasswordFallback(SECRET))
            .await
            .unwrap();
        let mut stdout = process.stdout.take().unwrap();
        let mut output = Vec::new();
        stdout.read_to_end(&mut output).await.unwrap();
        let status = process.wait().await.unwrap();
        assert!(status.success());
        let lines = capture_lines(&output);
        let handoff = PathBuf::from(env_value(&lines, "CODEGG_REMOTE_ASKPASS_FILE").unwrap());
        assert!(handoff.starts_with(tmp.path().join("remote").join("askpass")));
        assert!(!handoff.exists(), "wait must remove the handoff file");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn invalid_node_binary_is_refused_before_any_spawn_or_handoff() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("ssh-fake");
        let marker = tmp.path().join("spawned");
        write_fake_ssh(&fake, &format!("#!/bin/sh\ntouch '{}'\n", marker.display()));
        let launcher = RemoteLauncher::with_programs(
            tmp.path().to_path_buf(),
            fake,
            PathBuf::from("/usr/bin/ssh-keyscan"),
        );
        let mut host = HostDescriptor::new("node.invalid");
        host.identity = Some(IdentityReference::File(PathBuf::from("/keys/build")));
        let failure = launcher
            .spawn_node_proxy(
                &host,
                Some("/opt/codegg;evil"),
                NodeAuth::PasswordFallback("unit-test"),
            )
            .await
            .err()
            .expect("invalid node binary must be refused");
        assert_eq!(failure.code, RemoteFailureCode::InvalidHost);
        assert!(
            !marker.exists(),
            "ssh must not spawn for an invalid node command"
        );
        assert!(!tmp.path().join("remote").join("askpass").exists());
    }
}

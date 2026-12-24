//! Tool-specific manifests, isolated installs and the protocol v1 subprocess boundary.
use crate::{
    DetectResponse, Finding, HelloResponse, Input, PluginManifest, PluginName, PluginRequest,
    Settings,
    domain::{Label, RequestId, VersionRange},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Receiver},
    },
    time::Duration,
};

#[derive(Debug, Clone)]
pub(crate) struct DiscoveredPlugin {
    pub manifest: ValidatedManifest,
    pub directory: PathBuf,
    pub labels: Vec<Label>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(transparent)]
pub(crate) struct ValidatedManifest(PluginManifest);
impl std::ops::Deref for ValidatedManifest {
    type Target = PluginManifest;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginStatus {
    pub name: crate::PluginName,
    pub version: semver::Version,
    pub environment: PathBuf,
    pub installed: InstallationState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "bool", into = "bool")]
pub enum InstallationState {
    Ready,
    Missing,
}
impl From<bool> for InstallationState {
    fn from(value: bool) -> Self {
        if value { Self::Ready } else { Self::Missing }
    }
}
impl From<InstallationState> for bool {
    fn from(value: InstallationState) -> Self {
        value == InstallationState::Ready
    }
}

/// Where a plugin directory was found: named by `plugins.paths`, or shipped beside the executable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Configured,
    Bundled,
}

pub(crate) fn discover(
    root: &Path,
    settings: &Settings,
) -> Result<BTreeMap<PluginName, DiscoveredPlugin>> {
    let mut plugins = BTreeMap::new();
    let configured = settings.paths(crate::config::SettingKey::PluginsPaths, root);
    let bundled = bundled_directory();
    for (parent, origin) in configured
        .into_iter()
        .map(|parent| (parent, Origin::Configured))
        .chain(bundled.into_iter().map(|parent| (parent, Origin::Bundled)))
    {
        for entry in std::fs::read_dir(&parent)
            .with_context(|| format!("reading plugin directory {}", parent.display()))?
        {
            let directory = entry?.path();
            let file = directory.join("oneanonymizer-plugin.toml");
            if !file.is_file() {
                continue;
            }
            let manifest: PluginManifest = toml::from_str(&std::fs::read_to_string(&file)?)?;
            let name: PluginName = manifest.name.parse()?;
            // A configured directory's plugin replaces the bundled one of the same name.
            if origin == Origin::Bundled && plugins.contains_key(&name) {
                continue;
            }
            semver::Version::parse(&manifest.version)?;
            let labels = manifest
                .labels
                .iter()
                .cloned()
                .map(Label::try_from)
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                !manifest.command.is_empty() && manifest.command.iter().all(|v| !v.is_empty()),
                "plugin {} has empty command",
                manifest.name
            );
            if let Some(label) = manifest.spans.keys().find(|l| !manifest.labels.contains(l)) {
                bail!(
                    "plugin {} spans name undeclared label {label}",
                    manifest.name
                );
            }
            ensure!(
                manifest.install.post_install.iter().all(|c| !c.is_empty()),
                "empty post-install command"
            );
            for argv in std::iter::once(&manifest.command).chain(&manifest.install.post_install) {
                validate_executable(&argv[0])?;
            }
            for requirement in &manifest.install.requirements {
                ensure!(
                    !requirement.starts_with('-'),
                    "plugin requirement must not be an option: {requirement}"
                );
                ensure!(
                    requirement
                        .split_once("==")
                        .is_some_and(|(package, version)| {
                            !package.is_empty()
                                && package
                                    .chars()
                                    .all(|c| c.is_ascii_alphanumeric() || "-_.[],".contains(c))
                                && !version.is_empty()
                                && version
                                    .chars()
                                    .all(|c| c.is_ascii_alphanumeric() || ".!+_-".contains(c))
                        })
                        || directory.join(requirement).exists(),
                    "plugin requirements must be pinned: {requirement}"
                );
            }

            ensure!(
                plugins
                    .insert(
                        name.clone(),
                        DiscoveredPlugin {
                            manifest: ValidatedManifest(manifest),
                            directory,
                            labels
                        }
                    )
                    .is_none(),
                "duplicate plugin {name}"
            );
        }
    }
    Ok(plugins)
}

/// The plugins an installed distribution ships beside its executable:
/// `<prefix>/share/oneanonymizer/plugins`, where the executable is in `<prefix>/bin`
/// (`Scripts` on Windows). Absent for a bare binary.
fn bundled_directory() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?.canonicalize().ok()?;
    let directory = executable
        .parent()?
        .parent()?
        .join("share")
        .join("oneanonymizer")
        .join("plugins");
    directory.is_dir().then_some(directory)
}

pub(crate) fn environment(root: &Path, settings: &Settings, manifest: &PluginManifest) -> PathBuf {
    settings
        .path(crate::config::SettingKey::PluginsData, root)
        .join("plugins")
        .join(&manifest.name)
        .join(&manifest.version)
}
fn bin_dir(environment: &Path) -> PathBuf {
    environment.join(if cfg!(windows) { "Scripts" } else { "bin" })
}
fn validate_executable(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name != "."
            && name != ".."
            && !name.contains(['/', '\\'])
            && !Path::new(name).is_absolute()
            && !name.contains(':'),
        "plugin executable must be a file name: {name}"
    );
    Ok(())
}
fn executable_in(bin: &Path, name: &str) -> PathBuf {
    bin.join(if cfg!(windows) && !name.ends_with(".exe") {
        format!("{name}.exe")
    } else {
        name.into()
    })
}
fn executable(environment: &Path, name: &str) -> PathBuf {
    executable_in(&bin_dir(environment), name)
}
/// The resolved path, without Windows' `\\?\` prefix where it is a plain drive path, so a
/// Python launcher started from it finds its environment as it would from the unresolved one.
fn resolved(path: &Path) -> Result<PathBuf> {
    let canonical = path.canonicalize()?;
    if cfg!(windows)
        && let Some(plain) = canonical.to_str().and_then(|p| p.strip_prefix(r"\\?\"))
        && plain.as_bytes().get(1..3) == Some(b":\\")
    {
        return Ok(PathBuf::from(plain));
    }
    Ok(canonical)
}
fn plugin_command(plugin: &DiscoveredPlugin, env: &Path, argv: &[String]) -> Result<Command> {
    let first = argv.first().context("empty plugin command")?;
    validate_executable(first)?;
    // A symlink, or on Windows a junction, in place of the bin directory resolves elsewhere.
    let canonical_env = resolved(env)?;
    let canonical_bin = resolved(&bin_dir(env))?;
    ensure!(
        canonical_bin.starts_with(&canonical_env),
        "plugin bin directory escapes environment"
    );
    // Launched through the directory the check approved, so both name the same file.
    let binary = executable_in(&canonical_bin, first);
    ensure!(
        binary.is_file(),
        "plugin {} command {} missing from environment",
        plugin.manifest.name,
        first
    );
    let mut cmd = Command::new(binary);
    cmd.args(&argv[1..])
        .current_dir(env.join("adapter"))
        .env("VIRTUAL_ENV", env);
    let mut paths = vec![canonical_bin];
    if let Some(path) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&path));
    }
    cmd.env("PATH", std::env::join_paths(paths)?);
    cmd.env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME")
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONIOENCODING", "utf-8");
    Ok(cmd)
}
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        ensure!(
            !entry.file_type()?.is_symlink(),
            "symlinks are not allowed in plugin bundles"
        );
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub fn plugins_list(root: &Path, settings: &Settings) -> Result<Vec<PluginStatus>> {
    Ok(discover(root, settings)?
        .values()
        .map(|p| {
            let environment = environment(root, settings, &p.manifest);
            PluginStatus {
                name: p.manifest.name.parse().expect("discovery validates names"),
                version: semver::Version::parse(&p.manifest.version)
                    .expect("discovery validates versions"),
                installed: environment.join("installed.json").is_file().into(),
                environment,
            }
        })
        .collect())
}

pub fn plugins_check(root: &Path, settings: &Settings) -> Result<Vec<PluginStatus>> {
    let statuses = plugins_list(root, settings)?;
    for status in &statuses {
        ensure!(
            status.installed == InstallationState::Ready,
            "plugin {} environment missing; run oneanonymizer plugins install {}",
            status.name,
            status.name
        );
    }
    for plugin in discover(root, settings)?.values() {
        Session::start(root, settings, plugin)?.shutdown()?;
    }
    Ok(statuses)
}

pub fn plugins_install(
    root: &Path,
    settings: &Settings,
    // llmlint: ignore[invalid_states_unrepresentable] a110 preserves this fixed public SDK signature; each name is immediately converted to PluginName before lookup or execution.
    names: &[String],
) -> Result<Vec<PluginStatus>> {
    let available = discover(root, settings)?;
    for name in names {
        let name: crate::PluginName = name.parse()?;
        let plugin = available
            .get(&name)
            .with_context(|| format!("unknown plugin {name}"))?;
        let env = environment(root, settings, &plugin.manifest);
        if env.join("installed.json").is_file() {
            continue;
        }
        std::fs::create_dir_all(&env)?;
        let output = Command::new("uv")
            .args([
                "venv",
                "--clear",
                "--python",
                &plugin.manifest.install.python,
            ])
            .arg(&env)
            .output()?;
        ensure!(
            output.status.success(),
            "uv environment for {name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        copy_tree(&plugin.directory, &env.join("adapter"))?;
        if !plugin.manifest.install.requirements.is_empty() {
            let mut command = Command::new("uv");
            command
                .args(["pip", "install", "--python"])
                .arg(executable(&env, "python"))
                .current_dir(&plugin.directory);
            if plugin
                .manifest
                .install
                .requirements
                .iter()
                .all(|requirement| plugin.directory.join(requirement).exists())
            {
                command.arg("--no-index");
            }
            for url in &plugin.manifest.install.index_urls {
                command.args(["--index", url]);
            }
            command
                .arg("--")
                .args(&plugin.manifest.install.requirements);
            let output = command.output()?;
            ensure!(
                output.status.success(),
                "uv install for {name}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        for argv in &plugin.manifest.install.post_install {
            let output = plugin_command(plugin, &env, argv)?.output()?;
            ensure!(
                output.status.success(),
                "post-install for {name}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        std::fs::write(
            env.join("installed.json"),
            serde_json::to_vec(&plugin.manifest)?,
        )?;
    }
    plugins_list(root, settings)
}

pub(crate) fn check_range(plugin: &DiscoveredPlugin, range: Option<&VersionRange>) -> Result<()> {
    if let Some(range) = range {
        let version = semver::Version::parse(&plugin.manifest.version)?;
        ensure!(
            range.matches(&version),
            "plugin {} version {} does not match @{range}",
            plugin.manifest.name,
            version
        );
    }
    ensure!(
        plugin.manifest.protocols.contains(&1),
        "no common protocol: core [1], plugin {} {:?}",
        plugin.manifest.name,
        plugin.manifest.protocols
    );
    Ok(())
}

/// The end of a plugin's stderr, drained as it is written so the plugin never blocks on it.
struct StderrTail {
    bytes: Arc<Mutex<Vec<u8>>>,
    ended: Receiver<()>,
}
impl StderrTail {
    const MAX_BYTES: usize = 4096;
    const MAX_LINES: usize = 20;
    /// A child of the plugin's, or a plugin that closed only stdout, can hold stderr open.
    const DRAIN: Duration = Duration::from_secs(1);

    fn read(mut stderr: impl Read + Send + 'static) -> Self {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let (open, ended) = mpsc::channel();
        let kept = Arc::clone(&bytes);
        std::thread::spawn(move || {
            let _open: mpsc::Sender<()> = open;
            let mut chunk = [0; Self::MAX_BYTES];
            loop {
                let read = match stderr.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => read,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                kept.extend_from_slice(&chunk[..read]);
                let excess = kept.len().saturating_sub(Self::MAX_BYTES);
                kept.drain(..excess);
            }
        });
        Self { bytes, ended }
    }
    /// `failure` of a plugin that is ending, explained once the rest of its stderr is read.
    fn explain_end(&self, failure: String) -> anyhow::Error {
        let _ = self.ended.recv_timeout(Self::DRAIN);
        self.explain(failure)
    }
    /// `failure`, followed by the last lines the plugin has written to stderr, if any.
    fn explain(&self, failure: String) -> anyhow::Error {
        let bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<_> = text.trim_end().lines().collect();
        if lines.is_empty() {
            return anyhow::anyhow!(failure);
        }
        let last = lines[lines.len().saturating_sub(Self::MAX_LINES)..].join("\n  ");
        anyhow::anyhow!("{failure}; its last stderr lines:\n  {last}")
    }
}

pub(crate) struct Session {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<std::io::Result<String>>,
    stderr: StderrTail,
    timeout: Duration,
    name: crate::PluginName,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Session {
    pub(crate) fn start(
        root: &Path,
        settings: &Settings,
        plugin: &DiscoveredPlugin,
    ) -> Result<Self> {
        let env = environment(root, settings, &plugin.manifest);
        ensure!(
            env.join("installed.json").is_file(),
            "plugin {} environment missing; run oneanonymizer plugins install {}",
            plugin.manifest.name,
            plugin.manifest.name
        );
        let cmd = plugin_command(plugin, &env, &plugin.manifest.command)?;
        let mut session = Self::spawn(cmd, settings, plugin.manifest.name.parse()?)?;
        let value = session.hello()?;
        let offered = value.get("protocol").cloned().unwrap_or(Value::Null);
        ensure!(
            offered == 1 && plugin.manifest.protocols.contains(&1),
            "no common protocol: core [1], plugin {} [{}] (manifest {:?})",
            session.name,
            offered,
            plugin.manifest.protocols
        );
        let hello: HelloResponse =
            serde_json::from_value(value).context("malformed plugin handshake")?;
        ensure!(
            hello.name == plugin.manifest.name
                && hello.version == plugin.manifest.version
                && hello.labels == plugin.manifest.labels,
            "plugin handshake does not match manifest"
        );
        Ok(session)
    }
    /// A workflow's own command speaking protocol 1, started from the repository root with
    /// no manifest or environment; its handshake declares the labels it may report. A
    /// relative program with a directory in it names a file under the root, whatever
    /// directory the command was run from; a bare name is found on `PATH`.
    pub(crate) fn script<'a>(
        root: &Path,
        settings: &Settings,
        program: &str,
        args: impl IntoIterator<Item = &'a str>,
    ) -> Result<(Self, Vec<Label>)> {
        let path = Path::new(program);
        let mut cmd = if path.is_relative() && path.components().count() > 1 {
            Command::new(root.join(path))
        } else {
            Command::new(program)
        };
        cmd.args(args).current_dir(root);
        let mut session = Self::spawn(cmd, settings, "script".parse()?)
            .with_context(|| format!("starting script {program}"))?;
        let value = session.hello()?;
        ensure!(
            value.get("protocol") == Some(&Value::from(1)),
            "no common protocol: core [1], script {program}"
        );
        let hello: HelloResponse =
            serde_json::from_value(value).context("malformed script handshake")?;
        let labels = hello
            .labels
            .into_iter()
            .map(Label::try_from)
            .collect::<Result<Vec<_>>>()?;
        Ok((session, labels))
    }
    fn spawn(mut cmd: Command, settings: &Settings, name: PluginName) -> Result<Self> {
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            cmd.env(key, "http://127.0.0.1:9");
        }
        cmd.env("NO_PROXY", "").env("no_proxy", "");
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take().context("plugin stdin missing")?;
        let stdout = child.stdout.take().context("plugin stdout missing")?;
        let stderr = StderrTail::read(child.stderr.take().context("plugin stderr missing")?);
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
            stderr,
            timeout: Duration::from_secs(settings.timeout()),
            name,
        })
    }
    fn hello(&mut self) -> Result<Value> {
        self.send(&PluginRequest::Hello { protocols: vec![1] })?;
        self.receive()
    }
    fn send(&mut self, request: &PluginRequest) -> Result<()> {
        let mut line = serde_json::to_vec(request)?;
        line.push(b'\n');
        match self.stdin.write_all(&line) {
            // The plugin exited without reading the request.
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Err(self.crashed()),
            written => Ok(written?),
        }
    }
    fn crashed(&self) -> anyhow::Error {
        self.stderr
            .explain_end(format!("plugin {} crashed or closed stdout", self.name))
    }
    fn receive(&self) -> Result<Value> {
        match self.lines.recv_timeout(self.timeout) {
            Ok(line) => {
                Ok(crate::strict_json::parse(&line?).context("malformed JSON plugin response")?)
            }
            // On Windows a plugin that closes its stdout ends here: another handle on the pipe
            // outlives the closed one, so the pipe never reports its end.
            Err(mpsc::RecvTimeoutError::Timeout) => Err(self
                .stderr
                .explain(format!("plugin {} timed out", self.name))),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(self.crashed()),
        }
    }
    pub(crate) fn detect(
        &mut self,
        input: &Input,
        id: &RequestId,
        settings: &BTreeMap<String, Value>,
        labels: &[Label],
    ) -> Result<Vec<(Finding, Option<crate::workflow::Replacement>)>> {
        self.send(&PluginRequest::Detect {
            protocol: 1,
            id: id.as_str().into(),
            text: input.text.clone(),
            settings: settings.clone(),
        })?;
        let response: DetectResponse =
            serde_json::from_value(self.receive()?).context("malformed detect response")?;
        ensure!(response.id == id.as_str(), "plugin response id mismatch");
        response
            .findings
            .into_iter()
            .map(|f| {
                let label = Label::try_from(f.label)?;
                ensure!(
                    f.start < f.end
                        && f.end <= input.text.chars().count()
                        && f.score.is_finite()
                        && (0.0..=1.0).contains(&f.score)
                        && labels.contains(&label),
                    "invalid plugin finding span, label or score"
                );
                let replacement = f
                    .replacement
                    .map(crate::workflow::Replacement::new)
                    .transpose()?;
                Ok((
                    crate::matching::finding(input, f.start, f.end, &label, &self.name, f.score),
                    replacement,
                ))
            })
            .collect()
    }
    pub(crate) fn shutdown(mut self) -> Result<()> {
        self.send(&PluginRequest::Shutdown)?;
        let started = std::time::Instant::now();
        loop {
            if let Some(status) = self.child.try_wait()? {
                if status.success() {
                    return Ok(());
                }
                return Err(self
                    .stderr
                    .explain_end(format!("plugin {} crashed on shutdown", self.name)));
            }
            ensure!(
                started.elapsed() < self.timeout,
                "plugin {} timed out during shutdown",
                self.name
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

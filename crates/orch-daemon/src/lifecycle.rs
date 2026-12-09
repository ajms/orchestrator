use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use orch_agent::{
    AgentAdapter, Argv, LaunchSpec, Preset, ProfileRender, SandboxPaths, adapter_named,
};
use orch_config::{PresetError, RepoConfig, TrustHash, TrustItem, Untrusted, xdg};
use orch_core::{
    AgentState, ConversationId, Observation, PermissionMode, Phase, PhaseEvent, SessionId,
    chosen_title, random_title,
};
use orch_git::{BranchSource, SessionWorktree, slugify};
use orch_holder::SESSION_ENV;
use orch_protocol::{CreateSession, Reply, RequestError, TrustNeeded};
use orch_store::{NewSession, RepoRoot, SessionRecord};

use crate::agents::{Adapter, adapter_for, resolve_env};
use crate::branch::{BranchRequest, BranchTarget};
use crate::children::depth;
use crate::holder::Attach;
use crate::state::{Daemon, Live, gate_message, store_conversations};

pub(crate) const HOLDER_EXIT_WAIT: Duration = Duration::from_secs(5);
pub(crate) const PROMPT_FILE: &str = "prompt";
/// Exported to a Child Session's Agent: the id of its Parent Session.
pub(crate) const PARENT_SESSION_ENV: &str = "ORCH_PARENT_SESSION";
/// Ends the preamble a Child Session's initial prompt starts with.
pub(crate) const CHILD_PREAMBLE_END: &str = "\n\n---\n\n";

/// Tells a Child Session's Agent that it is one (ADR 0022), so it finishes
/// with `orch session done` and its parent's `orch session wait` returns.
pub(crate) fn child_preamble(
    parent: &str,
    parent_id: &SessionId,
    branch: &str,
    task: Option<&str>,
) -> String {
    let mut text = format!(
        "You are a Child Session of {parent} (id {}), working on its Branch {branch} in your own Worktree.",
        parent_id.as_str()
    );
    if let Some(task) = task {
        text.push_str(&format!(" You are working on its {task}."));
    }
    text.push_str(
        " When your work is finished, commit it and run `orch session done \"<summary>\"`; your parent decides whether to Land it. If you need the user, just ask.",
    );
    text.push_str(CHILD_PREAMBLE_END);
    text
}

/// The prompt without a Child Session's preamble.
pub(crate) fn strip_child_preamble(prompt: &str) -> &str {
    match prompt.split_once(CHILD_PREAMBLE_END) {
        Some((head, rest)) if head.starts_with("You are a Child Session of ") => rest,
        _ => prompt,
    }
}
const PORT_BASE_ENV: &str = "ORCH_PORT_BASE";
const CLICK_QUEUE: usize = 64;

pub(crate) struct Busy(Arc<Daemon>);

impl Busy {
    pub(crate) fn new(daemon: &Arc<Daemon>) -> Self {
        daemon.lock().busy += 1;
        Self(daemon.clone())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.lock().busy -= 1;
    }
}

pub(crate) async fn with_git<T, E>(
    repo: PathBuf,
    work: impl FnOnce(&orch_git::Repo) -> Result<T, E> + Send + 'static,
) -> Result<Result<T, E>, RequestError>
where
    T: Send + 'static,
    E: From<orch_git::Error> + Send + 'static,
{
    tokio::task::spawn_blocking(move || work(&orch_git::Repo::open(&repo)?))
        .await
        .map_err(refused)
}

pub(crate) fn refused(err: impl std::fmt::Display) -> RequestError {
    RequestError::Refused {
        message: err.to_string(),
    }
}

pub(crate) fn untrusted(repo: &Path, config: &RepoConfig) -> RequestError {
    match trust_needed(config) {
        Some(TrustNeeded { hash, items }) => RequestError::Untrusted {
            repo: repo.to_path_buf(),
            hash,
            items,
        },
        None => refused(Untrusted),
    }
}

pub(crate) fn trust_needed(config: &RepoConfig) -> Option<TrustNeeded> {
    config.trust_request().map(|request| TrustNeeded {
        hash: request.hash.as_str().into(),
        items: request.items.iter().map(describe).collect(),
    })
}

fn describe(item: &TrustItem) -> String {
    match item {
        TrustItem::SetupScript(script) => format!("Setup script: {script}"),
        TrustItem::TeardownScript(script) => format!("Teardown script: {script}"),
        TrustItem::Agent { name, binary, args } => match binary {
            Some(binary) => format!("Agent {name}: {binary} {}", args.join(" ")),
            None => format!("Agent {name} args: {}", args.join(" ")),
        },
        TrustItem::Preset(preset) => format!("Preset {}", preset.name),
        TrustItem::DefaultPreset(preset) => format!("default Preset {}", preset.name),
        TrustItem::SandboxPath { list, path } => format!("Sandbox {}: {path}", list.name()),
    }
}

pub(crate) fn new_session_id() -> Result<SessionId, RequestError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(refused)?;
    let id = uuid::Builder::from_random_bytes(bytes).into_uuid();
    SessionId::parse(&id.to_string()).map_err(|_| refused("generated an invalid Session id"))
}

pub(crate) fn session_env(record: &SessionRecord) -> Vec<(String, String)> {
    let mut env = vec![
        (SESSION_ENV.into(), record.id.as_str().into()),
        (
            "ORCH_WORKTREE".into(),
            record.worktree.to_string_lossy().into_owned(),
        ),
    ];
    if let Some(block) = record.port_block {
        env.push((PORT_BASE_ENV.into(), block.base.to_string()));
    }
    if let Some(parent) = &record.parent {
        env.push((PARENT_SESSION_ENV.into(), parent.as_str().into()));
    }
    env
}

impl Daemon {
    pub(crate) fn update(
        &self,
        id: &SessionId,
        change: impl FnOnce(&mut Live) -> Result<(), String>,
    ) -> Result<(), RequestError> {
        let mut state = self.lock();
        let live = state
            .sessions
            .get_mut(id)
            .ok_or(RequestError::UnknownSession)?;
        change(live).map_err(|message| RequestError::Refused { message })?;
        state.changed(id);
        Ok(())
    }

    pub(crate) fn snapshot(&self, id: &SessionId) -> Option<(SessionRecord, PathBuf)> {
        let state = self.lock();
        let live = state.sessions.get(id)?;
        Some((live.record.clone(), live.repo.clone()))
    }

    pub(crate) async fn repo_config(&self, repo: &Path) -> Result<RepoConfig, RequestError> {
        let known = repo.to_path_buf();
        let approval = self
            .store
            .call(move |store| match store.repo_by_path(&known)? {
                Some(repo) => store.trust_approval(repo.id),
                None => Ok(None),
            })
            .await?
            .map_err(refused)?;
        let loader = self.config.loader.clone();
        let repo = repo.to_path_buf();
        tokio::task::spawn_blocking(move || loader.repo(&repo, approval.as_ref()))
            .await
            .map_err(refused)?
            .map_err(refused)
    }

    pub(crate) async fn approve_trust(
        &self,
        repo: PathBuf,
        hash: String,
    ) -> Result<Reply, RequestError> {
        let loader = self.config.loader.clone();
        let (root, request) = tokio::task::spawn_blocking(move || {
            let root = RepoRoot::resolve(&repo).map_err(refused)?;
            let config = loader.repo(root.path(), None).map_err(refused)?;
            Ok::<_, RequestError>((root, config.trust_request()))
        })
        .await
        .map_err(refused)??;
        match request {
            Some(request) if request.hash.as_str() == hash => {}
            Some(_) => {
                return Err(refused(
                    "the Repo's config changed since it was shown; review it again",
                ));
            }
            None => return Err(refused("the Repo's config needs no Trust")),
        }
        self.store
            .call(move |store| {
                let repo = store.register_repo(&root)?;
                store.approve_trust(repo.id, &TrustHash::from_stored(hash))
            })
            .await?
            .map_err(refused)?;
        Ok(Reply::Done)
    }

    pub(crate) async fn create_session(
        self: &Arc<Self>,
        create: CreateSession,
    ) -> Result<Reply, RequestError> {
        self.create_session_on(create, None).await
    }

    /// `task` describes the parent's Task a Child Session works on.
    pub(crate) async fn create_session_on(
        self: &Arc<Self>,
        mut create: CreateSession,
        task: Option<String>,
    ) -> Result<Reply, RequestError> {
        let _busy = Busy::new(self);
        if let Some(parent) = &create.parent {
            if create.branch.is_some() || create.base.is_some() {
                return Err(refused(
                    "a Child Session gets a new Branch on its Parent Session's Branch",
                ));
            }
            let (_, repo) = self
                .snapshot(parent)
                .ok_or_else(|| refused("the Parent Session has ended"))?;
            create.repo = repo;
        }
        let _spawning = match &create.parent {
            Some(parent) => Some(self.reserve_child(parent)?),
            None => None,
        };
        let inside = create.repo.clone();
        let root = tokio::task::spawn_blocking(move || RepoRoot::resolve(&inside))
            .await
            .map_err(refused)?
            .map_err(refused)?;
        let _guard = self.repo_guard(root.path()).await;
        let target = match create.branch.as_deref() {
            Some(field) => Some(self.branch_target(root.path(), field).await?),
            None => None,
        };
        let daemon = self.clone();
        let live = tokio::task::spawn_blocking(move || daemon.prepare(create, target, task))
            .await
            .map_err(refused)??;
        let session = live.record.id.clone();
        self.lock().insert(live);
        tokio::spawn(self.clone().run_setup(session.clone()));
        Ok(Reply::Created { session })
    }

    fn prepare(
        &self,
        create: CreateSession,
        target: Option<BranchTarget>,
        task: Option<String>,
    ) -> Result<Live, RequestError> {
        let root = RepoRoot::resolve(&create.repo).map_err(refused)?;
        let registered = root.clone();
        let repo = self
            .store
            .call_blocking(move |store| store.register_repo(&registered))?
            .map_err(refused)?;
        let approval = self
            .store
            .call_blocking(move |store| store.trust_approval(repo.id))?
            .map_err(refused)?;
        let config = self
            .config
            .loader
            .repo(root.path(), approval.as_ref())
            .map_err(refused)?;
        let parent = match &create.parent {
            Some(id) => Some(self.parent_of_child(id)?),
            None => None,
        };
        let global = self.config.loader.global().map_err(refused)?;
        if let Some(parent) = &parent
            && parent.depth > global.max_child_depth
        {
            return Err(refused(format!(
                "Child Sessions nest at most {} levels deep",
                global.max_child_depth
            )));
        }
        let inherited_preset = parent.as_ref().map(|parent| parent.preset.as_str());
        let preset = select_preset(
            root.path(),
            &config,
            create.preset.as_deref().or(inherited_preset),
        )?;
        let preset_sandboxed = preset.sandboxed();
        if config.setup_script().is_err() {
            return Err(untrusted(root.path(), &config));
        }
        let picked = create
            .agent
            .as_deref()
            .or(parent.as_ref().map(|parent| parent.agent.as_str()));
        let agent = config
            .agent(picked.unwrap_or(config.default_agent()))
            .map_err(|_| untrusted(root.path(), &config))?;
        let adapter = match (adapter_for(&agent), picked) {
            (Err(err), Some(_)) => return Err(refused(err)),
            (adapter, _) => adapter.ok(),
        };
        if let Some(adapter) = adapter.as_ref().filter(|_| preset.sandboxed()) {
            let configured = sandbox_paths(root.path(), &config)?;
            self.probe_sandbox(None, root.path(), adapter.as_ref(), &configured)
                .map_err(refused)?;
        }
        let git = orch_git::Repo::open(root.path()).map_err(refused)?;
        let title = chosen_title(create.title.as_deref()).map_or_else(random_title, Into::into);
        let requested = match &target {
            Some(target) => target.base(create.base)?,
            None => create.base,
        };
        let base = match (&parent, requested) {
            (Some(parent), _) => parent.branch.clone(),
            (None, Some(base)) => base,
            (None, None) => git.default_base(config.base_branch()).map_err(refused)?,
        };
        let (name, resolved) = match &target {
            Some(target) => {
                let request = BranchRequest {
                    repo: root.path(),
                    target,
                    base: &base,
                    configured_base: config.base_branch(),
                };
                let resolved = self.resolve_branch(&git, request)?;
                let name = git.name_for_branch(&global.branch_prefix, &target.branch);
                (
                    name,
                    Some(resolved).filter(|r| r.source != BranchSource::New),
                )
            }
            None => (
                git.unique_name(&global.branch_prefix, &slugify(&title)),
                None,
            ),
        };
        let existing_branch = resolved.is_some();
        let id = new_session_id()?;
        let worktree = match (&resolved, &parent) {
            (Some(resolved), _) => git.attach_existing_branch(&name, &base, resolved),
            (None, Some(_)) => git.create_child_worktree(&name, &base),
            (None, None) => git.create_worktree(&name, &base),
        }
        .map_err(refused)?;
        let rollback = SessionWorktree {
            existing_branch: resolved.is_some_and(|r| r.source == BranchSource::Local),
            ..worktree.clone()
        };
        let new = NewSession {
            id: id.clone(),
            repo: repo.id,
            slug: name.slug,
            branch: name.branch,
            base,
            worktree: worktree.path.clone(),
            phase: Phase::SettingUp,
            preset: preset.name,
            existing_branch,
            agent: agent.name,
            parent: create.parent.clone(),
            title: Some(title),
        };
        let ports = global.ports;
        let stored = self.store.call_blocking(move |store| {
            let created = store.create_session(new)?;
            match store.allocate_port_block(&created.id, &ports) {
                Ok(_) => store
                    .session(&created.id)
                    .map(|found| found.unwrap_or(created)),
                Err(err) => {
                    let _ = store.delete_session(&created.id);
                    Err(err)
                }
            }
        });
        let record = match stored {
            Ok(Ok(record)) => record,
            Ok(Err(err)) => {
                let _ = git.remove_session_worktree(&rollback, None);
                return Err(refused(err));
            }
            Err(err) => {
                let _ = git.remove_session_worktree(&rollback, None);
                return Err(err);
            }
        };
        let prompt = match (&parent, &create.parent) {
            (Some(parent), Some(parent_id)) => {
                let mut prompt =
                    child_preamble(&parent.name, parent_id, &parent.branch, task.as_deref());
                prompt.push_str(&create.prompt);
                prompt
            }
            _ => create.prompt.clone(),
        };
        let dir = self.session_dir(&id);
        let written = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join(PROMPT_FILE), &prompt));
        if let Err(err) = written {
            eprintln!("orch daemon: storing the prompt of {}: {err}", id.as_str());
        }
        let mut live = Live::new(record, repo.path, adapter);
        live.preset_sandboxed = preset_sandboxed;
        if let Some(pr) = target.as_ref().and_then(BranchTarget::open_pr) {
            live.record.pr_base = Some(pr.base.clone());
            live.transition(PhaseEvent::PrOpened { number: pr.number })
                .map_err(refused)?;
        }
        Ok(live)
    }

    fn parent_of_child(&self, id: &SessionId) -> Result<ParentOfChild, RequestError> {
        let state = self.lock();
        let live = state
            .sessions
            .get(id)
            .filter(|live| !live.status.phase().is_terminal())
            .ok_or_else(|| refused("the Parent Session has ended"))?;
        Ok(ParentOfChild {
            name: live
                .record
                .title
                .clone()
                .unwrap_or_else(|| live.record.slug.clone()),
            branch: live.record.branch.clone(),
            agent: live.record.agent.clone(),
            preset: live.record.preset.clone(),
            depth: depth(&state.sessions, id) + 1,
        })
    }

    pub(crate) async fn check_launch(
        self: &Arc<Self>,
        record: &SessionRecord,
        repo: &Path,
    ) -> Result<(), RequestError> {
        let config = self.repo_config(repo).await?;
        let agent = config
            .agent(&record.agent)
            .map_err(|_| untrusted(repo, &config))?;
        let preset = select_preset(repo, &config, Some(&record.preset))?;
        if preset.sandboxed() {
            let configured = sandbox_paths(repo, &config)?;
            let adapter = adapter_for(&agent).map_err(refused)?;
            let daemon = self.clone();
            let (record, repo) = (record.clone(), repo.to_path_buf());
            tokio::task::spawn_blocking(move || {
                daemon.probe_sandbox(Some(&record), &repo, adapter.as_ref(), &configured)
            })
            .await
            .map_err(refused)?
            .map_err(refused)?;
        }
        Ok(())
    }

    pub(crate) async fn check_teardown(&self, repo: &Path) -> Result<(), RequestError> {
        let config = self.repo_config(repo).await?;
        config
            .teardown_script()
            .map(drop)
            .map_err(|_| untrusted(repo, &config))
    }

    fn session_repo(&self, id: &SessionId) -> Result<(SessionRecord, PathBuf), RequestError> {
        self.snapshot(id).ok_or(RequestError::UnknownSession)
    }

    pub(crate) async fn retry_setup(
        self: &Arc<Self>,
        id: &SessionId,
    ) -> Result<Reply, RequestError> {
        let (_, repo) = self.session_repo(id)?;
        let config = self.repo_config(&repo).await?;
        config
            .setup_script()
            .map_err(|_| untrusted(&repo, &config))?;
        self.update(id, |live| {
            live.transition(PhaseEvent::SetupRetried)?;
            live.setup_output = None;
            Ok(())
        })?;
        tokio::spawn(self.clone().run_setup(id.clone()));
        Ok(Reply::Done)
    }

    pub(crate) async fn start_anyway(
        self: &Arc<Self>,
        id: &SessionId,
    ) -> Result<Reply, RequestError> {
        let (record, repo) = self.session_repo(id)?;
        self.check_launch(&record, &repo).await?;
        self.update(id, |live| {
            live.transition(PhaseEvent::SetupSkipped)?;
            live.launching = true;
            Ok(())
        })?;
        let daemon = self.clone();
        let id = id.clone();
        tokio::spawn(async move { daemon.launch_agent(&id, false).await });
        Ok(Reply::Done)
    }

    pub(crate) async fn resume(self: &Arc<Self>, id: &SessionId) -> Result<Reply, RequestError> {
        let _busy = Busy::new(self);
        let (record, repo) = self.session_repo(id)?;
        self.check_launch(&record, &repo).await?;
        let mut replaced = None;
        self.update(id, |live| {
            if live.status.flags().worktree_missing {
                return Err("the Worktree is missing; recreate it first".into());
            }
            if live.status.phase() == Phase::Suspended {
                live.transition(PhaseEvent::Resumed)?;
                live.launching = true;
                return Ok(());
            }
            let finished = matches!(
                live.status.agent_state(),
                None | Some(AgentState::Exited | AgentState::Errored)
            );
            if !live.status.phase().is_live() || !finished {
                return Err("only a Suspended Session or a finished Agent can be resumed".into());
            }
            replaced = live.replace_holder(None).1;
            live.last_error = None;
            live.launching = true;
            Ok(())
        })?;
        if let Some(link) = replaced {
            self.release_holder(link, HOLDER_EXIT_WAIT).await;
        }
        self.launch_agent(id, true).await;
        Ok(Reply::Done)
    }

    pub(crate) async fn set_preset(
        self: &Arc<Self>,
        id: &SessionId,
        name: String,
    ) -> Result<Reply, RequestError> {
        let _busy = Busy::new(self);
        let (_claim, record, repo) = self.claim(id, |live| {
            live.status
                .check_preset_change()
                .map_err(|refusal| gate_message("Changing the Preset", refusal))
        })?;
        let config = self.repo_config(&repo).await?;
        let preset = select_preset(&repo, &config, Some(&name))?;
        config
            .agent(&record.agent)
            .map_err(|_| untrusted(&repo, &config))?;
        let mut restart = false;
        let mut replaced = None;
        self.update(id, |live| {
            live.preset_sandboxed = preset.sandboxed();
            live.record.preset = preset.name;
            live.record.last_mode = None;
            live.status.forget_permission_mode();
            restart = live.status.phase().is_live();
            if restart {
                replaced = live.replace_holder(None).1;
                live.last_error = None;
                live.launching = true;
            }
            Ok(())
        })?;
        if let Some(link) = replaced {
            self.release_holder(link, HOLDER_EXIT_WAIT).await;
        }
        if restart {
            self.launch_agent(id, true).await;
        }
        Ok(Reply::Done)
    }

    pub(crate) async fn launch_agent(self: &Arc<Self>, id: &SessionId, resume: bool) {
        let _busy = Busy::new(self);
        self.set_launching(id, true);
        self.launch(id, resume).await;
        self.set_launching(id, false);
    }

    fn set_launching(&self, id: &SessionId, launching: bool) {
        if let Some(live) = self.lock().sessions.get_mut(id) {
            live.launching = launching;
        }
    }

    async fn launch(self: &Arc<Self>, id: &SessionId, resume: bool) {
        let Some((record, repo)) = self.snapshot(id) else {
            return;
        };
        let prompt_file = self.session_dir(id).join(PROMPT_FILE);
        let prompt = tokio::task::spawn_blocking(move || std::fs::read_to_string(prompt_file).ok())
            .await
            .ok()
            .flatten();
        let launch = match self.repo_config(&repo).await {
            Ok(config) => self.agent_argv(&repo, &config, &record, prompt, resume),
            Err(err) => Err(err.to_string()),
        };
        let spawned = match launch {
            Ok(launch) => {
                for warning in launch.adapter.launch_warnings(&launch.spec) {
                    eprintln!("orch daemon: Session {}: {warning}", id.as_str());
                }
                let prepared = prepare(&launch.adapter, launch.sandbox.is_some()).await;
                let sandbox = match (prepared, &launch.sandbox) {
                    (Err(message), _) => Err(message),
                    (Ok(()), Some(configured)) => {
                        self.blocking_sandbox(&record, &repo, &launch.adapter, configured)
                            .await
                    }
                    (Ok(()), None) => Ok(None),
                };
                let configured = match sandbox {
                    Ok(sandbox) => resolve_env(&launch.env_commands, &record.worktree)
                        .await
                        .map(|env| (sandbox, env)),
                    Err(message) => Err(message),
                };
                let mut env = launch.adapter.env(&xdg::process_env);
                let launch_adapter = launch.adapter.clone();
                let _ = self.update(id, |live| {
                    live.adapter = Some(launch.adapter);
                    live.preset_sandboxed = launch.sandbox.is_some();
                    live.record.holder_seq = 0;
                    Ok(())
                });
                match configured {
                    Ok((sandbox, configured)) => {
                        env.extend(configured);
                        let rendered = render_profile(
                            &launch_adapter,
                            &env,
                            &record.worktree,
                            &launch.spec,
                            launch.conversation.as_ref(),
                        );
                        match rendered.await {
                            Ok(()) => {
                                self.opened_conversation(id, launch.conversation).await;
                                self.spawn_holder(&record, launch.argv, env, sandbox).await
                            }
                            Err(message) => Err(message),
                        }
                    }
                    Err(message) => Err(message),
                }
            }
            Err(message) => Err(message),
        };
        let attached = match spawned {
            Ok(()) => self
                .attach(id, Attach::Fresh)
                .await
                .map_err(|err| format!("cannot reach the Holder: {err}")),
            Err(message) => Err(message),
        };
        if let Err(message) = attached {
            self.agent_failed(id, message);
        }
    }

    async fn opened_conversation(&self, id: &SessionId, conversation: Option<ConversationId>) {
        let Some(conversation) = conversation else {
            return;
        };
        let conversations = vec![conversation];
        let _ = self.update(id, |live| {
            live.note_conversations(&conversations);
            Ok(())
        });
        let session = id.clone();
        let _ = self
            .store
            .call(move |store| store_conversations(store, &session, conversations))
            .await;
    }

    fn agent_failed(&self, id: &SessionId, message: String) {
        eprintln!("orch daemon: Session {}: {message}", id.as_str());
        let _ = self.update(id, |live| {
            let now = std::time::Instant::now();
            live.status.observe(Observation::Spawned, now);
            live.status.observe(Observation::Exited { code: None }, now);
            live.last_error = Some(message);
            Ok(())
        });
    }

    async fn blocking_sandbox(
        self: &Arc<Self>,
        record: &SessionRecord,
        repo: &Path,
        adapter: &Adapter,
        configured: &SandboxPaths,
    ) -> Result<Option<SandboxLaunch>, String> {
        let daemon = self.clone();
        let (record, repo, adapter) = (record.clone(), repo.to_path_buf(), adapter.clone());
        let configured = configured.clone();
        tokio::task::spawn_blocking(move || {
            let warning =
                daemon.probe_sandbox(Some(&record), &repo, adapter.as_ref(), &configured)?;
            let (args, env) = daemon.sandbox_args(&record, &repo, adapter.as_ref(), &configured)?;
            Ok(Some(SandboxLaunch { args, warning, env }))
        })
        .await
        .map_err(|err| err.to_string())?
    }

    fn agent_argv(
        &self,
        repo: &Path,
        config: &RepoConfig,
        record: &SessionRecord,
        prompt: Option<String>,
        resume: bool,
    ) -> Result<AgentLaunch, String> {
        let agent = config.agent(&record.agent).map_err(|err| err.to_string())?;
        let adapter = adapter_for(&agent)?;
        let preset =
            select_preset(repo, config, Some(&record.preset)).map_err(|err| err.to_string())?;
        let sandbox = match preset.sandboxed() {
            true => Some(config.sandbox_paths().map_err(|err| err.to_string())?),
            false => None,
        };
        let mut spec = LaunchSpec::new(
            record.id.clone(),
            self.config.orch_program.to_string_lossy(),
            preset,
        )
        .with_worktree(&record.worktree);
        if let Some(profile) = adapter.agent_profile(&xdg::process_env)? {
            spec = spec.with_agent_profile(profile);
        }
        if let Some(prompt) = prompt.filter(|prompt| !prompt.trim().is_empty()) {
            spec = spec.with_prompt(prompt);
        }
        let resume = match (resume, record.latest_conversation()) {
            (true, Some(conversation)) => Some((conversation, record.last_mode)),
            _ => None,
        };
        let conversation = match resume {
            Some(_) => None,
            None => adapter.launch_conversation(&spec),
        };
        let argv = agent_command(adapter.as_ref(), &agent.args, spec.clone(), resume);
        Ok(AgentLaunch {
            adapter,
            argv,
            spec,
            sandbox,
            conversation,
            env_commands: agent.env,
        })
    }

    async fn spawn_holder(
        &self,
        record: &SessionRecord,
        argv: Vec<String>,
        agent_env: Vec<(String, String)>,
        sandbox: Option<SandboxLaunch>,
    ) -> Result<(), String> {
        let mut command = crate::subprocess::command(&self.config.orch_program);
        command
            .arg("hold")
            .arg("--session")
            .arg(record.id.as_str())
            .arg("--runtime-dir")
            .arg(&self.config.runtime_dir)
            .arg("--cwd")
            .arg(&record.worktree)
            .arg("--base")
            .arg(&record.base)
            .arg("--agent")
            .arg(&record.agent);
        if let Some(block) = record.port_block {
            command
                .arg("--port-base")
                .arg(block.base.to_string())
                .arg("--port-size")
                .arg(block.size.to_string());
        }
        let broker_env;
        let mut display = self.lock().display.pairs();
        if let Some(SandboxLaunch { args, warning, env }) = sandbox {
            display.clear();
            let args = serde_json::to_string(&args).map_err(|err| err.to_string())?;
            command.arg("--sandbox").arg(args);
            if let Some(warning) = warning {
                command.arg("--warning").arg(warning);
            }
            broker_env = env;
        } else {
            let shims = self.session_dir(&record.id).join(crate::broker::SHIMS_DIR);
            broker_env = crate::broker::install_orch_shim(&shims, &self.config.orch_program)?;
        }
        let env = session_env(record)
            .into_iter()
            .chain(display)
            .chain(agent_env)
            .chain(broker_env);
        for (key, value) in env {
            command.arg("--env").arg(format!("{key}={value}"));
        }
        let size = self
            .lock()
            .sessions
            .get(&record.id)
            .and_then(|live| live.panes.wanted());
        if let Some(size) = size {
            command
                .arg("--rows")
                .arg(size.rows.to_string())
                .arg("--cols")
                .arg(size.cols.to_string());
        }
        command
            .arg("--")
            .args(argv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = command
            .output()
            .await
            .map_err(|err| format!("cannot start orch hold: {err}"))?;
        match output.status.success() {
            true => Ok(()),
            false => Err(format!(
                "orch hold failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )),
        }
    }

    pub(crate) async fn start(
        config: crate::DaemonConfig,
        store: crate::store::StoreHandle,
    ) -> Arc<Self> {
        let (clicks, clicked) = tokio::sync::mpsc::channel(CLICK_QUEUE);
        let daemon = Arc::new(Daemon::new(config, store, clicks));
        tokio::spawn(daemon.clone().route_clicks(clicked));
        for (id, phase) in daemon.load_sessions().await {
            match phase {
                Phase::Active | Phase::PrOpen => {
                    daemon.adopt_or_suspend(&id).await;
                }
                Phase::SettingUp => daemon.interrupted_setup(&id).await,
                _ => {}
            }
        }
        daemon.adopt_orphans();
        daemon
    }

    pub(crate) async fn adopt_or_suspend(self: &Arc<Self>, id: &SessionId) -> bool {
        if self.attach(id, Attach::Adopt).await.is_ok() {
            return false;
        }
        let mut suspended = false;
        let _ = self.update(id, |live| {
            if live.has_holder()
                || live.launching
                || live.exclusive
                || !live.status.phase().is_live()
            {
                return Ok(());
            }
            live.replace_holder(None);
            suspended = live.transition(PhaseEvent::Suspended).is_ok();
            Ok(())
        });
        suspended
    }

    pub(crate) async fn preset_sandboxed(&self, repo: &Path, preset: &str) -> bool {
        self.repo_config(repo).await.map_or(true, |config| {
            select_preset(repo, &config, Some(preset)).map_or(true, |preset| preset.sandboxed())
        })
    }

    async fn load_sessions(&self) -> Vec<(SessionId, Phase)> {
        let listed = self
            .store
            .call(|store| {
                let sessions = store.sessions()?;
                let repos = store.repos()?;
                Ok::<_, orch_store::StoreError>((sessions, repos))
            })
            .await;
        let Ok(Ok((sessions, repos))) = listed else {
            eprintln!("orch daemon: cannot read the Sessions from the state database");
            return Vec::new();
        };
        let mut known = Vec::new();
        for record in sessions.into_iter().filter(|r| !r.phase.is_terminal()) {
            let Some(repo) = repos.iter().find(|repo| repo.id == record.repo) else {
                continue;
            };
            let adapter = adapter_named(&record.agent, None);
            let id = record.id.clone();
            let preset_sandboxed = self.preset_sandboxed(&repo.path, &record.preset).await;
            let mut live = Live::new(record, repo.path.clone(), adapter);
            live.preset_sandboxed = preset_sandboxed;
            live.setup_output = self.read_setup_log(&id).await;
            known.push((id, live.status.phase()));
            self.lock().insert(live);
        }
        known
    }
}

struct ParentOfChild {
    /// Its title, or its slug before it has one.
    name: String,
    branch: String,
    agent: String,
    preset: String,
    /// The depth the child would have.
    depth: usize,
}

struct SandboxLaunch {
    args: Vec<String>,
    warning: Option<crate::sandbox::SandboxWarning>,
    env: Vec<(String, String)>,
}

struct AgentLaunch {
    adapter: Adapter,
    argv: Vec<String>,
    spec: LaunchSpec,
    sandbox: Option<SandboxPaths>,
    conversation: Option<ConversationId>,
    env_commands: BTreeMap<String, String>,
}

async fn prepare(adapter: &Adapter, sandboxed: bool) -> Result<(), String> {
    let adapter = adapter.clone();
    tokio::task::spawn_blocking(move || {
        adapter.prepare(&xdg::process_env)?;
        match sandboxed {
            true => adapter.prepare_sandbox(&xdg::process_env),
            false => Ok(()),
        }
    })
    .await
    .map_err(|err| err.to_string())?
}

async fn render_profile(
    adapter: &Adapter,
    env: &[(String, String)],
    worktree: &Path,
    launch: &LaunchSpec,
    conversation: Option<&ConversationId>,
) -> Result<(), String> {
    let adapter = adapter.clone();
    let env = env.to_vec();
    let worktree = worktree.to_path_buf();
    let launch = launch.clone();
    let conversation = conversation.cloned();
    tokio::task::spawn_blocking(move || {
        exclude_carve_outs(adapter.as_ref(), &worktree)?;
        let render = ProfileRender {
            env: &env,
            worktree: &worktree,
            conversation: conversation.as_ref(),
            launch: &launch,
        };
        adapter.render_profile(&xdg::process_env, &render)
    })
    .await
    .map_err(|err| err.to_string())?
}

fn exclude_carve_outs(adapter: &dyn AgentAdapter, worktree: &Path) -> Result<(), String> {
    let carve_outs = adapter.sandbox_needs(&xdg::process_env).worktree_carve_outs;
    if carve_outs.is_empty() {
        return Ok(());
    }
    let repo = orch_git::Repo::open(worktree).map_err(|err| err.to_string())?;
    carve_outs.iter().try_for_each(|path| {
        repo.exclude(&format!("/{}", path.display()))
            .map_err(|err| format!("excluding {} from git: {err}", path.display()))
    })
}

pub(crate) fn select_preset(
    repo: &Path,
    config: &RepoConfig,
    name: Option<&str>,
) -> Result<Preset, RequestError> {
    config.select_preset(name).map_err(|err| match err {
        PresetError::Unknown(name) => refused(format!("unknown Preset {name}")),
        PresetError::Untrusted(_) => untrusted(repo, config),
    })
}

fn sandbox_paths(repo: &Path, config: &RepoConfig) -> Result<SandboxPaths, RequestError> {
    config.sandbox_paths().map_err(|_| untrusted(repo, config))
}

pub(crate) fn agent_command(
    adapter: &dyn AgentAdapter,
    agent_args: &[String],
    spec: LaunchSpec,
    resume: Option<(&ConversationId, Option<PermissionMode>)>,
) -> Vec<String> {
    let spec = LaunchSpec {
        preset: adapter.capabilities().effective_preset(spec.preset.clone()),
        ..spec
    };
    let Argv { program, args } = match resume {
        Some((conversation, mode)) => adapter.restart(&spec, Some(conversation), mode),
        None => adapter.launch(&spec),
    };
    std::iter::once(program)
        .chain(agent_args.iter().cloned())
        .chain(args)
        .collect()
}

#[cfg(test)]
mod tests {
    use orch_agent::{Capabilities, Presets};

    use super::*;

    struct PresetEcho(Capabilities);

    impl AgentAdapter for PresetEcho {
        fn capabilities(&self) -> Capabilities {
            self.0
        }

        fn launch(&self, spec: &LaunchSpec) -> Argv {
            Argv {
                program: "agent".into(),
                args: vec![spec.preset.name.clone()],
            }
        }
    }

    fn launched_preset(capabilities: Capabilities) -> String {
        let plan = Presets::default().get("plan").unwrap().clone();
        let spec = LaunchSpec::new(SessionId("s".into()), "orch", plan);
        let argv = agent_command(&PresetEcho(capabilities), &[], spec, None);
        argv.last().unwrap().clone()
    }

    #[test]
    fn an_agent_without_modes_is_launched_with_the_inherit_preset() {
        assert_eq!(launched_preset(Capabilities::default()), "inherit");
    }

    #[test]
    fn an_agent_with_modes_is_launched_with_the_chosen_preset() {
        let modes = Capabilities {
            modes: true,
            ..Capabilities::default()
        };
        assert_eq!(launched_preset(modes), "plan");
    }
}

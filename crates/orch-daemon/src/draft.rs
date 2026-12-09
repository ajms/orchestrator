use std::path::PathBuf;
use std::time::Duration;

use orch_agent::{Argv, DraftOutput, DraftRun, DraftSpec, Drafted};
use orch_config::xdg;
use orch_core::SessionId;
use orch_protocol::{LandingMode, Reply, RequestError};
use orch_store::SessionRecord;

use crate::agents::adapter_for;
use crate::lifecycle::{PROMPT_FILE, refused, strip_child_preamble, untrusted, with_git};
use crate::state::{Daemon, session_worktree};
use crate::subprocess;

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(30);
const DIFF_CAP: usize = 256 * 1024;
const CUT_OFF: &str = "\n[the diff is cut off here]";

fn instruction(mode: LandingMode, base: &str) -> String {
    match mode {
        LandingMode::Squash => format!(
            "Write a git commit message for all changes in this Worktree compared with the Base branch {base}, including uncommitted and untracked files. Reply with the commit message only: a summary line of at most 72 characters, a blank line, then a short body."
        ),
        LandingMode::Pr => format!(
            "Write a pull request title and description for all changes on this Branch compared with the Base branch {base}. Reply with the title only on the first line, a blank line, then the description in Markdown."
        ),
    }
}

async fn base_diff(record: &SessionRecord, repo: PathBuf) -> Result<String, RequestError> {
    let worktree = session_worktree(record);
    with_git(repo, move |git| {
        let status = orch_git::worktree_status(&worktree.path)?;
        let snapshot = git.review_snapshot(&worktree)?;
        let diff = capped(git.diff(&snapshot.merge_base, &snapshot.tree)?);
        Ok::<_, orch_git::Error>(format!(
            "\n\n`git status --short`:\n{status}\n\nDiff against the Base branch {}:\n{diff}\n",
            worktree.base
        ))
    })
    .await?
    .map_err(refused)
}

fn capped(mut diff: String) -> String {
    if diff.len() > DIFF_CAP {
        diff.truncate(diff.floor_char_boundary(DIFF_CAP));
        diff.push_str(CUT_OFF);
    }
    diff
}

fn split_draft(text: &str) -> Reply {
    let text = text.trim();
    let (title, body) = text.split_once('\n').unwrap_or((text, ""));
    Reply::Drafted {
        title: title.trim().into(),
        body: body.trim().into(),
    }
}

impl Daemon {
    pub(crate) async fn draft(
        &self,
        id: &SessionId,
        mode: LandingMode,
    ) -> Result<Reply, RequestError> {
        let (record, repo) = self.snapshot(id).ok_or(RequestError::UnknownSession)?;
        let Some(conversation) = record.latest_conversation().cloned() else {
            return Ok(self.default_draft(id, &record.slug).await);
        };
        let config = self.repo_config(&repo).await?;
        let agent = config
            .agent(&record.agent)
            .map_err(|_| untrusted(&repo, &config))?;
        let adapter = adapter_for(&agent).map_err(refused)?;
        let mut spec = DraftSpec {
            conversation,
            worktree: record.worktree.clone(),
            scratch: None,
            timeout: self.config.draft_timeout,
        };
        let (planned, scratch) = match adapter.needs_draft_scratch() {
            false => (adapter.draft(&spec, &xdg::process_env), None),
            true => {
                let scratch = tempfile::Builder::new()
                    .prefix("orch-draft-")
                    .tempdir()
                    .map_err(refused)?;
                spec.scratch = Some(scratch.path().into());
                let drafter = adapter.clone();
                let planned =
                    tokio::task::spawn_blocking(move || drafter.draft(&spec, &xdg::process_env))
                        .await
                        .map_err(refused)?;
                (planned, Some(scratch))
            }
        };
        let Some(DraftRun {
            argv: Argv { program, args },
            env,
            pipe_base_diff,
        }) = planned.map_err(refused)?
        else {
            return Ok(self.default_draft(id, &record.slug).await);
        };
        let mut input = instruction(mode, &record.base);
        if pipe_base_diff {
            input.push_str(&base_diff(&record, repo).await?);
        }
        let agent_command = |program: String, args: Vec<String>| {
            let mut command = subprocess::command(program);
            command
                .args(&agent.args)
                .args(args)
                .envs(env.clone())
                .current_dir(&record.worktree);
            command
        };
        let output = subprocess::output(
            agent_command(program, args),
            Some(adapter.draft_input(&input).into()),
            self.config.draft_timeout,
            "the Agent's draft",
        )
        .await
        .map_err(refused)?;
        drop(scratch);
        let Drafted { text, cleanup } = adapter.read_draft(&DraftOutput {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
        if let Some(Argv { program, args }) = cleanup {
            let cleaned = subprocess::run(
                agent_command(program, args),
                None,
                CLEANUP_TIMEOUT,
                "cleaning up the Agent's draft",
            )
            .await;
            if let Err(err) = cleaned {
                eprintln!("orch daemon: Session {}: {err}", id.as_str());
            }
        }
        Ok(split_draft(&text.map_err(refused)?))
    }

    async fn default_draft(&self, id: &SessionId, slug: &str) -> Reply {
        let prompt_file = self.session_dir(id).join(PROMPT_FILE);
        let prompt = tokio::task::spawn_blocking(move || std::fs::read_to_string(prompt_file))
            .await
            .ok()
            .and_then(Result::ok)
            .filter(|prompt| !prompt.trim().is_empty());
        let prompt = prompt.map(|prompt| strip_child_preamble(&prompt).to_owned());
        split_draft(&prompt.unwrap_or_else(|| slug.replace('-', " ")))
    }
}

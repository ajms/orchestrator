use std::path::{Path, PathBuf};

const HOME_READ_ONLY: [&str; 16] = [
    ".gitconfig",
    ".config/git",
    ".cargo",
    ".rustup",
    ".local/share/uv",
    ".nvm",
    ".pyenv",
    ".rbenv",
    ".volta",
    ".bun",
    ".deno",
    ".local/share/mise",
    ".local/share/fnm",
    ".asdf",
    ".sdkman",
    "go",
];
const KEPT_ENV: [&str; 14] = [
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LANGUAGE",
    "TZ",
    "COLORTERM",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
];
const KEPT_ENV_PREFIXES: [&str; 1] = ["LC_"];
const SANDBOX_TMP: &str = "/tmp";
pub const BWRAP: &str = "bwrap";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxNeeds {
    pub scratch: Vec<PathBuf>,
    pub writable: Vec<PathBuf>,
    pub read_only: Vec<PathBuf>,
    pub carve_outs: Vec<PathBuf>,
    pub worktree_carve_outs: Vec<PathBuf>,
    pub projected: Vec<Projection>,
    pub hidden: Vec<PathBuf>,
    pub env: Vec<(String, String)>,
    pub env_prefixes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection {
    pub source: PathBuf,
    pub target: PathBuf,
    pub writable: bool,
}

impl SandboxNeeds {
    pub fn read_only_config(&self) -> Vec<PathBuf> {
        let projected = self
            .projected
            .iter()
            .filter(|projection| !projection.writable)
            .flat_map(|projection| [projection.source.clone(), projection.target.clone()]);
        self.carve_outs.iter().cloned().chain(projected).collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxPaths {
    pub readable: Vec<PathBuf>,
    pub writable: Vec<PathBuf>,
    pub hidden: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxLayout {
    pub home: PathBuf,
    pub tmp: PathBuf,
    pub runtime_dir: Option<PathBuf>,
    pub holder_socket: PathBuf,
    pub worktree: PathBuf,
    pub subagent_worktrees: PathBuf,
    pub main_checkout: PathBuf,
    pub git_common_dir: PathBuf,
    pub read_only: Vec<PathBuf>,
    pub hidden: Vec<PathBuf>,
    pub masked: Vec<PathBuf>,
    pub configured: SandboxPaths,
    pub host_env: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Tmpfs,
    Bind,
    BindTry,
    ReadOnly,
    ReadOnlyTry,
}

#[derive(Debug, Clone)]
struct Mount {
    kind: Kind,
    source: PathBuf,
    target: PathBuf,
    maskable: bool,
}

impl Mount {
    fn same(kind: Kind, path: &Path) -> Self {
        Self {
            kind,
            source: path.into(),
            target: path.into(),
            maskable: false,
        }
    }

    fn maskable(kind: Kind, path: &Path) -> Self {
        Self {
            maskable: true,
            ..Self::same(kind, path)
        }
    }

    fn args(&self) -> Vec<String> {
        let flag = match self.kind {
            Kind::Tmpfs => "--tmpfs",
            Kind::Bind => "--bind",
            Kind::BindTry => "--bind-try",
            Kind::ReadOnly => "--ro-bind",
            Kind::ReadOnlyTry => "--ro-bind-try",
        };
        let mut args = vec![flag.to_string()];
        if self.kind != Kind::Tmpfs {
            args.push(text(&self.source));
        }
        args.push(text(&self.target));
        args
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placeholder {
    Dir,
    File(&'static str),
}

pub fn sandbox_carve_outs(
    layout: &SandboxLayout,
    needs: &SandboxNeeds,
) -> Vec<(PathBuf, Placeholder)> {
    let placeholder = |path: &Path| match path.extension().and_then(|ext| ext.to_str()) {
        None => Placeholder::Dir,
        Some("json") => Placeholder::File("{}"),
        Some(_) => Placeholder::File(""),
    };
    let agents = needs
        .carve_outs
        .iter()
        .map(|path| (path.clone(), placeholder(path)));
    let worktree = needs
        .worktree_carve_outs
        .iter()
        .map(|path| layout.worktree.join(path))
        .map(|path| {
            let kind = placeholder(&path);
            (path, kind)
        });
    let git = [
        ("hooks", Placeholder::Dir),
        ("config", Placeholder::File("")),
    ]
    .map(|(name, placeholder)| (layout.git_common_dir.join(name), placeholder));
    agents.chain(worktree).chain(git).collect()
}

pub fn sandbox_args(layout: &SandboxLayout, needs: &SandboxNeeds) -> Vec<String> {
    let projected = needs
        .projected
        .iter()
        .flat_map(|projection| [&projection.source, &projection.target]);
    let agents_paths: Vec<_> = needs
        .writable
        .iter()
        .chain(&needs.read_only)
        .chain(&needs.carve_outs)
        .chain(&needs.scratch)
        .chain(projected)
        .collect();
    let agents_own = |path: &Path| agents_paths.iter().any(|agents| path.starts_with(agents));
    let mut mounts = vec![Mount {
        source: layout.tmp.clone(),
        ..Mount::same(Kind::Bind, Path::new(SANDBOX_TMP))
    }];
    mounts.push(Mount::same(Kind::Tmpfs, &layout.home));
    mounts.extend(
        layout
            .runtime_dir
            .iter()
            .map(|dir| Mount::same(Kind::Tmpfs, dir)),
    );

    let toolchains = HOME_READ_ONLY.iter().map(|entry| layout.home.join(entry));
    mounts.extend(toolchains.map(|path| Mount::maskable(Kind::ReadOnlyTry, &path)));
    let configured = &layout.configured;
    let readable = configured
        .readable
        .iter()
        .map(|path| (Kind::ReadOnlyTry, path));
    let writable = configured.writable.iter().map(|path| (Kind::Bind, path));
    mounts.extend(
        readable
            .chain(writable)
            .filter(|(_, path)| !agents_own(path))
            .map(|(kind, path)| Mount::maskable(kind, path)),
    );
    let read_only = needs.read_only.iter().chain(&layout.read_only);
    mounts.extend(read_only.map(|path| Mount::same(Kind::ReadOnlyTry, path)));
    mounts.push(Mount::same(Kind::ReadOnly, &layout.main_checkout));

    mounts.extend(
        needs
            .scratch
            .iter()
            .map(|path| Mount::same(Kind::Tmpfs, path)),
    );
    mounts.extend(
        needs
            .writable
            .iter()
            .map(|path| Mount::same(Kind::BindTry, path)),
    );
    mounts.extend(needs.projected.iter().map(|projection| Mount {
        source: projection.source.clone(),
        ..Mount::same(
            if projection.writable {
                Kind::BindTry
            } else {
                Kind::ReadOnlyTry
            },
            &projection.target,
        )
    }));
    for path in [
        &layout.worktree,
        &layout.subagent_worktrees,
        &layout.git_common_dir,
        &layout.holder_socket,
    ] {
        mounts.push(Mount::same(Kind::Bind, path));
    }
    mounts.sort_by_key(|mount| mount.target.components().count());

    let carve_outs = sandbox_carve_outs(layout, needs);
    mounts.extend(
        carve_outs
            .iter()
            .map(|(path, _)| Mount::same(Kind::ReadOnly, path)),
    );

    let mut args: Vec<String> = ["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]
        .map(String::from)
        .into();
    args.extend(mounts.iter().flat_map(Mount::args));
    for hidden in layout.hidden.iter().chain(&needs.hidden) {
        args.extend(Mount::same(Kind::Tmpfs, hidden).args());
        let inside = mounts
            .iter()
            .filter(|mount| mount.target.starts_with(hidden) && mount.target != *hidden);
        args.extend(inside.flat_map(Mount::args));
    }
    for hidden in configured
        .hidden
        .iter()
        .filter(|hidden| !agents_own(hidden))
    {
        args.extend(Mount::same(Kind::Tmpfs, hidden).args());
        let kept = mounts
            .iter()
            .filter(|mount| !mount.maskable && mount.target.starts_with(hidden));
        args.extend(kept.flat_map(Mount::args));
    }

    for masked in &layout.masked {
        args.extend(["--ro-bind".into(), "/dev/null".into(), text(masked)]);
    }

    args.push("--clearenv".into());
    let prefixes: Vec<&str> = KEPT_ENV_PREFIXES
        .into_iter()
        .chain(needs.env_prefixes.iter().map(String::as_str))
        .collect();
    let kept = layout.host_env.iter().filter(|(key, _)| {
        KEPT_ENV.contains(&key.as_str()) || prefixes.iter().any(|prefix| key.starts_with(prefix))
    });
    let env = kept
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .chain(std::iter::once(("TMPDIR", SANDBOX_TMP)))
        .chain(
            needs
                .env
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
        );
    for (key, value) in env {
        args.extend(["--setenv".into(), key.into(), value.into()]);
    }
    args.extend(["--chdir".into(), text(&layout.worktree)]);
    args
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

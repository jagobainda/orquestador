use std::ffi::OsString;
use std::path::PathBuf;

use orq_engine::store::paths::DATA_DIR_ENV;
use orq_engine::supervisor::process::{CommandSpec, resolve_claude_executable};
use orq_engine::supervisor::worker::{RUN_DIR_ENV, RUN_ID_ENV};
use uuid::Uuid;

use super::{
    BrokerFactory, HostError, HostFuture, HostKind, HostStart, HostedSession, OrchestratorHost,
    SessionRef,
};

mod session;
mod stream;

const ARGS: [&str; 12] = [
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--permission-prompt-tool",
    "stdio",
    "--permission-mode",
    "bypassPermissions",
    "--replay-user-messages",
    "--forward-subagent-text",
];
const INHERITED_PREFIX: &str = "CLAUDE";
const INHERITED_ALLOWLIST: [&str; 1] = ["CLAUDE_CONFIG_DIR"];
const SESSION_STATE_EVENTS: (&str, &str) = ("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "1");

pub struct ClaudeHost {
    executable: PathBuf,
    brokers: BrokerFactory,
}

#[derive(Debug, Clone, Copy)]
enum Launch {
    New(Uuid),
    Resume(Uuid),
}

impl Launch {
    fn session_id(self) -> Uuid {
        match self {
            Self::New(id) | Self::Resume(id) => id,
        }
    }

    fn flag(self) -> &'static str {
        match self {
            Self::New(_) => "--session-id",
            Self::Resume(_) => "--resume",
        }
    }
}

impl ClaudeHost {
    pub fn new(executable: impl Into<PathBuf>, brokers: BrokerFactory) -> Self {
        Self {
            executable: executable.into(),
            brokers,
        }
    }

    pub fn resume(&self, request: HostStart, session: &SessionRef) -> HostFuture<HostedSession> {
        match Uuid::parse_str(&session.session_id) {
            Ok(id) if session.kind == HostKind::Claude => self.launch(request, Launch::Resume(id)),
            _ => Box::pin(async {
                Err(HostError::Unavailable(
                    "La sesión de Claude Code no es válida.".into(),
                ))
            }),
        }
    }

    fn launch(&self, request: HostStart, launch: Launch) -> HostFuture<HostedSession> {
        let executable = resolve_claude_executable(&self.executable);
        let broker = (self.brokers)();
        Box::pin(async move {
            let executable = executable
                .map_err(|_| HostError::Unavailable("No se encuentra Claude Code.".into()))?;
            std::fs::create_dir_all(&request.run_dir).map_err(|_| {
                HostError::Unavailable("No se pudo crear la carpeta de la ejecución.".into())
            })?;
            let spec = command(executable, &request, launch);
            session::open(&spec, request, launch, broker).await
        })
    }
}

impl OrchestratorHost for ClaudeHost {
    fn start(&self, request: HostStart) -> HostFuture<HostedSession> {
        self.launch(request, Launch::New(Uuid::new_v4()))
    }

    fn resume_command(&self, session: &SessionRef) -> Option<String> {
        (session.kind == HostKind::Claude && session.confirmed)
            .then(|| format!("claude --resume {}", session.session_id))
    }
}

fn command(executable: PathBuf, request: &HostStart, launch: Launch) -> CommandSpec {
    let mut spec = CommandSpec::new(executable);
    spec.args = ARGS
        .into_iter()
        .map(str::to_owned)
        .chain([
            "--model".to_owned(),
            request.model.clone(),
            launch.flag().to_owned(),
            launch.session_id().to_string(),
        ])
        .collect();
    spec.cwd = Some(request.cwd.clone());
    spec.env_remove = inherited_claude_variables(std::env::vars_os().map(|(name, _)| name));
    spec.env_set = vec![
        (SESSION_STATE_EVENTS.0.into(), SESSION_STATE_EVENTS.1.into()),
        (DATA_DIR_ENV.into(), request.data_dir.clone().into()),
        (RUN_ID_ENV.into(), request.run_id.to_string().into()),
        (RUN_DIR_ENV.into(), request.run_dir.clone().into()),
    ];
    spec
}

fn inherited_claude_variables(names: impl Iterator<Item = OsString>) -> Vec<OsString> {
    names
        .filter(|name| {
            let name = name.to_string_lossy();
            name.get(..INHERITED_PREFIX.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(INHERITED_PREFIX))
                && !INHERITED_ALLOWLIST
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(&name))
        })
        .collect()
}

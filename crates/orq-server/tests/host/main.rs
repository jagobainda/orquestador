use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use orq_core::event::{EventBody, Message, Speaker, TEXT_LIMIT};
use orq_core::interaction::{
    Answer, Interaction, Permission, PermissionAnswer, PermissionDecision,
};
use orq_core::projection::{ClosedInteraction, InteractionOutcome, RunState, WorkerRole};
use orq_engine::supervisor::process::pid_is_alive;
use orq_server::host::claude::ClaudeHost;
use orq_server::host::{
    BrokerDecision, CanUseToolRequest, ControlReply, HostError, HostKind, HostObservation,
    HostObservationReceiver, HostStart, HostedSession, InteractionBroker, LaunchLink,
    OrchestratorHost, SessionRef, TaskLink, UserMessage,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(20);
const FAKE_ENV: &str = "ORQ_HOST_FAKE";
const PROBE_ENV: &str = "ORQ_HOST_PROBE";
const PROMPT: &str = "Revisa el plan.";
const MODEL: &str = "claude-sonnet-5-5";

const INITIALIZE: &str = r#"expect "subtype":"initialize"
emit {"type":"control_response","response":{"subtype":"success","request_id":"{request_id}","response":{"account":{"email":"persona@example.com"},"stored_login_organization_uuid":"org-secreta","claude_code_version":"2.1.334","commands":[{"name":"revisar","description":"{fill}"},{"name":"orquestador","description":"Coordina"}]}}}"#;

const FIRST_TURN: &str = r#"expect "type":"user"
emit {"type":"system","subtype":"init","session_id":"{session}","model":"haiku","permissionMode":"bypassPermissions","messaging_socket_path":"pipe-socket-secreto","tools":["Task"]}
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}
emit {"type":"user","uuid":"{uuid}","isReplay":true,"message":{"role":"user","content":"<command-name>/orquestador</command-name>"},"parent_tool_use_id":null,"session_id":"{session}"}
emit {"type":"user","uuid":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","isMeta":true,"message":{"role":"user","content":[{"type":"text","text":"CONTENIDO DE LA SKILL"}]},"parent_tool_use_id":null,"session_id":"{session}"}
emit {"type":"assistant","uuid":"bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb","message":{"model":"haiku","content":[{"type":"text","text":"Inicio el trabajo."}]},"parent_tool_use_id":null,"session_id":"{session}"}"#;

const TURN_END: &str = r#"emit {"type":"result","subtype":"success","is_error":false,"result":"Listo","uuid":"cccccccc-cccc-4ccc-8ccc-cccccccccccc","session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#;

const PERMISSION: &str = r#"emit {"type":"system","subtype":"session_state_changed","state":"requires_action","session_id":"{session}"}
emit {"type":"control_request","request_id":"perm-1","request":{"subtype":"can_use_tool","tool_name":"Bash","display_name":"Bash","input":{"command":"echo ok > ok.txt"},"tool_use_id":"toolu_bash"}}"#;

const CLOSE: &str = "eof\nexit 0";

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<CanUseToolRequest>>>);

struct TestBroker {
    recorder: Recorder,
    pending: HashMap<Uuid, CanUseToolRequest>,
}

impl InteractionBroker for TestBroker {
    fn open(&mut self, request: CanUseToolRequest) -> BrokerDecision {
        self.recorder.0.lock().unwrap().push(request.clone());
        let id = Uuid::new_v4();
        let tool = request.request["tool_name"]
            .as_str()
            .unwrap_or_default()
            .into();
        self.pending.insert(id, request);
        BrokerDecision::Open(Interaction::Permission(Permission {
            id,
            source_agent_id: None,
            created_at: Utc::now(),
            tool,
            input_summary: String::new(),
            remember_rules: Vec::new(),
        }))
    }

    fn answer(&mut self, interaction: Uuid, _: Answer) -> Result<ControlReply, HostError> {
        let request = self
            .pending
            .remove(&interaction)
            .ok_or(HostError::StaleInteraction)?;
        Ok(ControlReply {
            request_id: request.request_id,
            response: json!({"behavior": "allow", "updatedInput": request.request["input"]}),
        })
    }

    fn withdraw(&mut self, request_id: &str) -> Option<ClosedInteraction> {
        let id = *self
            .pending
            .iter()
            .find(|(_, request)| request.request_id == request_id)?
            .0;
        self.pending.remove(&id);
        Some(ClosedInteraction {
            id,
            outcome: InteractionOutcome::Withdrawn,
        })
    }

    fn withdraw_all(&mut self, reason: &str) -> Vec<(ClosedInteraction, ControlReply)> {
        self.pending
            .drain()
            .map(|(id, request)| {
                let closed = ClosedInteraction {
                    id,
                    outcome: InteractionOutcome::Withdrawn,
                };
                let reply = ControlReply {
                    request_id: request.request_id,
                    response: json!({"behavior": "deny", "message": reason}),
                };
                (closed, reply)
            })
            .collect()
    }

    fn close_all(&mut self) -> Vec<ClosedInteraction> {
        self.pending
            .drain()
            .map(|(id, _)| ClosedInteraction {
                id,
                outcome: InteractionOutcome::Expired,
            })
            .collect()
    }
}

struct Harness {
    dir: TempDir,
    project: PathBuf,
    recorder: Recorder,
}

impl Harness {
    fn new(script: &[&str]) -> Self {
        Self::in_dir(tempfile::tempdir().unwrap(), script)
    }

    fn in_dir(dir: TempDir, script: &[&str]) -> Self {
        let project = dir.path().join("proyecto con espacios ñ");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("fake-claude.txt"), script.join("\n")).unwrap();
        Self {
            dir,
            project,
            recorder: Recorder::default(),
        }
    }

    fn request(&self, prompt: &str) -> HostStart {
        let data_dir = self.dir.path().join("datos");
        let run_id = Uuid::new_v4();
        HostStart {
            run_id,
            cwd: self.project.clone(),
            run_dir: data_dir.join("runs").join(run_id.to_string()),
            data_dir,
            prompt: prompt.into(),
            model: MODEL.into(),
        }
    }

    fn host(&self) -> ClaudeHost {
        let recorder = self.recorder.clone();
        ClaudeHost::new(
            fake_claude(),
            Box::new(move || {
                Box::new(TestBroker {
                    recorder: recorder.clone(),
                    pending: HashMap::new(),
                })
            }),
        )
    }

    async fn start(&self) -> HostedSession {
        self.host().start(self.request(PROMPT)).await.unwrap()
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.project.join(name)).unwrap()
    }

    fn stdin(&self) -> Vec<Value> {
        self.file("stdin.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn user_contents(&self) -> Vec<String> {
        self.stdin()
            .iter()
            .filter(|line| line["type"] == "user")
            .map(|line| line["message"]["content"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn assert_gone(&self) {
        let pid: u32 = self.file("pid.txt").parse().unwrap();
        let deadline = Instant::now() + WAIT;
        while pid_is_alive(pid) {
            assert!(Instant::now() < deadline, "fake Claude {pid} still alive");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn fake_claude() -> PathBuf {
    static FAKE: OnceLock<PathBuf> = OnceLock::new();
    FAKE.get_or_init(|| {
        if let Some(path) = env::var_os(FAKE_ENV) {
            return path.into();
        }
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("orq-host-fake");
        fs::create_dir_all(&dir).unwrap();
        let executable = dir.join(format!("claude{}", env::consts::EXE_SUFFIX));
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("host")
            .join("fake_claude.rs");
        let status = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition", "2024", "-o"])
            .arg(&executable)
            .arg(source)
            .status()
            .unwrap();
        assert!(status.success());
        executable
    })
    .clone()
}

async fn until(
    observations: &mut HostObservationReceiver,
    done: impl Fn(&HostObservation) -> bool,
) -> Vec<HostObservation> {
    let mut seen = Vec::new();
    loop {
        let observation = tokio::time::timeout(WAIT, observations.recv())
            .await
            .expect("observation in time")
            .expect("observation channel open");
        let finished = done(&observation);
        seen.push(observation);
        if finished {
            return seen;
        }
    }
}

fn is_state(state: RunState) -> impl Fn(&HostObservation) -> bool {
    move |observation| *observation == HostObservation::State(state)
}

fn is_exit(observation: &HostObservation) -> bool {
    matches!(observation, HostObservation::Exited { .. })
}

fn messages(observations: &[HostObservation]) -> Vec<(String, Speaker, String)> {
    observations
        .iter()
        .filter_map(|observation| match observation {
            HostObservation::Transcript(event) => match &event.body {
                EventBody::Message(Message { speaker, text, .. }) => {
                    Some((event.agent_id.clone(), *speaker, text.clone()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn opened(observations: &[HostObservation]) -> Vec<Uuid> {
    observations
        .iter()
        .filter_map(|observation| match observation {
            HostObservation::InteractionOpened(interaction) => Some(interaction.reference().id),
            _ => None,
        })
        .collect()
}

fn closed(observations: &[HostObservation]) -> Vec<ClosedInteraction> {
    observations
        .iter()
        .filter_map(|observation| match observation {
            HostObservation::InteractionClosed(closed) => Some(*closed),
            _ => None,
        })
        .collect()
}

fn allow() -> Answer {
    Answer::Permission(PermissionAnswer {
        decision: PermissionDecision::Allow,
        remember: false,
    })
}

async fn stop_and_drain(session: &mut HostedSession) -> Vec<HostObservation> {
    session.handle.stop().await.unwrap();
    until(&mut session.observations, is_exit).await
}

#[tokio::test(flavor = "multi_thread")]
async fn initializes_and_sends_the_skill_command_without_the_skill() {
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, TURN_END, CLOSE]);
    let mut session = harness.start().await;
    let session_id = session.id.session_id.clone();
    assert_eq!(session.id.kind, HostKind::Claude);
    assert!(!session.id.confirmed);
    let mut seen = until(&mut session.observations, is_state(RunState::Idle)).await;

    let args: Vec<String> = harness
        .file("args.txt")
        .lines()
        .map(str::to_owned)
        .collect();
    let expected = "-p --input-format stream-json --output-format stream-json --verbose --permission-prompt-tool stdio --permission-mode bypassPermissions --replay-user-messages --forward-subagent-text --model claude-sonnet-5-5 --session-id";
    let mut expected: Vec<String> = expected.split(' ').map(str::to_owned).collect();
    expected.push(session_id.clone());
    assert_eq!(args, expected);

    let stdin = harness.stdin();
    assert_eq!(stdin[0]["type"], "control_request");
    assert_eq!(
        stdin[0]["request"],
        json!({"subtype": "initialize", "hooks": {"PreToolUse": [{"matcher": null, "hookCallbackIds": ["orq_pause"]}]}})
    );
    let first = &stdin[1];
    let first_id = first["uuid"].as_str().unwrap().to_owned();
    assert_eq!(
        harness.file("stdin.jsonl").lines().nth(1).unwrap(),
        format!(
            r#"{{"type":"user","uuid":"{first_id}","message":{{"role":"user","content":"/orquestador {PROMPT}"}},"parent_tool_use_id":null,"session_id":"{session_id}"}}"#
        )
    );

    assert!(
        seen.contains(&HostObservation::SessionConfirmed(SessionRef {
            kind: HostKind::Claude,
            session_id: session_id.clone(),
            confirmed: true,
        }))
    );
    assert!(seen.contains(&HostObservation::State(RunState::Running)));
    assert_eq!(
        messages(&seen),
        vec![
            ("root".into(), Speaker::User, PROMPT.into()),
            (
                "root".into(),
                Speaker::System,
                "Skill orquestador cargada.".into()
            ),
            (
                "root".into(),
                Speaker::Assistant,
                "Inicio el trabajo.".into()
            ),
        ]
    );
    let HostObservation::Transcript(bubble) = &seen[0] else {
        panic!("user bubble first: {:?}", seen[0]);
    };
    assert_eq!(bubble.id, first_id);
    let assistant = seen.iter().find_map(|observation| match observation {
        HostObservation::Transcript(event) if event.id.starts_with("bbbbbbbb") => Some(event),
        _ => None,
    });
    assert_eq!(assistant.unwrap().model.as_deref(), Some("haiku"));

    seen.extend(stop_and_drain(&mut session).await);
    let debug = format!("{seen:?}");
    for hidden in [
        "persona@example.com",
        "org-secreta",
        "pipe-socket-secreto",
        "CONTENIDO DE LA SKILL",
        "/orquestador",
    ] {
        assert!(!debug.contains(hidden), "{hidden} leaked");
    }
    assert_eq!(
        seen[seen.len() - 2..],
        [
            HostObservation::State(RunState::Canceled),
            HostObservation::Exited { exit_code: Some(0) }
        ]
    );
    assert!(harness.dir.path().join("datos").join("runs").is_dir());
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn follow_ups_are_serialized_idempotent_and_link_native_tasks() {
    let follow_up = r#"expect "Segundo mensaje"
emit {"type":"user","uuid":"{uuid}","isReplay":true,"message":{"role":"user","content":"Segundo mensaje"},"parent_tool_use_id":null}
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}
emit {"type":"user","uuid":"dddddddd-dddd-4ddd-8ddd-dddddddddddd","message":{"role":"user","content":"[Request interrupted by user]"},"parent_tool_use_id":null}
emit {"type":"assistant","uuid":"eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee","message":{"content":[{"type":"tool_use","id":"toolu_agent","name":"Agent","input":{"description":"Explorar","subagent_type":"Explore"}}]},"parent_tool_use_id":null}
emit {"type":"system","subtype":"task_started","task_id":"a37be","tool_use_id":"toolu_agent","description":"Explorar","session_id":"{session}"}
emit {"type":"assistant","uuid":"ffffffff-ffff-4fff-8fff-ffffffffffff","agent_id":"a37be","message":{"content":[{"type":"text","text":"Trabajo del subagente."}]},"parent_tool_use_id":"toolu_agent"}
emit {"type":"assistant","uuid":"abababab-abab-4bab-8bab-abababababab","agent_id":"a37be","message":{"content":[{"type":"tool_use","id":"toolu_lanzar","name":"Bash","input":{"command":"orq lanzar --proveedor demo --meta \"C:\\scratch dir\\meta\\T1.json\" --brief b.md","description":"Lanza"}}]},"parent_tool_use_id":"toolu_agent"}
emit {"type":"assistant","uuid":"adadadad-adad-4dad-8dad-adadadadadad","agent_id":"a37be","message":{"content":[{"type":"tool_use","id":"toolu_cadena","name":"Bash","input":{"command":"true&&orq lanzar --meta C:\\scratch\\T2.json --brief b.md"}}]},"parent_tool_use_id":"toolu_agent"}
emit {"type":"assistant","uuid":"acacacac-acac-4cac-8cac-acacacacacac","message":{"content":[{"type":"tool_use","id":"toolu_comando","name":"Bash","input":{"command":"orq comando --meta otro.json"}}]},"parent_tool_use_id":null}
emit {"type":"system","subtype":"task_notification","task_id":"a37be","tool_use_id":"toolu_agent","status":"completed","summary":"Hecho","output_file":"C:\\tmp\\salida-secreta.txt"}
emit {"type":"result","subtype":"success","is_error":false,"result":"Listo","session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}
expect "Tercer mensaje"
expect "Cuarto mensaje"
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#;
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, TURN_END, follow_up, CLOSE]);
    let prefixed = format!("/orquestador {PROMPT}");
    let mut session = harness
        .host()
        .start(harness.request(&prefixed))
        .await
        .unwrap();
    let first = until(&mut session.observations, is_state(RunState::Idle)).await;
    assert_eq!(messages(&first)[0].2, prefixed);

    let second = UserMessage {
        id: Uuid::new_v4(),
        text: "Segundo mensaje".into(),
    };
    let receipt = session
        .handle
        .send_user_message(second.clone())
        .await
        .unwrap();
    assert_eq!(receipt.message_id, second.id);
    assert_eq!(
        session
            .handle
            .send_user_message(second.clone())
            .await
            .unwrap()
            .message_id,
        second.id
    );
    let conflict = UserMessage {
        id: second.id,
        text: "Otro texto".into(),
    };
    assert!(matches!(
        session.handle.send_user_message(conflict).await,
        Err(HostError::MessageConflict)
    ));
    let turn = until(&mut session.observations, is_state(RunState::Idle)).await;
    assert!(turn.contains(&HostObservation::Task(TaskLink {
        task_id: "a37be".into(),
        tool_use_id: "toolu_agent".into(),
        parent_agent_id: "root".into(),
        role: Some(WorkerRole::Exploration),
        plan_task_id: None,
        description: Some("Explorar".into()),
    })));
    let child = turn.iter().find_map(|observation| match observation {
        HostObservation::Transcript(event) if event.id.starts_with("ffffffff") => Some(event),
        _ => None,
    });
    let child = child.unwrap();
    assert_eq!(child.agent_id, "task:a37be");
    assert_eq!(child.parent_agent_id.as_deref(), Some("root"));
    assert_eq!(
        messages(&turn),
        vec![
            ("root".into(), Speaker::User, "Segundo mensaje".into()),
            (
                "task:a37be".into(),
                Speaker::Assistant,
                "Trabajo del subagente.".into()
            ),
        ]
    );
    assert!(!format!("{turn:?}").contains("salida-secreta"));
    let launches: Vec<&HostObservation> = turn
        .iter()
        .filter(|observation| matches!(observation, HostObservation::Launch(_)))
        .collect();
    assert_eq!(
        launches,
        [
            &HostObservation::Launch(LaunchLink {
                meta_path: r"C:\scratch dir\meta\T1.json".into(),
                parent_agent_id: "task:a37be".into(),
            }),
            &HostObservation::Launch(LaunchLink {
                meta_path: r"C:\scratch\T2.json".into(),
                parent_agent_id: "task:a37be".into(),
            })
        ]
    );

    for text in ["Tercer mensaje", "Cuarto mensaje"] {
        session
            .handle
            .send_user_message(UserMessage {
                id: Uuid::new_v4(),
                text: text.into(),
            })
            .await
            .unwrap();
    }
    until(&mut session.observations, is_state(RunState::Idle)).await;
    stop_and_drain(&mut session).await;
    assert_eq!(
        harness.user_contents(),
        [
            prefixed.as_str(),
            "Segundo mensaje",
            "Tercer mensaje",
            "Cuarto mensaje"
        ]
    );
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn requires_action_delivers_requests_to_the_broker_and_discards_echoes() {
    let tool_turn = r#"expect "Usa Bash"
emit {"type":"user","uuid":"{uuid}","isReplay":true,"message":{"role":"user","content":"Usa Bash"},"parent_tool_use_id":null}
PERMISSION
expect "perm-1"
emit {"type":"control_response","response":{"subtype":"success","request_id":"perm-1","response":{"behavior":"allow","updatedInput":{"command":"echo ok > ok.txt"}}}}
emit {"type":"control_response","response":{"subtype":"success","request_id":"req_desconocida","response":{}}}
emit {"type":"control_request","request_id":"raro-1","request":{"subtype":"mcp_message"}}
expect "raro-1"
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}
emit {"type":"control_request","request_id":"perm-2","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[]},"agent_id":"a37be"}}
emit {"type":"control_cancel_request","request_id":"perm-2"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#
        .replace("PERMISSION", PERMISSION);
    let echo_first = INITIALIZE.replacen(
        "\nemit",
        "\nemit {\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"perm-0\",\"response\":{\"behavior\":\"allow\"}}}\nemit",
        1,
    );
    let harness = Harness::new(&[&echo_first, FIRST_TURN, TURN_END, &tool_turn, CLOSE]);
    let mut session = harness.start().await;
    until(&mut session.observations, is_state(RunState::Idle)).await;

    session
        .handle
        .send_user_message(UserMessage {
            id: Uuid::new_v4(),
            text: "Usa Bash".into(),
        })
        .await
        .unwrap();
    let waiting = until(&mut session.observations, |observation| {
        matches!(observation, HostObservation::InteractionOpened(_))
    })
    .await;
    assert!(waiting.contains(&HostObservation::State(RunState::AwaitingInput)));
    let [permission] = opened(&waiting)[..] else {
        panic!("one interaction expected: {waiting:?}");
    };
    session.handle.answer(permission, allow()).await.unwrap();
    let rest = until(&mut session.observations, is_state(RunState::Idle)).await;
    assert!(matches!(
        session.handle.answer(permission, allow()).await,
        Err(HostError::StaleInteraction)
    ));

    let requests = harness.recorder.0.lock().unwrap().clone();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.request_id.as_str())
            .collect::<Vec<_>>(),
        ["perm-1", "perm-2"]
    );
    assert_eq!(requests[0].request["input"]["command"], "echo ok > ok.txt");
    let [withdrawn] = opened(&rest)[..] else {
        panic!("second interaction expected: {rest:?}");
    };
    assert_eq!(
        closed(&rest),
        [
            ClosedInteraction {
                id: permission,
                outcome: InteractionOutcome::Answered
            },
            ClosedInteraction {
                id: withdrawn,
                outcome: InteractionOutcome::Withdrawn
            },
        ]
    );
    assert_eq!(
        rest.iter()
            .filter(|observation| matches!(observation, HostObservation::State(_)))
            .count(),
        2
    );

    stop_and_drain(&mut session).await;
    let stdin = harness.stdin();
    let replies: Vec<&Value> = stdin
        .iter()
        .filter(|line| line["type"] == "control_response")
        .collect();
    assert_eq!(replies.len(), 2);
    assert_eq!(
        replies[0]["response"],
        json!({"subtype": "success", "request_id": "perm-1", "response": {"behavior": "allow", "updatedInput": {"command": "echo ok > ok.txt"}}})
    );
    assert_eq!(replies[1]["response"]["subtype"], "error");
    assert_eq!(replies[1]["response"]["request_id"], "raro-1");
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_closes_interactions_interrupts_and_closes_stdin() {
    let stop_turn = r#"expect "subtype":"interrupt"
emit {"type":"control_response","response":{"subtype":"success","request_id":"{request_id}","response":{"still_queued":[]}}}
emit {"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#;
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, PERMISSION, stop_turn, CLOSE]);
    let mut session = harness.start().await;
    let waiting = until(&mut session.observations, |observation| {
        matches!(observation, HostObservation::InteractionOpened(_))
    })
    .await;
    let [permission] = opened(&waiting)[..] else {
        panic!("one interaction expected: {waiting:?}");
    };

    let started = Instant::now();
    let ending = stop_and_drain(&mut session).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    let states: Vec<&HostObservation> = ending
        .iter()
        .filter(|observation| matches!(observation, HostObservation::State(_)))
        .collect();
    assert_eq!(
        states,
        [
            &HostObservation::State(RunState::Stopping),
            &HostObservation::State(RunState::Canceled)
        ]
    );
    assert_eq!(
        closed(&ending),
        [ClosedInteraction {
            id: permission,
            outcome: InteractionOutcome::Expired
        }]
    );
    assert!(ending.contains(&HostObservation::Exited { exit_code: Some(0) }));
    assert!(
        harness
            .stdin()
            .iter()
            .any(|line| line["request"]["subtype"] == "interrupt")
    );
    assert!(matches!(
        session
            .handle
            .send_user_message(UserMessage {
                id: Uuid::new_v4(),
                text: "Tarde".into(),
            })
            .await,
        Err(HostError::Inactive)
    ));
    assert!(matches!(
        session.handle.stop().await,
        Err(HostError::Inactive)
    ));
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unexpected_exit_closes_interactions_and_leaves_the_run_interrupted() {
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, PERMISSION, "exit 9"]);
    let mut session = harness.start().await;
    let seen = until(&mut session.observations, is_exit).await;
    let [permission] = opened(&seen)[..] else {
        panic!("one interaction expected: {seen:?}");
    };
    assert_eq!(
        seen[seen.len() - 3..],
        [
            HostObservation::InteractionClosed(ClosedInteraction {
                id: permission,
                outcome: InteractionOutcome::Expired
            }),
            HostObservation::State(RunState::Interrupted),
            HostObservation::Exited { exit_code: Some(9) },
        ]
    );
    assert!(matches!(
        session.handle.answer(permission, allow()).await,
        Err(HostError::Inactive)
    ));
    assert!(matches!(
        session
            .handle
            .send_user_message(UserMessage {
                id: Uuid::new_v4(),
                text: "Tarde".into(),
            })
            .await,
        Err(HostError::Inactive)
    ));
    assert!(matches!(
        session.handle.stop().await,
        Err(HostError::Inactive)
    ));
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_the_job_when_the_child_ignores_stdin_eof() {
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, TURN_END, "hang"]);
    let mut session = harness.start().await;
    until(&mut session.observations, is_state(RunState::Idle)).await;
    let started = Instant::now();
    let ending = stop_and_drain(&mut session).await;
    assert!(started.elapsed() >= Duration::from_secs(5));
    assert!(started.elapsed() < Duration::from_secs(15));
    assert!(ending.contains(&HostObservation::State(RunState::Canceled)));
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_handle_ends_the_job() {
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, TURN_END, "hang"]);
    let mut session = harness.start().await;
    until(&mut session.observations, is_state(RunState::Idle)).await;
    let HostedSession {
        handle,
        mut observations,
        ..
    } = session;
    drop(handle);
    let ending = until(&mut observations, is_exit).await;
    assert!(ending.contains(&HostObservation::State(RunState::Interrupted)));
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_uses_the_resume_flag_and_a_plain_first_message() {
    let resume_turn = r#"expect "type":"user"
emit {"type":"system","subtype":"init","session_id":"{session}","model":"haiku","permissionMode":"bypassPermissions"}
emit {"type":"user","uuid":"{uuid}","isReplay":true,"message":{"role":"user","content":"¿Qué color elegí?"},"parent_tool_use_id":null}
emit {"type":"user","uuid":"dddddddd-dddd-4ddd-8ddd-dddddddddddd","message":{"role":"user","content":"[Request interrupted by user]"},"parent_tool_use_id":null}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#;
    let harness = Harness::new(&[INITIALIZE, resume_turn, CLOSE]);
    let host = harness.host();
    let previous = SessionRef {
        kind: HostKind::Claude,
        session_id: "11111111-1111-4111-8111-111111111111".into(),
        confirmed: true,
    };
    assert_eq!(
        host.resume_command(&previous).as_deref(),
        Some("claude --resume 11111111-1111-4111-8111-111111111111")
    );
    let unconfirmed = SessionRef {
        confirmed: false,
        ..previous.clone()
    };
    assert_eq!(host.resume_command(&unconfirmed), None);
    let invalid = SessionRef {
        session_id: "--model".into(),
        ..previous.clone()
    };
    assert!(matches!(
        host.resume(harness.request("x"), &invalid).await,
        Err(HostError::Unavailable(_))
    ));

    let mut session = host
        .resume(harness.request("¿Qué color elegí?"), &previous)
        .await
        .unwrap();
    assert_eq!(session.id.session_id, previous.session_id);
    let seen = until(&mut session.observations, is_state(RunState::Idle)).await;
    assert!(seen.contains(&HostObservation::SessionConfirmed(previous.clone())));
    assert_eq!(
        messages(&seen),
        [("root".into(), Speaker::User, "¿Qué color elegí?".into())]
    );
    stop_and_drain(&mut session).await;
    let args = harness.file("args.txt");
    assert!(args.ends_with(
        "--permission-mode\nbypassPermissions\n--replay-user-messages\n--forward-subagent-text\n--model\nclaude-sonnet-5-5\n--resume\n11111111-1111-4111-8111-111111111111"
    ));
    assert!(!args.contains("--session-id"));
    assert_eq!(harness.user_contents(), ["¿Qué color elegí?"]);
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_requires_the_minimum_version_and_the_skill() {
    let cases = [
        (
            INITIALIZE.replace("2.1.334", "2.1.333"),
            "Se necesita Claude Code 2.1.334 o posterior.",
        ),
        (
            INITIALIZE.replace(r#""orquestador""#, r#""otra""#),
            "La skill orquestador no está disponible en Claude Code.",
        ),
    ];
    for (initialize, message) in cases {
        let harness = Harness::new(&[&initialize, CLOSE]);
        let Err(error) = harness.host().start(harness.request(PROMPT)).await else {
            panic!("startup should fail");
        };
        assert!(matches!(error, HostError::Unavailable(_)));
        assert_eq!(error.to_string(), message);
        assert!(harness.stdin().iter().all(|line| line["type"] != "user"));
        harness.assert_gone().await;
    }
    let missing = ClaudeHost::new(
        "C:/no/existe/claude.exe",
        Box::new(|| Box::new(orq_server::host::UnsupportedInteractions)),
    );
    let harness = Harness::new(&[CLOSE]);
    assert!(matches!(
        missing.start(harness.request(PROMPT)).await,
        Err(HostError::Unavailable(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn long_lines_are_read_and_oversized_lines_are_discarded() {
    let long_turn = r#"expect "type":"user"
fill 17000000
emit {"type":"assistant","uuid":"dddddddd-dddd-4ddd-8ddd-dddddddddddd","message":{"content":[{"type":"text","text":"{fill}"}]},"parent_tool_use_id":null}
fill 70000
emit {"type":"assistant","uuid":"eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee","message":{"content":[{"type":"text","text":"{fill}"}]},"parent_tool_use_id":null}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#;
    let harness = Harness::new(&["fill 60000", INITIALIZE, long_turn, CLOSE]);
    let mut session = harness.start().await;
    let seen = until(&mut session.observations, is_state(RunState::Idle)).await;
    let texts: Vec<(&str, usize)> = seen
        .iter()
        .filter_map(|observation| match observation {
            HostObservation::Transcript(event) => match &event.body {
                EventBody::Message(message) if message.speaker == Speaker::Assistant => {
                    Some((event.id.as_str(), message.text.len()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        [("eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee:0", TEXT_LIMIT)]
    );
    stop_and_drain(&mut session).await;
    harness.assert_gone().await;
}

#[test]
fn child_environment_keeps_only_the_allowed_claude_variable() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(env::current_exe().unwrap())
        .args(["--exact", "--ignored", "--nocapture", "environment_probe"])
        .env(PROBE_ENV, dir.path())
        .env(FAKE_ENV, fake_claude())
        .env("CLAUDE_CONFIG_DIR", dir.path().join("config"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_SESSION_ID", "padre")
        .env("Claude_Mixed_Case", "1")
        .env("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "0")
        .env("ORQ_APP_RUN_ID", "heredado")
        .env("ORQ_HOST_KEEP", "si")
        .status()
        .unwrap();
    assert!(status.success());
    assert!(dir.path().join("probe.ok").is_file());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn environment_probe() {
    let Some(root) = env::var_os(PROBE_ENV) else {
        return;
    };
    let root = PathBuf::from(root);
    let harness = Harness::in_dir(
        TempDir::new_in(&root).unwrap(),
        &[INITIALIZE, FIRST_TURN, TURN_END, CLOSE],
    );
    let request = harness.request(PROMPT);
    let mut session = harness.host().start(request.clone()).await.unwrap();
    until(&mut session.observations, is_state(RunState::Idle)).await;
    stop_and_drain(&mut session).await;
    harness.assert_gone().await;

    let environment: HashMap<String, String> = harness
        .file("env.txt")
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_uppercase(), value.to_owned()))
        .collect();
    let mut claude: Vec<&str> = environment
        .keys()
        .map(String::as_str)
        .filter(|name| name.starts_with("CLAUDE"))
        .collect();
    claude.sort_unstable();
    assert_eq!(
        claude,
        ["CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "CLAUDE_CONFIG_DIR"]
    );
    let expected = [
        ("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "1".to_owned()),
        (
            "CLAUDE_CONFIG_DIR",
            root.join("config").display().to_string(),
        ),
        ("ORQ_DATA_DIR", request.data_dir.display().to_string()),
        ("ORQ_APP_RUN_ID", request.run_id.to_string()),
        ("ORQ_APP_RUN_DIR", request.run_dir.display().to_string()),
        ("ORQ_HOST_KEEP", "si".to_owned()),
    ];
    for (name, value) in expected {
        assert_eq!(environment.get(name), Some(&value), "{name}");
    }
    assert!(request.run_dir.is_dir());
    fs::write(root.join("probe.ok"), "1").unwrap();
}

const PAUSE_REASON: &str = "Orquestador en pausa: no ejecutes herramientas ni lances trabajadores hasta que el usuario lo reanude.";
const RESUME_MESSAGE: &str = "Reanudado por el usuario: continúa donde lo dejaste.";
const PAUSED_FLAG: &str = "pausado.txt";

fn hook(id: &str, callback: &str, agent: Option<&str>, tool: &str, input: Value) -> String {
    let mut hook_input =
        json!({"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input});
    if let Some(agent) = agent {
        hook_input["agent_id"] = json!(agent);
    }
    let request = json!({"type": "control_request", "request_id": id, "request": {"subtype": "hook_callback", "callback_id": callback, "input": hook_input}});
    format!("emit {request}\nexpect \"{id}\"")
}

fn deny_hook() -> Value {
    json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": PAUSE_REASON}})
}

fn replies(harness: &Harness) -> HashMap<String, Value> {
    harness
        .stdin()
        .into_iter()
        .filter(|line| line["type"] == "control_response")
        .map(|line| {
            let response = &line["response"];
            (
                response["request_id"].as_str().unwrap().to_owned(),
                response["response"].clone(),
            )
        })
        .collect()
}

fn interrupts(harness: &Harness) -> usize {
    harness
        .stdin()
        .iter()
        .filter(|line| line["request"]["subtype"] == "interrupt")
        .count()
}

fn system_messages(observations: &[HostObservation]) -> Vec<String> {
    messages(observations)
        .into_iter()
        .filter(|(agent, speaker, _)| agent == "root" && *speaker == Speaker::System)
        .map(|(_, _, text)| text)
        .collect()
}

fn is_message(text: &'static str) -> impl Fn(&HostObservation) -> bool {
    move |observation| {
        matches!(observation, HostObservation::Transcript(event)
            if matches!(&event.body, EventBody::Message(message) if message.text == text))
    }
}

fn has_state(observations: &[HostObservation]) -> bool {
    observations
        .iter()
        .any(|observation| matches!(observation, HostObservation::State(_)))
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_with_a_live_subagent_denies_the_root_agents_and_launches_without_interrupting() {
    let agent_turn = r#"emit {"type":"assistant","uuid":"eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee","message":{"content":[{"type":"tool_use","id":"toolu_agent","name":"Agent","input":{"description":"[A-backend] Implementa la pausa","subagent_type":"general-purpose","run_in_background":true}}]},"parent_tool_use_id":null}
emit {"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_agent","description":"[A-backend] Implementa la pausa","task_type":"local_agent","is_backgrounded":true,"session_id":"{session}"}
emit {"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a1","task_type":"local_agent"}],"session_id":"{session}"}
emit {"type":"control_request","request_id":"perm-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"echo ok"},"tool_use_id":"toolu_bash","agent_id":"a1"}}"#;
    let paused = [
        format!("await {PAUSED_FLAG}\nexpect \"perm-1\""),
        hook("hook-root", "orq_pause", None, "Bash", json!({"command": "ls"})),
        hook("hook-agent", "orq_pause", Some("a1"), "Agent", json!({"description": "Otro"})),
        hook(
            "hook-launch",
            "orq_pause",
            Some("a1"),
            "Bash",
            json!({"command": "orq lanzar --proveedor demo --brief b.md"}),
        ),
        hook("hook-read", "orq_pause", Some("a1"), "Read", json!({"file_path": "a.rs"})),
        hook("hook-other", "otro", None, "Bash", json!({"command": "ls"})),
        TURN_END.to_owned(),
        r#"emit {"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_agent","status":"completed","summary":"Hecho"}
emit {"type":"system","subtype":"background_tasks_changed","tasks":[],"session_id":"{session}"}"#
            .to_owned(),
    ]
    .join("\n");
    let resumed = r#"expect Reanudado por el usuario
emit {"type":"user","uuid":"{uuid}","isReplay":true,"message":{"role":"user","content":"Reanudado por el usuario: continúa donde lo dejaste."},"parent_tool_use_id":null}
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#;
    let allowed = hook(
        "hook-free",
        "orq_pause",
        None,
        "Bash",
        json!({"command": "ls"}),
    );
    let harness = Harness::new(&[
        INITIALIZE, FIRST_TURN, &allowed, agent_turn, &paused, resumed, CLOSE,
    ]);
    let mut session = harness.start().await;
    let started = until(&mut session.observations, |observation| {
        matches!(observation, HostObservation::InteractionOpened(_))
    })
    .await;
    assert!(started.contains(&HostObservation::Task(TaskLink {
        task_id: "a1".into(),
        tool_use_id: "toolu_agent".into(),
        parent_agent_id: "root".into(),
        role: None,
        plan_task_id: Some("A-backend".into()),
        description: Some("[A-backend] Implementa la pausa".into()),
    })));
    let [permission] = opened(&started)[..] else {
        panic!("one interaction expected: {started:?}");
    };

    session.handle.pause().await.unwrap();
    session.handle.pause().await.unwrap();
    fs::write(harness.project.join(PAUSED_FLAG), "1").unwrap();
    let pausing = until(&mut session.observations, |observation| {
        matches!(observation, HostObservation::Transcript(event)
            if event.agent_id == "task:a1" && matches!(event.body, EventBody::Status(_)))
    })
    .await;
    assert_eq!(system_messages(&pausing), ["Orquestador en pausa."]);
    assert_eq!(
        closed(&pausing),
        [ClosedInteraction {
            id: permission,
            outcome: InteractionOutcome::Withdrawn
        }]
    );
    assert!(!has_state(&pausing), "{pausing:?}");
    assert!(matches!(
        session
            .handle
            .send_user_message(UserMessage {
                id: Uuid::new_v4(),
                text: "Durante la pausa".into(),
            })
            .await,
        Err(HostError::Paused)
    ));
    assert!(matches!(
        session.handle.answer(permission, allow()).await,
        Err(HostError::Paused)
    ));

    session.handle.resume().await.unwrap();
    assert!(matches!(
        session.handle.resume().await,
        Err(HostError::NotPaused)
    ));
    let resuming = until(&mut session.observations, is_state(RunState::Idle)).await;
    assert_eq!(system_messages(&resuming), ["Orquestador reanudado."]);
    assert!(
        messages(&resuming)
            .iter()
            .all(|(_, speaker, _)| *speaker != Speaker::User)
    );
    assert_eq!(
        resuming
            .iter()
            .filter(|observation| matches!(observation, HostObservation::State(_)))
            .collect::<Vec<_>>(),
        [
            &HostObservation::State(RunState::Running),
            &HostObservation::State(RunState::Idle)
        ]
    );
    stop_and_drain(&mut session).await;

    let replies = replies(&harness);
    assert_eq!(replies["hook-free"], json!({}));
    assert_eq!(
        replies["perm-1"],
        json!({"behavior": "deny", "message": PAUSE_REASON})
    );
    for denied in ["hook-root", "hook-agent", "hook-launch"] {
        assert_eq!(replies[denied], deny_hook(), "{denied}");
    }
    for allowed in ["hook-read", "hook-other"] {
        assert_eq!(replies[allowed], json!({}), "{allowed}");
    }
    assert_eq!(interrupts(&harness), 0);
    let stdin = harness.stdin();
    let resume = stdin
        .iter()
        .find(|line| line["type"] == "user" && line["message"]["content"] == RESUME_MESSAGE)
        .unwrap();
    assert!(Uuid::parse_str(resume["uuid"].as_str().unwrap()).is_ok());
    assert_eq!(resume["session_id"], session.id.session_id.as_str());
    assert_eq!(
        harness.user_contents(),
        [format!("/orquestador {PROMPT}").as_str(), RESUME_MESSAGE]
    );
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_interrupts_a_busy_turn_without_live_workers() {
    let interrupted = r#"expect "subtype":"interrupt"
emit {"type":"control_response","response":{"subtype":"success","request_id":"{request_id}","response":{"still_queued":[]}}}
emit {"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}
emit {"type":"assistant","uuid":"dddddddd-dddd-4ddd-8ddd-dddddddddddd","message":{"content":[{"type":"text","text":"Marca"}]},"parent_tool_use_id":null}
expect Reanudado por el usuario
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}"#;
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, interrupted, CLOSE]);
    let mut session = harness.start().await;
    until(&mut session.observations, is_message("Inicio el trabajo.")).await;
    session.handle.pause().await.unwrap();
    let paused = until(&mut session.observations, is_message("Marca")).await;
    assert!(!has_state(&paused), "{paused:?}");
    assert_eq!(interrupts(&harness), 1);
    session.handle.resume().await.unwrap();
    until(&mut session.observations, is_state(RunState::Running)).await;
    let ending = stop_and_drain(&mut session).await;
    assert!(ending.contains(&HostObservation::State(RunState::Canceled)));
    assert_eq!(interrupts(&harness), 2);
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_never_interrupts_a_foreground_launch_and_stop_still_ends_a_paused_run() {
    let launch = r#"emit {"type":"assistant","uuid":"eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee","message":{"content":[{"type":"tool_use","id":"toolu_lanzar","name":"Bash","input":{"command":"orq lanzar --proveedor demo --brief b.md"}}]},"parent_tool_use_id":null}
await PAUSED_FLAG
emit {"type":"user","uuid":"abababab-abab-4bab-8bab-abababababab","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_lanzar","content":"Hecho"}]},"parent_tool_use_id":null}
emit {"type":"assistant","uuid":"dddddddd-dddd-4ddd-8ddd-dddddddddddd","message":{"content":[{"type":"text","text":"Marca"}]},"parent_tool_use_id":null}"#
        .replace("PAUSED_FLAG", PAUSED_FLAG);
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, &launch, CLOSE]);
    let mut session = harness.start().await;
    until(&mut session.observations, |observation| {
        matches!(observation, HostObservation::Transcript(event)
            if matches!(&event.body, EventBody::ToolUse(tool) if tool.call_id == "toolu_lanzar"))
    })
    .await;
    session.handle.pause().await.unwrap();
    fs::write(harness.project.join(PAUSED_FLAG), "1").unwrap();
    until(&mut session.observations, is_message("Marca")).await;
    assert_eq!(interrupts(&harness), 0);
    let ending = stop_and_drain(&mut session).await;
    assert_eq!(
        ending
            .iter()
            .filter(|observation| matches!(observation, HostObservation::State(_)))
            .collect::<Vec<_>>(),
        [
            &HostObservation::State(RunState::Stopping),
            &HostObservation::State(RunState::Canceled)
        ]
    );
    assert!(matches!(
        session.handle.resume().await,
        Err(HostError::Inactive)
    ));
    harness.assert_gone().await;
}

fn control(id: &str, request: Value) -> String {
    let line = json!({"type": "control_request", "request_id": id, "request": request});
    format!("emit {line}\nexpect \"{id}\"")
}

fn errors(harness: &Harness) -> Vec<String> {
    harness
        .stdin()
        .into_iter()
        .filter(|line| line["type"] == "control_response" && line["response"]["subtype"] == "error")
        .map(|line| line["response"]["request_id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn paused_hooks_deny_launch_variants_and_malformed_callbacks_never_block_the_host() {
    let denied_launches = [
        ("lanzar-exe", "Bash", "orq.exe lanzar --brief b.md"),
        (
            "lanzar-ruta",
            "Bash",
            r"C:\Herramientas\orq.exe lanzar --brief b.md",
        ),
        (
            "lanzar-ps",
            "PowerShell",
            r"& 'C:\Program Files\orq\orq.exe' lanzar --brief b.md",
        ),
        ("lanzar-cmd", "Bash", "cmd /c orq lanzar --brief b.md"),
        ("lanzar-comillas", "Bash", r#"orq "lanzar" --brief b.md"#),
        ("lanzar-concatenado", "Bash", r#"orq lan"za"r --brief b.md"#),
        (
            "lanzar-cadena",
            "Bash",
            "cd sub && orq --config c.json lanzar --brief b.md",
        ),
        ("lanzar-tabulador", "Bash", "orq\tlanzar --brief b.md"),
    ];
    let allowed_commands = [
        ("permitida-stats", "Bash", "orq stats"),
        ("permitida-eco", "Bash", "echo lanzar-informe"),
        ("permitida-cargo", "Bash", "cargo test lanzar"),
        ("permitida-rg", "PowerShell", "rg lanzar crates/"),
        ("permitida-git", "Bash", "git log --grep lanzar"),
        ("permitida-sin-shell", "Grep", "orq lanzar --brief b.md"),
    ];
    let unpaused = [
        control(
            "libre-sin-entrada",
            json!({"subtype": "hook_callback", "callback_id": "orq_pause"}),
        ),
        control(
            "libre-texto",
            json!({"subtype": "hook_callback", "callback_id": "orq_pause", "input": "texto"}),
        ),
        hook(
            "libre-lanzar",
            "orq_pause",
            Some("a1"),
            "Bash",
            json!({"command": "orq lanzar --brief b.md"}),
        ),
        control("desconocida", json!({"subtype": "desconocido"})),
        control("sin-subtipo", json!("texto")),
        r#"emit {"type":"control_request","request":{"subtype":"hook_callback","callback_id":"orq_pause"}}
emit {"type":"control_request","request_id":7,"request":{"subtype":"hook_callback","callback_id":"orq_pause"}}
emit {"type":"assistant","uuid":"edededed-eded-4ded-8ded-edededededed","message":{"content":[{"type":"text","text":"Sin pausa"}]},"parent_tool_use_id":null}"#
            .to_owned(),
    ]
    .join("\n");
    let mut paused = vec![format!("await {PAUSED_FLAG}")];
    paused.extend(
        denied_launches
            .iter()
            .chain(&allowed_commands)
            .map(|(id, tool, command)| {
                hook(
                    id,
                    "orq_pause",
                    Some("a1"),
                    tool,
                    json!({"command": command}),
                )
            }),
    );
    paused.extend([
        hook(
            "lanzar-fondo",
            "orq_pause",
            Some("a1"),
            "Bash",
            json!({"command": "orq lanzar --brief b.md", "run_in_background": true}),
        ),
        hook("tarea", "orq_pause", Some("a1"), "Task", json!({"description": "Otra"})),
        control(
            "agente-numerico",
            json!({"subtype": "hook_callback", "callback_id": "orq_pause", "input": {"agent_id": 7, "tool_name": "Read", "tool_input": {"file_path": "a.rs"}}}),
        ),
        control(
            "pausa-sin-entrada",
            json!({"subtype": "hook_callback", "callback_id": "orq_pause"}),
        ),
        r#"emit {"type":"assistant","uuid":"dddddddd-dddd-4ddd-8ddd-dddddddddddd","message":{"content":[{"type":"text","text":"Marca"}]},"parent_tool_use_id":null}"#
            .to_owned(),
    ]);
    let paused = paused.join("\n");
    let resumed = r#"expect Reanudado por el usuario
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#;
    let harness = Harness::new(&[
        INITIALIZE, FIRST_TURN, TURN_END, &unpaused, &paused, resumed, CLOSE,
    ]);
    let mut session = harness.start().await;
    until(&mut session.observations, is_message("Sin pausa")).await;
    session.handle.pause().await.unwrap();
    fs::write(harness.project.join(PAUSED_FLAG), "1").unwrap();
    until(&mut session.observations, is_message("Marca")).await;
    session.handle.resume().await.unwrap();
    until(&mut session.observations, is_state(RunState::Idle)).await;
    stop_and_drain(&mut session).await;
    harness.assert_gone().await;

    let replies = replies(&harness);
    let allowed = ["libre-sin-entrada", "libre-texto", "libre-lanzar"]
        .into_iter()
        .chain(allowed_commands.iter().map(|(id, _, _)| *id));
    for allowed in allowed {
        assert_eq!(replies[allowed], json!({}), "{allowed}");
    }
    let denied = denied_launches.iter().map(|(id, _, _)| *id).chain([
        "lanzar-fondo",
        "tarea",
        "agente-numerico",
        "pausa-sin-entrada",
    ]);
    for id in denied {
        assert_eq!(replies[id], deny_hook(), "{id}");
    }
    assert_eq!(errors(&harness), ["desconocida", "sin-subtipo"]);
    assert_eq!(interrupts(&harness), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn plan_task_ids_come_only_from_an_exact_ascii_bracketed_prefix() {
    let long_text = "é".repeat(100_000);
    let cases: Vec<(Value, Option<&str>)> = vec![
        (json!("[P1] Implementa"), Some("P1")),
        (json!(r"[P1\x] Implementa"), None),
        (json!(r"[..\..\plan] Implementa"), None),
        (json!("[..] Revisa"), None),
        (json!("[a..b] Revisa"), Some("a..b")),
        (json!("[ＰＩ] Revisa"), None),
        (json!("[Ñ1] Revisa"), None),
        (json!("[P1\u{0301}] Revisa"), None),
        (json!("[[P1]] Revisa"), None),
        (json!("[P1]] Revisa"), None),
        (json!("[P1][P2] Revisa"), None),
        (json!("【P1】 Revisa"), None),
        (json!("[P1]\tRevisa"), None),
        (json!(format!("[{}", "é".repeat(400))), None),
        (json!(format!("[P1] {long_text}")), Some("P1")),
        (json!(5), None),
        (Value::Null, None),
    ];
    let lines: Vec<String> = cases
        .iter()
        .enumerate()
        .flat_map(|(index, (description, _))| {
            let call = json!({"type": "assistant", "uuid": format!("00000000-0000-4000-8000-{index:012}"), "message": {"content": [{"type": "tool_use", "id": format!("toolu_{index}"), "name": "Agent", "input": {"description": description, "subagent_type": "general-purpose"}}]}, "parent_tool_use_id": null});
            let started = json!({"type": "system", "subtype": "task_started", "task_id": format!("t{index}"), "tool_use_id": format!("toolu_{index}"), "description": description, "task_type": "local_agent", "session_id": "{session}"});
            [format!("emit {call}"), format!("emit {started}")]
        })
        .collect();
    let agents = lines.join("\n");
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, &agents, TURN_END, CLOSE]);
    let mut session = harness.start().await;
    let turn = until(&mut session.observations, is_state(RunState::Idle)).await;
    stop_and_drain(&mut session).await;
    harness.assert_gone().await;

    let links: HashMap<String, TaskLink> = turn
        .into_iter()
        .filter_map(|observation| match observation {
            HostObservation::Task(link) => Some((link.task_id.clone(), link)),
            _ => None,
        })
        .collect();
    assert_eq!(links.len(), cases.len());
    for (index, (description, expected)) in cases.iter().enumerate() {
        let link = &links[&format!("t{index}")];
        assert_eq!(link.plan_task_id.as_deref(), *expected, "{description}");
        assert!(
            link.description
                .as_ref()
                .is_none_or(|text| text.len() <= TEXT_LIMIT)
        );
    }
}

const MARK: &str = r#"emit {"type":"assistant","uuid":"dddddddd-dddd-4ddd-8ddd-dddddddddddd","message":{"content":[{"type":"text","text":"Marca"}]},"parent_tool_use_id":null}"#;

const PAUSE_INTERRUPT: &str = r#"expect "subtype":"interrupt"
emit {"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}
emit {"type":"assistant","uuid":"edededed-eded-4ded-8ded-edededededed","message":{"content":[{"type":"text","text":"Interrumpido"}]},"parent_tool_use_id":null}"#;

async fn assert_pause_interrupts_after(busy: &str) {
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, busy, MARK, PAUSE_INTERRUPT, CLOSE]);
    let mut session = harness.start().await;
    until(&mut session.observations, is_message("Marca")).await;
    session.handle.pause().await.unwrap();
    until(&mut session.observations, is_message("Interrumpido")).await;
    assert_eq!(interrupts(&harness), 1);
    stop_and_drain(&mut session).await;
    assert_eq!(interrupts(&harness), 1);
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shell_commands_that_only_mention_lanzar_never_hold_off_the_pause_interrupt() {
    let commands = [
        ("toolu_cargo", "Bash", "cargo test lanzar"),
        ("toolu_rg", "PowerShell", "rg lanzar crates/"),
        ("toolu_git", "Bash", "git log --grep lanzar"),
    ];
    let busy: Vec<String> = commands
        .iter()
        .map(|(id, tool, command)| {
            let call = json!({"type": "assistant", "uuid": Uuid::new_v4(), "message": {"content": [{"type": "tool_use", "id": id, "name": tool, "input": {"command": command}}]}, "parent_tool_use_id": null});
            format!("emit {call}")
        })
        .collect();
    assert_pause_interrupts_after(&busy.join("\n")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreground_subagent_moved_to_the_background_and_gone_never_holds_off_the_pause_interrupt()
 {
    let busy = r#"emit {"type":"assistant","uuid":"eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee","message":{"content":[{"type":"tool_use","id":"toolu_agent","name":"Agent","input":{"description":"[A1] Explora","subagent_type":"Explore"}}]},"parent_tool_use_id":null}
emit {"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_agent","description":"[A1] Explora","task_type":"local_agent","session_id":"{session}"}
emit {"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a1","task_type":"local_agent"}],"session_id":"{session}"}
emit {"type":"user","uuid":"abababab-abab-4bab-8bab-abababababab","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_agent","content":"En segundo plano"}]},"parent_tool_use_id":null}
emit {"type":"system","subtype":"background_tasks_changed","tasks":[],"session_id":"{session}"}"#;
    assert_pause_interrupts_after(busy).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_while_a_paused_run_stops_report_an_inactive_run() {
    let stopping = r#"expect "subtype":"interrupt"
expect "subtype":"interrupt"
await detenido.txt
emit {"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"{session}"}"#;
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, stopping, CLOSE]);
    let mut session = harness.start().await;
    until(&mut session.observations, is_message("Inicio el trabajo.")).await;
    session.handle.pause().await.unwrap();
    let stop = tokio::spawn(session.handle.stop());
    until(&mut session.observations, is_state(RunState::Stopping)).await;
    assert!(matches!(
        session.handle.answer(Uuid::new_v4(), allow()).await,
        Err(HostError::Inactive)
    ));
    fs::write(harness.project.join("detenido.txt"), "1").unwrap();
    stop.await.unwrap().unwrap();
    until(&mut session.observations, is_exit).await;
    assert_eq!(interrupts(&harness), 2);
    harness.assert_gone().await;
}

const AGENT_CALL: &str = r#"emit {"type":"assistant","uuid":"eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee","message":{"content":[{"type":"tool_use","id":"toolu_agent","name":"Agent","input":{"description":"[A1] Explora","subagent_type":"Explore"}}]},"parent_tool_use_id":null}
emit {"type":"result","subtype":"success","is_error":false,"result":"Parcial","session_id":"{session}"}"#;

#[tokio::test(flavor = "multi_thread")]
async fn pause_never_interrupts_an_agent_call_whose_task_has_not_started_even_after_a_result() {
    let agent = format!(
        r#"{AGENT_CALL}
{MARK}
await {PAUSED_FLAG}
emit {{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_agent","description":"[A1] Explora","task_type":"local_agent","session_id":"{{session}}"}}
emit {{"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_agent","status":"completed","summary":"Hecho"}}
emit {{"type":"user","uuid":"abababab-abab-4bab-8bab-abababababab","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_agent","content":"Hecho"}}]}},"parent_tool_use_id":null}}
emit {{"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{{session}}"}}
emit {{"type":"assistant","uuid":"edededed-eded-4ded-8ded-edededededed","message":{{"content":[{{"type":"text","text":"Terminado"}}]}},"parent_tool_use_id":null}}"#
    );
    let harness = Harness::new(&[INITIALIZE, FIRST_TURN, &agent, CLOSE]);
    let mut session = harness.start().await;
    until(&mut session.observations, is_message("Marca")).await;
    session.handle.pause().await.unwrap();
    fs::write(harness.project.join(PAUSED_FLAG), "1").unwrap();
    until(&mut session.observations, is_message("Terminado")).await;
    assert_eq!(interrupts(&harness), 0);
    stop_and_drain(&mut session).await;
    assert_eq!(interrupts(&harness), 0);
    harness.assert_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_call_left_by_an_idle_turn_never_holds_off_the_pause_interrupt() {
    let busy = format!(
        r#"{AGENT_CALL}
emit {{"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{{session}}"}}
emit {{"type":"system","subtype":"session_state_changed","state":"running","session_id":"{{session}}"}}"#
    );
    assert_pause_interrupts_after(&busy).await;
}

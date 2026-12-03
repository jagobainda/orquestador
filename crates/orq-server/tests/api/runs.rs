use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::{Method, StatusCode};
use orq_core::interaction::{Interaction, InteractionKind, InteractionRef, Permission};
use orq_core::projection::{FramePayload, OpenedInteraction, RunState};
use orq_engine::store::app::AppStore;
use orq_engine::supervisor::process::pid_is_alive;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    App, CLOSE, FIRST_TURN, INITIALIZE, MODEL, PERMISSION, PROMPT, SECOND_END, SECOND_TURN,
    UNKNOWN_ID, WAIT, assert_contiguous, data_root,
};

const MESSAGE_ID: &str = "22222222-2222-4222-8222-222222222222";
const FOLLOW_UP: &str = "Sigue con la segunda parte.";
const RACE_ROUNDS: usize = 6;

async fn assert_gone(project: &Path) {
    let pid: u32 = fs::read_to_string(project.join("pid.txt"))
        .unwrap()
        .parse()
        .unwrap();
    let deadline = Instant::now() + WAIT;
    while pid_is_alive(pid) {
        assert!(Instant::now() < deadline, "fake Claude {pid} still alive");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn user_contents(project: &Path) -> Vec<String> {
    fs::read_to_string(project.join("stdin.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["type"] == "user")
        .map(|line| line["message"]["content"].as_str().unwrap().to_owned())
        .collect()
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event["type"] == kind)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn hosted_run_goes_from_start_to_stop_through_a_message_and_a_permission() {
    let app = App::new().await;
    let script = [
        INITIALIZE,
        FIRST_TURN,
        SECOND_TURN,
        PERMISSION,
        SECOND_END,
        CLOSE,
    ];
    let (project_id, project) = app.project("proyecto con espacios ñ", &script).await;
    assert!(app.active_runs().await.is_empty());

    let started = app
        .post(
            "/api/v1/runs",
            json!({"projectId": project_id, "prompt": PROMPT, "model": MODEL}),
        )
        .await;
    assert_eq!(started.status, StatusCode::CREATED);
    let run = started.json()["run"].take();
    let run_id = run["id"].as_str().unwrap();
    assert_eq!(run["projectId"], project_id.as_str());
    assert_eq!(run["state"], "starting");
    assert_eq!(run["endedAt"], Value::Null);
    assert_eq!(run["hostSessionId"], Value::Null);
    assert_eq!(run["resumeCommand"], Value::Null);

    let idle = app.until_state(run_id, "idle").await;
    assert_eq!(
        idle,
        json!({"runId": run_id, "projectId": project_id, "state": "idle", "pendingInteractions": 0})
    );
    app.post(
        "/api/v1/runs",
        json!({"projectId": project_id, "prompt": PROMPT, "model": MODEL}),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "project_busy");
    let listed = app
        .get(&format!("/api/v1/projects/{project_id}/runs"))
        .await
        .json();
    assert_eq!(listed["runs"].as_array().unwrap().len(), 1);
    assert_eq!(listed["runs"][0]["id"], run_id);

    let run_uri = format!("/api/v1/runs/{run_id}");
    let messages = format!("{run_uri}/messages");
    let message = json!({"messageId": MESSAGE_ID, "text": FOLLOW_UP});
    for _ in 0..2 {
        let accepted = app.post(&messages, message.clone()).await;
        assert_eq!(accepted.status, StatusCode::ACCEPTED);
        assert_eq!(accepted.json(), json!({"messageId": MESSAGE_ID}));
    }
    app.post(
        &messages,
        json!({"messageId": MESSAGE_ID, "text": "Otro texto."}),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "message_conflict");
    for body in [
        json!({"messageId": MESSAGE_ID, "text": "  "}),
        json!({"messageId": "no-es-uuid", "text": "Hola"}),
        json!({"messageId": MESSAGE_ID, "text": "Hola", "agentId": "task:1"}),
    ] {
        app.post(&messages, body)
            .await
            .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    }

    let waiting = app
        .until_active(run_id, |active| active["pendingInteractions"] == 1)
        .await;
    assert_eq!(waiting["state"], "awaiting_input");
    let snapshot = app.get(&run_uri).await.json();
    assert_eq!(snapshot["run"]["state"], "awaiting_input");
    let interactions = snapshot["interactions"].as_array().unwrap();
    assert_eq!(interactions.len(), 1);
    assert_eq!(interactions[0]["kind"], "permission");
    assert_eq!(interactions[0]["tool"], "Bash");
    assert_eq!(interactions[0]["rememberRules"], json!([]));
    let interaction_id = interactions[0]["id"].as_str().unwrap();
    let answer = format!("{run_uri}/interactions/{interaction_id}/answer");
    let allow = json!({"kind": "permission", "decision": "allow", "remember": false});
    for invalid in [
        json!({"kind": "permission", "decision": "quizas", "remember": false}),
        json!({"kind": "permission", "decision": "allow", "remember": false, "extra": 1}),
        json!({"kind": "permission", "decision": "allow", "remember": true}),
        json!({"kind": "question", "dismiss": true}),
    ] {
        app.post(&answer, invalid)
            .await
            .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    app.post(
        &format!("{run_uri}/interactions/{UNKNOWN_ID}/answer"),
        allow.clone(),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "interaction_stale");
    assert_eq!(app.active(run_id).await["pendingInteractions"], 1);
    let preview = app
        .post(
            &format!("/api/v1/data/import/{UNKNOWN_ID}/commit"),
            json!({"confirmed": true}),
        )
        .await;
    preview.assert_error(StatusCode::CONFLICT, "host_busy");

    let answered = app.post(&answer, allow.clone()).await;
    assert_eq!(answered.status, StatusCode::NO_CONTENT);
    assert!(answered.body.is_empty());
    app.post(&answer, allow.clone())
        .await
        .assert_error(StatusCode::CONFLICT, "interaction_stale");
    let settled = app
        .until_active(run_id, |active| {
            active["state"] == "idle" && active["pendingInteractions"] == 0
        })
        .await;
    assert_eq!(settled["runId"], run_id);
    assert_eq!(app.get(&run_uri).await.json()["interactions"], json!([]));

    let stop = format!("{run_uri}/stop");
    for body in [
        json!({"confirmed": false}),
        json!({}),
        json!({"confirmed": true, "x": 1}),
    ] {
        app.post(&stop, body)
            .await
            .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    app.stop(run_id).await;
    assert_gone(&project).await;

    let ended = app.get(&run_uri).await.json();
    let session = ended["run"]["hostSessionId"].as_str().unwrap();
    assert!(Uuid::parse_str(session).is_ok());
    assert_eq!(ended["run"]["state"], "canceled");
    assert!(ended["run"]["endedAt"].is_string());
    assert_eq!(
        ended["run"]["resumeCommand"],
        format!("claude --resume {session}").as_str()
    );
    assert_eq!(ended["interactions"], json!([]));
    let workers = ended["workers"].as_array().unwrap();
    assert_eq!(workers.len(), 1);
    assert_eq!(workers[0]["id"], "root");
    assert_eq!(workers[0]["role"], "orchestrator");
    assert_eq!(workers[0]["state"], "canceled");

    let events = app.events(run_id).await;
    assert_contiguous(&events, 1);
    assert_eq!(ended["cursor"], events.len());
    let states: Vec<&str> = of_type(&events, "run.updated")
        .iter()
        .filter_map(|event| event["data"]["state"].as_str())
        .collect();
    let mut transitions = states.clone();
    transitions.dedup();
    assert_eq!(
        transitions,
        [
            "starting",
            "running",
            "idle",
            "running",
            "awaiting_input",
            "running",
            "idle",
            "stopping",
            "canceled"
        ]
    );
    let opened = of_type(&events, "interaction.opened");
    assert_eq!(opened.len(), 1);
    assert_eq!(
        opened[0]["data"],
        json!({"id": interaction_id, "kind": "permission"})
    );
    let closed = of_type(&events, "interaction.closed");
    assert_eq!(closed.len(), 1);
    assert_eq!(
        closed[0]["data"],
        json!({"id": interaction_id, "outcome": "answered"})
    );
    let texts: Vec<(&str, &str)> = of_type(&events, "transcript.upserted")
        .iter()
        .filter(|event| event["data"]["kind"] == "message")
        .map(|event| {
            let content = &event["data"]["content"];
            (
                content["speaker"].as_str().unwrap(),
                content["text"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(texts.contains(&("user", PROMPT)));
    assert!(texts.contains(&("user", FOLLOW_UP)));
    assert!(texts.contains(&("assistant", "Inicio el trabajo.")));
    assert!(texts.contains(&("assistant", "Sigo con ello.")));
    assert!(events.iter().all(|event| {
        event["type"] != "transcript.upserted" || event["data"]["agentId"] == "root"
    }));
    assert_eq!(
        user_contents(&project),
        [format!("/orquestador {PROMPT}"), FOLLOW_UP.to_owned()]
    );

    let mut paged = Vec::new();
    let mut after = 0;
    loop {
        let page = app
            .get(&format!("{run_uri}/events?after={after}&limit=4"))
            .await
            .json();
        let frames = page["events"].as_array().unwrap();
        assert!(frames.len() <= 4);
        paged.extend(frames.iter().cloned());
        after = page["next"].as_u64().unwrap();
        if page["hasMore"] == false {
            break;
        }
    }
    assert_eq!(paged, events);
    let beyond = app
        .get(&format!("{run_uri}/events?after={}", events.len() + 5))
        .await
        .json();
    assert_eq!(
        beyond,
        json!({"events": [], "next": events.len() + 5, "hasMore": false})
    );
    for query in ["limit=0", "limit=501", "after=-1", "after=x", "limit=x"] {
        app.get(&format!("{run_uri}/events?{query}"))
            .await
            .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    }

    app.post(&stop, json!({"confirmed": true}))
        .await
        .assert_error(StatusCode::CONFLICT, "run_inactive");
    app.post(&messages, message)
        .await
        .assert_error(StatusCode::CONFLICT, "run_inactive");
    app.post(&answer, allow)
        .await
        .assert_error(StatusCode::CONFLICT, "run_inactive");
    assert!(app.active_runs().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_runs_and_projects_are_not_found() {
    let app = App::new().await;
    let run_uri = format!("/api/v1/runs/{UNKNOWN_ID}");
    for uri in [
        run_uri.clone(),
        format!("{run_uri}/events"),
        "/api/v1/runs/no-es-uuid".to_owned(),
    ] {
        app.get(&uri)
            .await
            .assert_error(StatusCode::NOT_FOUND, "not_found");
    }
    for (uri, body) in [
        (
            format!("{run_uri}/messages"),
            json!({"messageId": MESSAGE_ID, "text": "Hola"}),
        ),
        (format!("{run_uri}/stop"), json!({"confirmed": true})),
        (
            format!("{run_uri}/interactions/{UNKNOWN_ID}/answer"),
            json!({"kind": "question", "dismiss": true}),
        ),
        (
            "/api/v1/runs".to_owned(),
            json!({"projectId": UNKNOWN_ID, "prompt": PROMPT, "model": MODEL}),
        ),
    ] {
        app.post(&uri, body)
            .await
            .assert_error(StatusCode::NOT_FOUND, "not_found");
    }
    for body in [
        json!({"projectId": UNKNOWN_ID, "prompt": " ", "model": MODEL}),
        json!({"projectId": UNKNOWN_ID, "model": MODEL}),
        json!({"projectId": UNKNOWN_ID, "prompt": PROMPT}),
        json!({"projectId": UNKNOWN_ID, "prompt": PROMPT, "model": MODEL, "agentId": "task:1"}),
    ] {
        app.post("/api/v1/runs", body)
            .await
            .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_failure_becomes_a_failed_run_and_frees_the_host() {
    let app = App::new().await;
    let outdated = INITIALIZE.replace("2.1.334", "2.1.333");
    let (project_id, project) = app.project("antiguo", &[&outdated, CLOSE]).await;
    let run_id = app.start(&project_id).await;
    app.until_active(&run_id, Value::is_null).await;
    let failed = app.get(&format!("/api/v1/runs/{run_id}")).await.json();
    assert_eq!(failed["run"]["state"], "failed");
    assert!(failed["run"]["endedAt"].is_string());
    assert_eq!(failed["run"]["resumeCommand"], Value::Null);
    assert_contiguous(&app.events(&run_id).await, 1);
    assert_gone(&project).await;
    assert!(user_contents(&project).is_empty());

    fs::remove_dir_all(&project).unwrap();
    app.post(
        "/api/v1/runs",
        json!({"projectId": project_id, "prompt": PROMPT, "model": MODEL}),
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_path");
    assert!(app.active_runs().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_cancels_a_run_that_is_still_starting() {
    let app = App::new().await;
    let (project_id, project) = app.project("lento", &["hang"]).await;
    let run_id = app.start(&project_id).await;
    assert_eq!(app.active(&run_id).await["state"], "starting");
    app.post(
        &format!("/api/v1/runs/{run_id}/messages"),
        json!({"messageId": MESSAGE_ID, "text": "Hola"}),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "run_inactive");
    let deadline = Instant::now() + WAIT;
    while !project.join("pid.txt").exists() {
        assert!(Instant::now() < deadline, "fake Claude did not start");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    app.stop(&run_id).await;
    let canceled = app.get(&format!("/api/v1/runs/{run_id}")).await.json();
    assert_eq!(canceled["run"]["state"], "canceled");
    assert_gone(&project).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_marks_every_interrupted_run_and_expires_their_interactions() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("proyecto");
    let other = dir.path().join("otro");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&other).unwrap();
    let interaction_id = Uuid::new_v4();
    let (run_id, other_run) = {
        let mut store = AppStore::open(&data_root(dir.path())).unwrap();
        let other = store.open_project(other.to_str().unwrap()).unwrap();
        let FramePayload::RunUpdated(other_run) = store.create_run(other.id).unwrap().payload
        else {
            panic!("run frame expected");
        };
        store.transition(other_run.id, RunState::Running).unwrap();
        let project = store.open_project(project.to_str().unwrap()).unwrap();
        let FramePayload::RunUpdated(run) = store.create_run(project.id).unwrap().payload else {
            panic!("run frame expected");
        };
        store.transition(run.id, RunState::AwaitingInput).unwrap();
        store
            .set_session(
                run.id,
                Some("11111111-1111-4111-8111-111111111111"),
                Some("claude --resume 11111111-1111-4111-8111-111111111111"),
            )
            .unwrap();
        let opened = OpenedInteraction::Full(Interaction::Permission(Permission {
            id: interaction_id,
            source_agent_id: None,
            created_at: chrono::Utc::now(),
            tool: "Bash".into(),
            input_summary: "npm test".into(),
            remember_rules: Vec::new(),
        }));
        store
            .append(run.id, FramePayload::InteractionOpened(opened))
            .unwrap();
        (run.id, other_run.id)
    };

    let app = App::open(dir, None)
        .await
        .map_err(|(_, error)| error)
        .unwrap();
    assert!(app.active_runs().await.is_empty());
    let recovered = app.get(&format!("/api/v1/runs/{run_id}")).await.json();
    assert_eq!(recovered["run"]["state"], "interrupted");
    assert!(recovered["run"]["endedAt"].is_string());
    assert_eq!(
        recovered["run"]["resumeCommand"],
        "claude --resume 11111111-1111-4111-8111-111111111111"
    );
    assert_eq!(recovered["interactions"], json!([]));
    let events = app.events(&run_id.to_string()).await;
    assert_contiguous(&events, 1);
    assert_eq!(recovered["cursor"], events.len());
    let reference = InteractionRef {
        id: interaction_id,
        kind: InteractionKind::Permission,
    };
    assert_eq!(
        of_type(&events, "interaction.opened")[0]["data"],
        serde_json::to_value(reference).unwrap()
    );
    assert_eq!(
        of_type(&events, "interaction.closed")[0]["data"],
        json!({"id": interaction_id, "outcome": "expired"})
    );
    assert_eq!(events.last().unwrap()["data"]["state"], "interrupted");
    let other = app.get(&format!("/api/v1/runs/{other_run}")).await.json();
    assert_eq!(other["run"]["state"], "interrupted");
    assert!(other["run"]["endedAt"].is_string());
    for (uri, body) in [
        ("stop", json!({"confirmed": true})),
        ("messages", json!({"messageId": MESSAGE_ID, "text": "Hola"})),
    ] {
        app.post(&format!("/api/v1/runs/{run_id}/{uri}"), body)
            .await
            .assert_error(StatusCode::CONFLICT, "run_inactive");
    }

    let reopened = App::open(app.close(), None)
        .await
        .map_err(|(_, error)| error)
        .unwrap();
    assert_eq!(reopened.events(&run_id.to_string()).await, events);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_canceled_start_request_still_leaves_a_supervised_run() {
    let app = App::new().await;
    let (project_id, project) = app.project("abandonado", &["hang"]).await;
    let request = app.post(
        "/api/v1/runs",
        json!({"projectId": project_id, "prompt": PROMPT, "model": MODEL}),
    );
    tokio::select! {
        biased;
        _ = request => panic!("the start request answered on its first poll"),
        () = std::future::ready(()) => {}
    }
    let active = app.until_listed(|listed| !listed.is_empty()).await;
    let deadline = Instant::now() + WAIT;
    while !project.join("pid.txt").exists() {
        assert!(Instant::now() < deadline, "fake Claude did not start");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    app.stop(active[0]["runId"].as_str().unwrap()).await;
    assert_gone(&project).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn worker_output_written_as_the_host_exits_precedes_the_terminal_state() {
    let app = App::new().await;
    let launch_id = "66666666-6666-4666-8666-666666666666";
    let record = json!({
        "launchId": launch_id,
        "assignmentId": null,
        "taskId": null,
        "provider": "ejemplo",
        "integration": "desconocida",
        "model": "modelo-demo",
        "effort": null,
        "role": "implementation",
        "selectionReason": null,
        "cwd": "{run_dir}",
        "pid": null,
        "metaPath": r"{run_dir}\worker.meta.json",
        "stdoutPath": r"{run_dir}\worker.stdout.log",
        "stderrPath": r"{run_dir}\worker.stderr.log",
        "reportPath": null,
        "sessionId": null,
        "state": "completed",
        "startedAt": "2026-01-02T10:00:00Z",
        "endedAt": "2026-01-02T10:00:01Z",
        "exitCode": 0,
        "report": null,
    });
    let first_turn = r#"expect "type":"user"
emit {"type":"system","subtype":"init","session_id":"{session}","model":"haiku","permissionMode":"bypassPermissions"}"#;
    let record = format!("file workers/{launch_id}.json {record}");
    let script = [
        INITIALIZE,
        first_turn,
        &record,
        "file worker.stdout.log Salida final del trabajador",
        "exit 0",
    ];
    let (project_id, project) = app.project("cierre", &script).await;
    let run_id = app.start(&project_id).await;
    app.until_active(&run_id, Value::is_null).await;
    assert_gone(&project).await;

    let events = app.events(&run_id).await;
    assert_contiguous(&events, 1);
    let last = events.last().unwrap();
    assert_eq!(
        (&last["type"], &last["data"]["state"]),
        (&json!("run.updated"), &json!("completed"))
    );
    let worker = format!("launch:{launch_id}");
    let output = of_type(&events, "transcript.upserted")
        .into_iter()
        .find(|event| event["data"]["agentId"] == worker.as_str())
        .expect("final worker output");
    assert_eq!(
        output["data"]["content"]["text"],
        "Salida final del trabajador"
    );
    assert!(
        of_type(&events, "worker.upserted")
            .iter()
            .any(|event| event["data"]["id"] == worker.as_str()
                && event["data"]["state"] == "completed")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_of_two_projects_are_active_at_once_and_stay_isolated() {
    let app = App::new().await;
    let (first_id, first) = app
        .project("primero", &[INITIALIZE, FIRST_TURN, CLOSE])
        .await;
    let script = [
        INITIALIZE,
        FIRST_TURN,
        SECOND_TURN,
        PERMISSION,
        SECOND_END,
        CLOSE,
    ];
    let (second_id, second) = app.project("segundo", &script).await;
    let first_run = app.start(&first_id).await;
    let started = app
        .post(
            "/api/v1/runs",
            json!({"projectId": second_id, "prompt": PROMPT, "model": "claude-sonnet-5-5"}),
        )
        .await;
    assert_eq!(started.status, StatusCode::CREATED);
    let second_run = started.json()["run"]["id"].as_str().unwrap().to_owned();
    app.until_state(&first_run, "idle").await;
    app.until_state(&second_run, "idle").await;
    let listed: Vec<Value> = app
        .active_runs()
        .await
        .iter()
        .map(|active| json!([active["runId"], active["projectId"]]))
        .collect();
    assert_eq!(
        listed,
        [json!([first_run, first_id]), json!([second_run, second_id])]
    );
    for (project, model) in [(&first, MODEL), (&second, "claude-sonnet-5-5")] {
        let args = fs::read_to_string(project.join("args.txt")).unwrap();
        assert!(args.contains("--permission-mode\nbypassPermissions\n"));
        assert!(args.contains(&format!("\n--model\n{model}\n")));
    }
    app.post(
        "/api/v1/runs",
        json!({"projectId": second_id, "prompt": PROMPT, "model": MODEL}),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "project_busy");

    let accepted = app
        .post(
            &format!("/api/v1/runs/{second_run}/messages"),
            json!({"messageId": MESSAGE_ID, "text": FOLLOW_UP}),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::ACCEPTED);
    let waiting = app
        .until_active(&second_run, |active| active["pendingInteractions"] == 1)
        .await;
    assert_eq!(waiting["state"], "awaiting_input");
    let interactions =
        app.get(&format!("/api/v1/runs/{second_run}")).await.json()["interactions"].take();
    let interaction_id = interactions[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        app.get(&format!("/api/v1/runs/{first_run}")).await.json()["interactions"],
        json!([])
    );
    let allow = json!({"kind": "permission", "decision": "allow", "remember": false});
    app.post(
        &format!("/api/v1/runs/{first_run}/interactions/{interaction_id}/answer"),
        allow.clone(),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "interaction_stale");
    assert_eq!(app.active(&second_run).await["pendingInteractions"], 1);
    assert_eq!(app.active(&first_run).await["state"], "idle");
    let commit = format!("/api/v1/data/import/{UNKNOWN_ID}/commit");
    app.post(&commit, json!({"confirmed": true}))
        .await
        .assert_error(StatusCode::CONFLICT, "host_busy");

    app.stop(&first_run).await;
    assert_gone(&first).await;
    assert_eq!(user_contents(&first), [format!("/orquestador {PROMPT}")]);
    let remaining = app.active_runs().await;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["runId"], second_run.as_str());
    assert_eq!(remaining[0]["pendingInteractions"], 1);
    app.post(
        &format!("/api/v1/runs/{first_run}/messages"),
        json!({"messageId": MESSAGE_ID, "text": FOLLOW_UP}),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "run_inactive");
    app.post(&commit, json!({"confirmed": true}))
        .await
        .assert_error(StatusCode::CONFLICT, "host_busy");

    let answered = app
        .post(
            &format!("/api/v1/runs/{second_run}/interactions/{interaction_id}/answer"),
            allow,
        )
        .await;
    assert_eq!(answered.status, StatusCode::NO_CONTENT);
    app.until_active(&second_run, |active| {
        active["state"] == "idle" && active["pendingInteractions"] == 0
    })
    .await;
    let restarted = app.start(&first_id).await;
    app.until_state(&restarted, "idle").await;
    assert_eq!(app.active_runs().await.len(), 2);
    app.stop(&second_run).await;
    app.stop(&restarted).await;
    assert_gone(&second).await;
    assert_eq!(
        user_contents(&second),
        [format!("/orquestador {PROMPT}"), FOLLOW_UP.to_owned()]
    );
    assert!(app.active_runs().await.is_empty());
    app.post(&commit, json!({"confirmed": true}))
        .await
        .assert_error(StatusCode::CONFLICT, "import_stale");
    let first_state = app.get(&format!("/api/v1/runs/{first_run}")).await.json();
    assert_eq!(first_state["run"]["state"], "canceled");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_outside_the_enabled_claude_models_starts_nothing() {
    let app = App::new().await;
    let (project_id, project) = app.project("modelos", &["hang"]).await;
    for model in [
        "--foo",
        "opus; rm",
        "opus",
        "",
        "claude-fable-5-1",
        "gpt-6.2-sol",
        "CLAUDE-OPUS-5-5",
    ] {
        let rejected = app
            .post(
                "/api/v1/runs",
                json!({"projectId": project_id, "prompt": PROMPT, "model": model}),
            )
            .await;
        rejected.assert_error(StatusCode::BAD_REQUEST, "invalid_model");
        assert_eq!(
            rejected.json()["error"]["message"],
            format!("El modelo «{model}» no está habilitado para el orquestador.")
        );
    }
    let providers = app.data().join("proveedores.json");
    let disabled = fs::read_to_string(&providers).unwrap().replacen(
        "\"habilitado\": true",
        "\"habilitado\": false",
        1,
    );
    fs::write(&providers, disabled).unwrap();
    app.post(
        "/api/v1/runs",
        json!({"projectId": project_id, "prompt": PROMPT, "model": MODEL}),
    )
    .await
    .assert_error(StatusCode::BAD_REQUEST, "invalid_model");

    assert!(app.active_runs().await.is_empty());
    let listed = app
        .get(&format!("/api/v1/projects/{project_id}/runs"))
        .await
        .json();
    assert_eq!(listed["runs"], json!([]));
    assert!(!project.join("pid.txt").exists());
    assert!(!app.data().join("runs").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_that_disables_the_model_never_lets_a_racing_start_through() {
    let app = App::new().await;
    let (project_id, _) = app.project("carrera", &["hang"]).await;
    let providers = app.data().join("proveedores.json");
    let enabled = fs::read_to_string(&providers).unwrap();
    let disabled = enabled.replacen("\"habilitado\": true", "\"habilitado\": false", 1);
    fs::write(&providers, disabled).unwrap();
    let archive = app.get("/api/v1/data/export").await.body;
    for _ in 0..RACE_ROUNDS {
        fs::write(&providers, &enabled).unwrap();
        let preview = app
            .request(Method::POST, "/api/v1/data/import/preview")
            .header(CONTENT_TYPE, "application/zip");
        let staged = app.send(preview, Body::from(archive.clone())).await.json();
        let commit = format!(
            "/api/v1/data/import/{}/commit",
            staged["importId"].as_str().unwrap()
        );
        let (committed, started) = tokio::join!(
            app.post(&commit, json!({"confirmed": true})),
            app.post(
                "/api/v1/runs",
                json!({"projectId": project_id, "prompt": PROMPT, "model": MODEL}),
            ),
        );
        assert!(
            committed.status != StatusCode::NO_CONTENT || started.status != StatusCode::CREATED
        );
        if started.status == StatusCode::CREATED {
            app.stop(started.json()["run"]["id"].as_str().unwrap())
                .await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_published_terminal_state_is_never_listed_as_active() {
    let app = App::new().await;
    let (project_id, _) = app.project("terminal", &["hang"]).await;
    let run_id = app.start(&project_id).await;
    let stopped = app
        .post(
            &format!("/api/v1/runs/{run_id}/stop"),
            json!({"confirmed": true}),
        )
        .await;
    assert_eq!(stopped.status, StatusCode::ACCEPTED);
    let deadline = Instant::now() + WAIT;
    while !app
        .events(&run_id)
        .await
        .iter()
        .any(|event| event["type"] == "run.updated" && event["data"]["state"] == "canceled")
    {
        assert!(Instant::now() < deadline, "the run never ended");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(app.active_runs().await.is_empty());
}

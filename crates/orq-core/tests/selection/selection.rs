use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Number, Value, json};

use orq_core::config::{
    Config, Model, Policy, ValidationRegistry, find_model, same_model, validate_providers,
};
use orq_core::provider::{IntegrationDescriptor, IntegrationKind, ProviderDescriptor};
use orq_core::selection::*;

const OPUS: &str = "claude/claude-opus-5-5";
const SOL: &str = "codex/gpt-6.1-sol";
const LUNA: &str = "codex/gpt-6-luna";
const KIMI: &str = "kimi/kimi-code/k3.1-pro";
const NEON: &str = "antigravity/gemini-4-neon";
const ARGON: &str = "antigravity/gemini-4-argon";
const THIRD_PARTY_OPUS: &str = "antigravity/claude-opus-5-5";

const fn integration(
    id: &'static str,
    kind: IntegrationKind,
    executables: &'static [&'static str],
    quota_source: Option<&'static str>,
) -> IntegrationDescriptor {
    IntegrationDescriptor {
        id,
        kind,
        verified: true,
        executables,
        features: &[],
        quota_source,
        brief_by_file: false,
    }
}

static DESCRIPTORS: [ProviderDescriptor; 1] = [ProviderDescriptor {
    id: "fixture",
    name: "Synthetic fixture",
    color: "#3B6C75",
    icon: "◇",
    integrations: &[
        integration("claude-agent", IntegrationKind::Nativo, &[], None),
        integration(
            "claude-cli",
            IntegrationKind::Cli,
            &["claude"],
            Some("claude-usage"),
        ),
        integration(
            "codex-cli",
            IntegrationKind::Cli,
            &["codex"],
            Some("codex-app-server"),
        ),
        integration(
            "kimi-cli",
            IntegrationKind::Cli,
            &["kimi"],
            Some("kimi-usages"),
        ),
        integration(
            "antigravity-cli",
            IntegrationKind::Cli,
            &["agy"],
            Some("antigravity-usage"),
        ),
        integration("simulado", IntegrationKind::Simulado, &["simulado"], None),
    ],
}];

fn now() -> DateTime<Utc> {
    "2026-11-05T12:00:00Z".parse().unwrap()
}

struct Fixture {
    config: Config,
    policy: Policy,
    history: Vec<HistoricalAssignment>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            config: serde_json::from_str(include_str!("../config/fixture_proveedores.json"))
                .unwrap(),
            policy: serde_json::from_str(include_str!("../config/fixture_politica.json")).unwrap(),
            history: Vec::new(),
        }
    }

    fn select(
        &self,
        task: &Task,
        capacity: &Capacity,
        options: SelectionOptions<'_>,
    ) -> SelectionResult {
        self.select_forced(task, capacity, options, None)
    }

    fn select_forced(
        &self,
        task: &Task,
        capacity: &Capacity,
        options: SelectionOptions<'_>,
        forced: Option<ForcedChoice<'_>>,
    ) -> SelectionResult {
        select_with_override(
            SelectionInput {
                config: &self.config,
                policy: &self.policy,
                task,
                capacity,
                descriptors: &DESCRIPTORS,
                history: &self.history,
                options,
                now: now(),
            },
            forced,
        )
        .unwrap()
    }

    fn model_mut(&mut self, reference: &str) -> &mut Model {
        let (provider, model) = reference.split_once('/').unwrap();
        self.config
            .providers
            .iter_mut()
            .find(|item| item.id == provider)
            .unwrap()
            .models
            .iter_mut()
            .find(|item| item.id == model)
            .unwrap()
    }

    fn seed(&mut self, reference: &str, count: usize, seed: Seed<'_>) {
        let (provider, model) = reference.split_once('/').unwrap();
        let model_config = find_model(&self.config, provider, model).unwrap();
        let date = now() - TimeDelta::days(1);
        for _ in 0..count {
            let id = (self.history.len() + 1) as i64;
            let evaluation = Evaluation {
                id,
                source: seed.source,
                date: date.to_rfc3339(),
                outcome: seed.outcome,
                confidence: seed.confidence,
                quality: Some(seed.quality),
                requirements: Some(seed.quality),
                instructions: Some(seed.instructions),
                passed_tests: None,
                failed_tests: None,
                corrections: None,
                human_interventions: None,
            };
            self.history.push(HistoricalAssignment {
                execution_id: "E-hist".into(),
                task_id: format!("H{id}"),
                provider: provider.into(),
                model: model.into(),
                version: seed
                    .version
                    .or_else(|| model_config.version.as_str())
                    .map(str::to_owned),
                family: model_config.family.as_str().map(str::to_owned),
                state: if seed.cause.is_some() {
                    "fallido"
                } else {
                    "terminado"
                }
                .into(),
                failure_cause: seed.cause.map(str::to_owned),
                categories: vec![seed.category.into()],
                complexity: seed.complexity,
                started_at: Some(date),
                finished_at: Some(date),
                duration_seconds: Number::from_f64(600.0),
                metrics: None,
                evaluations: if seed.cause.is_none() {
                    vec![evaluation]
                } else {
                    vec![]
                },
            });
        }
    }

    fn pending(&self, state: &ModelState, capacity: &Capacity, criticality: &str) -> Vec<String> {
        pending_models(PendingModelsInput {
            config: &self.config,
            policy: &self.policy,
            state,
            capacity,
            descriptors: &DESCRIPTORS,
            criticality,
            provider_filter: None,
            now: now(),
        })
        .unwrap()
        .into_iter()
        .map(|model| model.reference)
        .collect()
    }
}

struct Seed<'a> {
    category: &'a str,
    complexity: i64,
    quality: f64,
    instructions: f64,
    confidence: f64,
    source: EvaluationSource,
    outcome: EvaluationOutcome,
    version: Option<&'a str>,
    cause: Option<&'a str>,
}

impl Default for Seed<'_> {
    fn default() -> Self {
        Self {
            category: "implementacion",
            complexity: 3,
            quality: 0.9,
            instructions: 0.9,
            confidence: 0.9,
            source: EvaluationSource::Objective,
            outcome: EvaluationOutcome::Success,
            version: None,
            cause: None,
        }
    }
}

fn task(category: &str, complexity: i64, criticality: &str) -> Task {
    Task {
        id: Some("T".into()),
        role: "implementacion".into(),
        categories: vec![category.into()],
        complexity: complexity.into(),
        criticality: criticality.into(),
        description: None,
        duration: None,
        verifiable: false,
        reversible: false,
        requires_build: false,
        requires_network: false,
        requires_command_write: false,
        unsandboxed_authorized: false,
    }
}

fn implementation() -> Task {
    task("implementacion", 3, "media")
}

fn orchestrator(reference: &str) -> Option<Orchestrator> {
    let (provider, model) = reference.split_once('/').unwrap();
    Some(Orchestrator {
        provider: Some(provider.into()),
        model: Some(model.into()),
        budgets: Vec::new(),
    })
}

fn capacity(claude: u64, codex: u64) -> Capacity {
    let mut capacity = Capacity {
        orchestrator: orchestrator(OPUS),
        ..Capacity::default()
    };
    observe(&mut capacity, "claude-suscripcion", claude);
    observe(&mut capacity, "codex-suscripcion", codex);
    capacity
}

fn observe(capacity: &mut Capacity, budget: &str, remaining: u64) {
    capacity.budgets.insert(
        budget.into(),
        BudgetObservation {
            remaining_pct: Some(remaining.into()),
            blocked: remaining == 0,
            observed_at: Some(now()),
            ..BudgetObservation::default()
        },
    );
}

fn antigravity(capacity: &mut Capacity, gemini: u64, argon: u64, third_party: u64) {
    for (budget, remaining) in [
        ("antigravity-gemini", gemini),
        ("antigravity-argon", argon),
        ("antigravity-3p", third_party),
    ] {
        observe(capacity, budget, remaining);
    }
}

fn chosen(result: &SelectionResult) -> Option<String> {
    result
        .chosen
        .as_ref()
        .map(|model| format!("{}/{}", model.provider, model.model))
}

fn assert_chosen(result: &SelectionResult, reference: &str) {
    assert_eq!(chosen(result).as_deref(), Some(reference));
}

fn candidate<'a>(result: &'a SelectionResult, reference: &str) -> &'a CandidateSummary {
    result
        .candidates
        .iter()
        .find_map(|candidate| match candidate {
            CandidateOutput::Detailed(candidate) if candidate.reference == reference => {
                Some(candidate)
            }
            _ => None,
        })
        .unwrap()
}

fn assert_excluded(result: &SelectionResult, reference: &str, reason: &str) {
    assert!(
        candidate(result, reference)
            .excluded
            .as_deref()
            .is_some_and(|text| text.contains(reason)),
        "{reference}: {:?}",
        candidate(result, reference).excluded
    );
}

fn failure(reference: &str, cause: &str) -> (FailedModel, Attempt) {
    let (provider, model) = reference.split_once('/').unwrap();
    (
        FailedModel {
            reference: reference.into(),
            cause: cause.into(),
        },
        Attempt {
            provider: provider.into(),
            model: model.into(),
            state: "fallido".into(),
            failure_cause: Some(cause.into()),
            metrics: Value::Null,
        },
    )
}

fn key(reference: &str, version: &str) -> ModelKey {
    let (provider, model) = reference.split_once('/').unwrap();
    (provider.into(), model.into(), version.into())
}

#[test]
fn test_premium_conservador_y_desempate_por_holgura() {
    let fixture = Fixture::new();
    let result = fixture.select(&implementation(), &capacity(81, 50), Default::default());
    assert_chosen(&result, OPUS);
    assert_eq!(result.chosen.unwrap().effort.as_deref(), Some("high"));
    assert!(result.reason.contains("sin evidencia"));
    assert_eq!(result.confidence, Some(Confidence::Low));
    assert_chosen(
        &fixture.select(&implementation(), &capacity(60, 90), Default::default()),
        SOL,
    );
}

#[test]
fn test_no_baja_de_gama_por_comodidad_en_busqueda_sencilla() {
    let mut task = task("investigacion", 1, "baja");
    task.role = "exploracion".into();
    task.verifiable = true;
    task.reversible = true;
    let result = Fixture::new().select(&task, &capacity(80, 80), Default::default());
    assert_eq!(result.chosen.unwrap().tier.as_deref(), Some("premium"));
    assert!(!result.exploration);
}

#[test]
fn test_hipotesis_solo_desempata_y_se_declara() {
    let mut fixture = Fixture::new();
    fixture.model_mut(SOL).hypotheses =
        Some([("implementacion".into(), "favorable".into())].into());
    let result = fixture.select(&implementation(), &capacity(90, 40), Default::default());
    assert_chosen(&result, SOL);
    assert_eq!(result.confidence, Some(Confidence::Low));
}

#[test]
fn test_muestras_insuficientes_no_concluyen() {
    let mut fixture = Fixture::new();
    fixture.seed(
        LUNA,
        2,
        Seed {
            category: "documentacion",
            quality: 1.0,
            ..Seed::default()
        },
    );
    let result = fixture.select(
        &task("documentacion", 2, "media"),
        &capacity(80, 80),
        Default::default(),
    );
    assert_eq!(
        result.chosen.as_ref().unwrap().tier.as_deref(),
        Some("premium")
    );
    assert_excluded(&result, LUNA, "sin evidencia suficiente");
    let evidence_notes = |reference| {
        let result = fixture.select_forced(
            &task("documentacion", 2, "media"),
            &capacity(80, 80),
            Default::default(),
            Some(ForcedChoice {
                reference,
                reason: "prueba",
            }),
        );
        result
            .limitations
            .into_iter()
            .filter(|note| note.starts_with("evidencia ignorada: "))
            .collect::<Vec<_>>()
    };
    let notes = evidence_notes(LUNA);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("sin evidencia suficiente"), "{notes:?}");
    assert_eq!(evidence_notes(SOL), Vec::<String>::new());
}

#[test]
fn test_modelo_pequeno_con_calidad_demostrada() {
    let mut fixture = Fixture::new();
    for (reference, quality) in [(LUNA, 0.95), (OPUS, 0.96)] {
        fixture.seed(
            reference,
            12,
            Seed {
                category: "documentacion",
                complexity: 2,
                quality,
                ..Seed::default()
            },
        );
    }
    let result = fixture.select(
        &task("documentacion", 2, "baja"),
        &capacity(80, 80),
        Default::default(),
    );
    assert_chosen(&result, LUNA);
    assert!(result.reason.contains("calidad demostrada"));
}

#[test]
fn invalid_equivalence_margin_returns_a_controlled_error() {
    let mut fixture = Fixture::new();
    fixture.seed(
        LUNA,
        12,
        Seed {
            category: "documentacion",
            complexity: 2,
            ..Seed::default()
        },
    );
    for margin in [json!(-0.1), json!(f64::NAN), json!(f64::INFINITY)] {
        fixture
            .policy
            .selection
            .equivalence_margin
            .insert("baja".into(), margin);
        let error = select(SelectionInput {
            config: &fixture.config,
            policy: &fixture.policy,
            task: &task("documentacion", 2, "baja"),
            capacity: &capacity(80, 80),
            descriptors: &DESCRIPTORS,
            history: &fixture.history,
            options: Default::default(),
            now: now(),
        })
        .unwrap_err();
        assert_eq!(error, SelectionError::InvalidValue("margen_equivalencia"));
    }
}

#[test]
fn negative_equivalence_margin_preserves_conservative_selection() {
    let mut fixture = Fixture::new();
    fixture
        .policy
        .selection
        .equivalence_margin
        .insert("baja".into(), json!(-0.1));
    let result = fixture.select(
        &task("documentacion", 2, "baja"),
        &capacity(80, 80),
        Default::default(),
    );
    assert_chosen(&result, SOL);
}

#[test]
fn test_rechaza_barato_inferior_aunque_tenga_mucha_cuota() {
    let mut fixture = Fixture::new();
    fixture.seed(
        LUNA,
        15,
        Seed {
            quality: 0.75,
            outcome: EvaluationOutcome::Partial,
            ..Seed::default()
        },
    );
    fixture.seed(
        OPUS,
        15,
        Seed {
            quality: 0.95,
            ..Seed::default()
        },
    );
    assert_chosen(
        &fixture.select(&implementation(), &capacity(40, 99), Default::default()),
        OPUS,
    );
}

#[test]
fn test_critica_exige_fiabilidad_demostrada_y_complejidad() {
    let mut fixture = Fixture::new();
    fixture.seed(
        OPUS,
        15,
        Seed {
            category: "seguridad",
            quality: 0.95,
            complexity: 4,
            ..Seed::default()
        },
    );
    fixture.seed(
        LUNA,
        15,
        Seed {
            category: "seguridad",
            quality: 0.97,
            complexity: 1,
            ..Seed::default()
        },
    );
    let mut task = task("seguridad", 4, "critica");
    task.verifiable = true;
    task.reversible = true;
    let result = fixture.select(
        &task,
        &capacity(80, 80),
        SelectionOptions {
            prior_explorations: Some(&[false; 5]),
            ..Default::default()
        },
    );
    assert_chosen(&result, OPUS);
    assert!(result.reason.contains("calidad demostrada"));
    assert!(!result.exploration);
    assert!(candidate(&result, LUNA).effective_samples < 12.0);
    assert_excluded(&result, LUNA, "gama inferior");
}

#[test]
fn test_diez_triviales_no_equivalen_a_diez_complejas() {
    let mut fixture = Fixture::new();
    for (reference, complexity) in [(LUNA, 1), (SOL, 5)] {
        fixture.seed(
            reference,
            10,
            Seed {
                category: "testing",
                complexity,
                ..Seed::default()
            },
        );
    }
    let evidence = build_evidence(&fixture.history, &fixture.policy);
    let weight = |reference: &str| {
        let (_, model) = reference.split_once('/').unwrap();
        profile(
            evidence
                .samples
                .iter()
                .filter(|sample| sample.assignment.model == model),
            &["testing".into()],
            Some(5.0),
            &fixture.policy.selection,
            now(),
        )
        .unwrap()
        .effective_samples
    };
    assert!(weight(LUNA) * 4.0 < weight(SOL));
}

#[test]
fn test_empate_de_calidad_resuelto_por_eficiencia() {
    let mut fixture = Fixture::new();
    for reference in [OPUS, SOL] {
        fixture.seed(
            reference,
            12,
            Seed {
                category: "refactorizacion",
                quality: 0.92,
                ..Seed::default()
            },
        );
    }
    let result = fixture.select(
        &task("refactorizacion", 3, "media"),
        &capacity(85, 95),
        Default::default(),
    );
    assert_chosen(&result, SOL);
    assert!(result.reason.contains("equivalente"));
}

#[test]
fn test_cambio_de_version_es_referencia_provisional() {
    let mut fixture = Fixture::new();
    fixture.seed(
        OPUS,
        12,
        Seed {
            category: "debugging",
            version: Some("5.4"),
            ..Seed::default()
        },
    );
    let result = fixture.select(
        &task("debugging", 3, "media"),
        &capacity(90, 50),
        Default::default(),
    );
    assert_eq!(candidate(&result, OPUS).effective_samples, 0.0);
    assert_eq!(candidate(&result, OPUS).class, Some(1));
    assert!(result.reason.contains("referencia provisional"));
}

#[test]
fn test_correccion_del_usuario_prevalece() {
    let mut fixture = Fixture::new();
    fixture.seed(
        SOL,
        1,
        Seed {
            source: EvaluationSource::Orchestrator,
            quality: 0.95,
            ..Seed::default()
        },
    );
    let evaluations = &mut fixture.history[0].evaluations;
    let correction = Evaluation {
        id: 2,
        source: EvaluationSource::User,
        date: now().to_rfc3339(),
        outcome: EvaluationOutcome::Failure,
        confidence: 1.0,
        quality: None,
        requirements: None,
        instructions: None,
        ..evaluations[0].clone()
    };
    evaluations.push(correction);
    let score = score(evaluations).unwrap();
    assert_eq!(score.source, EvaluationSource::User);
    assert!(score.contradiction);
    assert!(score.score <= 0.2);
}

#[test]
fn test_contradicciones_pesan_menos() {
    let mut fixture = Fixture::new();
    fixture.seed(SOL, 2, Seed::default());
    let evaluations = &mut fixture.history[0].evaluations;
    evaluations.push(Evaluation {
        id: 3,
        source: EvaluationSource::Review,
        outcome: EvaluationOutcome::Failure,
        ..evaluations[0].clone()
    });
    let evidence = build_evidence(&fixture.history, &fixture.policy);
    assert!(evidence.samples[0].score.contradiction);
    assert!(!evidence.samples[1].score.contradiction);
    let weight = |sample| {
        profile([sample], &[], None, &fixture.policy.selection, now())
            .unwrap()
            .effective_samples
    };
    assert!(weight(&evidence.samples[0]) < weight(&evidence.samples[1]));
}

#[test]
fn test_reintentos_no_cuentan_como_exitos_independientes() {
    let mut fixture = Fixture::new();
    fixture.seed(
        SOL,
        3,
        Seed {
            quality: 1.0,
            instructions: 1.0,
            confidence: 1.0,
            ..Seed::default()
        },
    );
    for row in &mut fixture.history {
        row.task_id = "T".into();
    }
    let evidence = build_evidence(&fixture.history, &fixture.policy);
    assert_eq!(evidence.samples.len(), 1);
    assert_eq!(evidence.samples[0].score.score, 0.8);
}

#[test]
fn test_cuota_compartida_entre_modelos() {
    let result = Fixture::new().select(
        &task("investigacion", 1, "baja"),
        &capacity(14, 70),
        Default::default(),
    );
    for reference in [OPUS, "claude/claude-sonnet-5-5", "claude/claude-haiku-5-5"] {
        assert_excluded(&result, reference, "reserva");
    }
    assert_eq!(result.chosen.unwrap().provider, "codex");
}

#[test]
fn test_reserva_del_orquestador_sigue_a_su_presupuesto() {
    let fixture = Fixture::new();
    let mut capacity = capacity(70, 14);
    let result = fixture.select(&implementation(), &capacity, Default::default());
    assert!(candidate(&result, SOL).excluded.is_none());
    capacity.orchestrator = orchestrator(SOL);
    let result = fixture.select(&implementation(), &capacity, Default::default());
    assert_excluded(&result, SOL, "reserva");
    assert_eq!(result.chosen.unwrap().adapter, "claude-cli");
}

#[test]
fn test_sin_telemetria_no_es_libre_ni_agotada() {
    let fixture = Fixture::new();
    let mut capacity = capacity(80, 80);
    capacity.budgets.clear();
    let result = fixture.select(&implementation(), &capacity, Default::default());
    assert!(result.chosen.is_some());
    assert!(
        result
            .limitations
            .iter()
            .any(|text| text.contains("desconocido"))
    );
    for provider in ["codex", "claude", "kimi", "antigravity"] {
        capacity.in_flight.insert(provider.into(), 1);
    }
    let result = fixture.select(&implementation(), &capacity, Default::default());
    assert_eq!(result.action, "esperar_o_resolver_directamente");
    assert!(result.chosen.is_none());
}

#[test]
fn test_lectura_obsoleta_es_desconocida() {
    let fixture = Fixture::new();
    let mut capacity = capacity(90, 90);
    for observation in capacity.budgets.values_mut() {
        observation.observed_at = Some(now() - TimeDelta::hours(2));
    }
    let result = fixture.select(&implementation(), &capacity, Default::default());
    for row in &result.candidates {
        if let CandidateOutput::Detailed(candidate) = row
            && candidate.excluded.is_none()
        {
            assert_eq!(candidate.quota, Some(QuotaState::Unknown));
        }
    }
}

#[test]
fn test_premium_agotado_deja_critica_pendiente() {
    let fixture = Fixture::new();
    let mut exhausted = capacity(12, 8);
    observe(&mut exhausted, "kimi-suscripcion", 5);
    antigravity(&mut exhausted, 5, 5, 5);
    let task_high = task("integracion-apis", 4, "alta");
    assert!(
        fixture
            .select(&task_high, &exhausted, Default::default())
            .chosen
            .is_none()
    );
    exhausted.budgets.remove("kimi-suscripcion");
    let result = fixture.select(&task_high, &exhausted, Default::default());
    assert_chosen(&result, KIMI);
    assert!(
        result
            .limitations
            .iter()
            .any(|text| text.contains("desconocido"))
    );
    let mut search = task("investigacion", 1, "baja");
    search.role = "exploracion".into();
    assert_chosen(
        &fixture.select(&search, &capacity(12, 62), Default::default()),
        SOL,
    );
}

#[test]
fn test_presion_pierde_contra_normal_entre_equivalentes() {
    let mut fixture = Fixture::new();
    fixture.seed(
        OPUS,
        13,
        Seed {
            quality: 0.90,
            instructions: 0.97,
            ..Seed::default()
        },
    );
    fixture.seed(
        SOL,
        10,
        Seed {
            quality: 0.98,
            instructions: 0.88,
            ..Seed::default()
        },
    );
    let capacity = capacity(30, 56);
    let result = fixture.select(&implementation(), &capacity, Default::default());
    assert!(result.reason.contains("equivalente"));
    assert_chosen(&result, SOL);
    fixture.history.clear();
    assert_chosen(
        &fixture.select(&implementation(), &capacity, Default::default()),
        SOL,
    );
}

#[test]
fn test_capacidades_sandbox_excluyen_en_etapa_1() {
    let fixture = Fixture::new();
    let mut readings = capacity(50, 80);
    observe(&mut readings, "kimi-suscripcion", 50);
    antigravity(&mut readings, 95, 95, 95);
    let integration = Task {
        role: "integracion".into(),
        ..implementation()
    };
    let result = fixture.select(&integration, &readings, Default::default());
    assert_excluded(&result, NEON, "sandbox de comandos");
    assert_chosen(&result, SOL);
    let build = Task {
        requires_build: true,
        ..implementation()
    };
    assert_excluded(
        &fixture.select(&build, &readings, Default::default()),
        NEON,
        "build",
    );
    let cmd = Task {
        complexity: 2.into(),
        requires_command_write: true,
        ..implementation()
    };
    assert_excluded(
        &fixture.select(&cmd, &readings, Default::default()),
        NEON,
        "escritura desde comandos",
    );
    observe(&mut readings, "claude-suscripcion", 60);
    observe(&mut readings, "codex-suscripcion", 95);
    let network = Task {
        role: "exploracion".into(),
        requires_network: true,
        ..task("investigacion", 2, "media")
    };
    let result = fixture.select(&network, &readings, Default::default());
    assert_excluded(&result, SOL, "red");
    assert_excluded(&result, NEON, "red");
    assert_chosen(&result, OPUS);
}

#[test]
fn test_sin_sandbox_autorizado_no_excluye_por_sandbox() {
    let fixture = Fixture::new();
    let mut readings = capacity(50, 80);
    observe(&mut readings, "kimi-suscripcion", 50);
    antigravity(&mut readings, 95, 95, 95);
    let task = Task {
        requires_build: true,
        unsandboxed_authorized: true,
        ..implementation()
    };
    let result = fixture.select(&task, &readings, Default::default());
    let neon = candidate(&result, NEON);
    assert!(neon.excluded.is_none());
    assert_eq!(neon.unsandboxed, Some(true));
    assert!(
        neon.limitations
            .join(" ")
            .contains("--sin-sandbox-autorizado")
    );
}

#[test]
fn test_presupuesto_perfil_breve_y_max_en_vuelo() {
    let fixture = Fixture::new();
    let mut readings = capacity(5, 5);
    observe(&mut readings, "kimi-suscripcion", 5);
    antigravity(&mut readings, 5, 5, 95);
    let long = fixture.select(&implementation(), &readings, Default::default());
    assert!(long.chosen.is_none());
    assert_excluded(&long, THIRD_PARTY_OPUS, "perfil breve");
    let short = Task {
        duration: Some("corta".into()),
        ..task("arquitectura", 5, "alta")
    };
    let review = Task {
        role: "revision".into(),
        ..task("revision", 4, "alta")
    };
    for task in [&short, &review] {
        let result = fixture.select(task, &readings, Default::default());
        assert_chosen(&result, THIRD_PARTY_OPUS);
        assert!(result.reason.contains("perfil breve"));
    }
    readings.merge_in_flight(&fixture.config, [("antigravity", "claude-opus-5-5")]);
    let busy = fixture.select(&review, &readings, Default::default());
    assert!(busy.chosen.is_none());
    assert_excluded(
        &busy,
        THIRD_PARTY_OPUS,
        "concurrencia máxima del presupuesto antigravity-3p",
    );
}

#[test]
fn test_modelos_pendientes_agrupados() {
    let fixture = Fixture::new();
    let mut readings = capacity(80, 80);
    observe(&mut readings, "kimi-suscripcion", 5);
    antigravity(&mut readings, 80, 80, 80);
    let mut state = ModelState::default();
    let pending = fixture.pending(&state, &readings, "media");
    for reference in [OPUS, SOL, NEON] {
        assert!(pending.iter().any(|value| value == reference));
    }
    for reference in [KIMI, LUNA] {
        assert!(!pending.iter().any(|value| value == reference));
    }
    state.authorized.insert(key(OPUS, "5.5"));
    state
        .banned
        .insert(key(SOL, ""), "decisión del usuario".into());
    let pending = fixture.pending(&state, &readings, "baja");
    assert!(!pending.iter().any(|value| value == OPUS || value == SOL));
    assert!(pending.iter().any(|value| value == LUNA));
}

#[test]
fn test_infraestructura_no_penaliza() {
    let mut fixture = Fixture::new();
    fixture.seed(
        SOL,
        4,
        Seed {
            cause: Some("infraestructura"),
            ..Seed::default()
        },
    );
    let result = fixture.select(&implementation(), &capacity(50, 90), Default::default());
    let sol = candidate(&result, SOL);
    assert_eq!((sol.effective_samples, sol.operational_failures), (0.0, 4));
    let (failure, attempt) = failure(SOL, "infraestructura");
    let result = fixture.select(
        &implementation(),
        &capacity(80, 80),
        SelectionOptions {
            failure: Some(&failure),
            attempts: &[attempt],
            ..Default::default()
        },
    );
    assert_eq!(result.action, "reintentar_tras_corregir_entorno");
    assert_chosen(&result, SOL);
}

#[test]
fn test_capacidad_escala_entre_proveedores() {
    let (failure, attempt) = failure(SOL, "capacidad");
    let result = Fixture::new().select(
        &task("arquitectura", 4, "alta"),
        &capacity(60, 90),
        SelectionOptions {
            failure: Some(&failure),
            attempts: &[attempt],
            ..Default::default()
        },
    );
    assert_eq!(result.action, "escalar");
    assert_chosen(&result, OPUS);
}

#[test]
fn test_implementacion_corrige_una_vez_y_luego_escala() {
    let fixture = Fixture::new();
    let (failure, attempt) = failure(OPUS, "implementacion");
    let attempts = [attempt.clone(), attempt];
    for (count, action, reference) in [
        (1, "correccion_mismo_trabajador", OPUS),
        (2, "escalar", SOL),
    ] {
        let result = fixture.select(
            &implementation(),
            &capacity(80, 80),
            SelectionOptions {
                failure: Some(&failure),
                attempts: &attempts[..count],
                ..Default::default()
            },
        );
        assert_eq!(result.action, action);
        assert_chosen(&result, reference);
    }
}

#[test]
fn test_no_reintenta_indefinidamente() {
    let (failure, attempt) = failure(SOL, "infraestructura");
    let result = Fixture::new().select(
        &implementation(),
        &capacity(80, 80),
        SelectionOptions {
            failure: Some(&failure),
            attempts: &[attempt.clone(), attempt.clone(), attempt],
            ..Default::default()
        },
    );
    assert_eq!(result.action, "detener");
    assert!(result.candidates.is_empty());
}

#[test]
fn unknown_failure_cause_lists_known_causes_sorted() {
    let mut fixture = Fixture::new();
    fixture.policy.escalation.causes = serde_json::from_value(json!({"a": {}, "z'z": {}})).unwrap();
    let (failure, _) = failure(SOL, "desconocida");
    let error = select(SelectionInput {
        config: &fixture.config,
        policy: &fixture.policy,
        task: &implementation(),
        capacity: &capacity(80, 80),
        descriptors: &DESCRIPTORS,
        history: &fixture.history,
        options: SelectionOptions {
            failure: Some(&failure),
            ..Default::default()
        },
        now: now(),
    })
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "causa desconocida: desconocida; usa una de 'a', 'z'z'"
    );
}

#[test]
fn test_cuota_rechazada_cambia_de_presupuesto() {
    let (failure, attempt) = failure(SOL, "cuota");
    let result = Fixture::new().select(
        &implementation(),
        &capacity(60, 90),
        SelectionOptions {
            failure: Some(&failure),
            attempts: &[attempt],
            ..Default::default()
        },
    );
    assert_chosen(&result, OPUS);
    assert_eq!(result.action, "cambiar_presupuesto_o_esperar");
}

#[test]
fn test_revision_independiente_y_solo_lectura() {
    let fixture = Fixture::new();
    let review = Task {
        role: "revision".into(),
        ..task("revision", 3, "alta")
    };
    for (author, reference, readings) in
        [(SOL, OPUS, capacity(80, 80)), (OPUS, SOL, capacity(95, 40))]
    {
        let result = fixture.select(
            &review,
            &readings,
            SelectionOptions {
                authors: &[author.into()],
                ..Default::default()
            },
        );
        assert_chosen(&result, reference);
    }
}

#[test]
fn review_excludes_every_route_to_an_author_model() {
    let mut fixture = Fixture::new();
    fixture.model_mut(NEON).family = json!("claude-opus");
    fixture.model_mut(NEON).version = json!("5.5");
    let review = Task {
        role: "revision".into(),
        ..task("revision", 2, "alta")
    };
    let mut readings = capacity(95, 95);
    antigravity(&mut readings, 95, 95, 95);

    let result = fixture.select(
        &review,
        &readings,
        SelectionOptions {
            authors: &[OPUS.into()],
            ..Default::default()
        },
    );

    for reference in [OPUS, THIRD_PARTY_OPUS, NEON] {
        assert_eq!(
            candidate(&result, reference).excluded.as_deref(),
            Some("mismo modelo que un autor de la tarea")
        );
    }
    let selected = chosen(&result).unwrap();
    assert!(!same_model(&fixture.config, OPUS, &selected));
}

#[test]
fn implementation_keeps_author_models_and_excludes_only_the_requested_reference() {
    let fixture = Fixture::new();
    let implementation = task("implementacion", 2, "media");
    let mut readings = capacity(95, 95);
    antigravity(&mut readings, 95, 95, 95);
    let options = SelectionOptions {
        authors: &[OPUS.into()],
        ..Default::default()
    };

    let result = fixture.select(&implementation, &readings, options);
    assert!(candidate(&result, THIRD_PARTY_OPUS).excluded.is_none());

    let result = fixture.select(
        &implementation,
        &readings,
        SelectionOptions {
            excluded: &[THIRD_PARTY_OPUS.into()],
            ..options
        },
    );
    assert!(candidate(&result, OPUS).excluded.is_none());
    assert_excluded(
        &result,
        THIRD_PARTY_OPUS,
        "descartado por el usuario para esta tarea",
    );
}

#[test]
fn model_identity_preserves_slashes_and_requires_both_metadata_fields() {
    let mut fixture = Fixture::new();
    assert!(same_model(
        &fixture.config,
        KIMI,
        "other/kimi-code/k3.1-pro"
    ));
    assert!(!same_model(&fixture.config, KIMI, "other/k3.1-pro"));
    assert!(!same_model(
        &fixture.config,
        KIMI,
        "other/unrelated/k3.1-pro"
    ));

    for reference in [OPUS, NEON] {
        let model = fixture.model_mut(reference);
        model.family = json!("claude-opus");
        model.version = json!("");
    }
    assert!(!same_model(&fixture.config, OPUS, NEON));
    assert!(same_model(&fixture.config, OPUS, THIRD_PARTY_OPUS));
}

#[test]
fn test_exploracion_limitada_al_bajo_riesgo() {
    let fixture = Fixture::new();
    let mut task = Task {
        verifiable: true,
        reversible: true,
        ..task("documentacion", 1, "baja")
    };
    let readings = capacity(80, 80);
    let selection = |task: &Task, prior| {
        fixture.select(
            task,
            &readings,
            SelectionOptions {
                prior_explorations: prior,
                ..Default::default()
            },
        )
    };
    let result = selection(&task, Some(&[false; 5]));
    assert!(result.exploration);
    assert_ne!(result.chosen.unwrap().tier.as_deref(), Some("premium"));
    task.reversible = false;
    assert!(!selection(&task, Some(&[false; 5])).exploration);
    task.reversible = true;
    assert!(!selection(&task, Some(&[true; 5])).exploration);
    assert!(!selection(&task, None).exploration);
    task.criticality = "alta".into();
    assert!(!selection(&task, Some(&[false; 5])).exploration);
}

#[test]
fn exploration_skips_a_confirmation_family_even_when_an_authorization_covers_it() {
    let mut fixture = Fixture::new();
    let task = Task {
        id: Some(json!("T1")),
        verifiable: true,
        reversible: true,
        ..task("documentacion", 1, "baja")
    };
    let readings = capacity(80, 80);
    let prior = [false; 5];
    let explored = fixture.select(
        &task,
        &readings,
        SelectionOptions {
            prior_explorations: Some(&prior),
            ..Default::default()
        },
    );
    assert!(explored.exploration);
    let reference = chosen(&explored).unwrap();
    fixture.model_mut(&reference).family = json!("claude-fable");
    let authorizations = [RegisteredAuthorization {
        id: 1,
        authorization: Authorization {
            family: "claude-fable".into(),
            tasks: None,
            max_launches: None,
        },
        launches: 0,
    }];
    let result = fixture.select(
        &task,
        &readings,
        SelectionOptions {
            prior_explorations: Some(&prior),
            authorizations: &authorizations,
            ..Default::default()
        },
    );
    assert!(
        !(result.exploration && chosen(&result) == Some(reference.clone())),
        "{reference}"
    );
}

#[test]
fn test_kimi_habilitado_y_proveedor_deshabilitado() {
    let mut fixture = Fixture::new();
    let result = fixture.select(&implementation(), &capacity(80, 80), Default::default());
    let kimi = candidate(&result, KIMI);
    assert!(kimi.excluded.is_none());
    assert_eq!(kimi.quota, Some(QuotaState::Unknown));
    assert_ne!(result.chosen.unwrap().provider, "kimi");
    let mut readings = capacity(50, 50);
    observe(&mut readings, "kimi-suscripcion", 95);
    let result = fixture.select(&implementation(), &readings, Default::default());
    assert_chosen(&result, KIMI);
    let chosen = result.chosen.unwrap();
    assert_eq!(
        (chosen.adapter.as_str(), chosen.effort.as_deref()),
        ("kimi-cli", Some("high"))
    );
    for provider in &mut fixture.config.providers {
        if matches!(provider.id.as_str(), "claude" | "kimi") {
            provider.enabled = false;
        }
    }
    let result = fixture.select(&implementation(), &capacity(80, 80), Default::default());
    assert_eq!(result.chosen.unwrap().provider, "codex");
}

#[test]
fn test_prohibido_aunque_se_habilite() {
    let mut fixture = Fixture::new();
    let reference = "kimi/kimi-code/k3";
    let model = fixture.model_mut(reference);
    model.enabled = true;
    model.tier = Some("premium".into());
    fixture.seed(
        reference,
        15,
        Seed {
            quality: 1.0,
            ..Seed::default()
        },
    );
    let mut readings = capacity(20, 20);
    observe(&mut readings, "kimi-suscripcion", 99);
    let result = fixture.select(&implementation(), &readings, Default::default());
    assert_excluded(&result, reference, "prohibido");
    assert_ne!(chosen(&result).as_deref(), Some(reference));
}

#[test]
fn test_revision_prefiere_otro_proveedor_con_cuota_conocida() {
    let fixture = Fixture::new();
    let authors = [OPUS.into(), SOL.into()];
    let review = Task {
        role: "revision".into(),
        ..task("revision", 3, "alta")
    };
    let options = SelectionOptions {
        authors: &authors,
        ..Default::default()
    };
    let mut readings = capacity(80, 80);
    observe(&mut readings, "kimi-suscripcion", 70);
    assert_chosen(&fixture.select(&review, &readings, options), KIMI);
    let result = fixture.select(&review, &capacity(80, 80), options);
    assert_chosen(&result, ARGON);
    assert!(
        result
            .limitations
            .iter()
            .any(|text| text.contains("refrescar"))
    );
    observe(&mut readings, "kimi-suscripcion", 5);
    antigravity(&mut readings, 5, 5, 5);
    let result = fixture.select(&review, &readings, options);
    assert!(result.chosen.is_none());
    assert_excluded(&result, OPUS, "mismo modelo que un autor de la tarea");
    assert_excluded(&result, SOL, "mismo modelo que un autor de la tarea");
}

#[test]
fn test_antigravity_presupuestos_separados_y_orquestador() {
    let fixture = Fixture::new();
    let mut readings = capacity(50, 50);
    observe(&mut readings, "kimi-suscripcion", 50);
    antigravity(&mut readings, 95, 40, 40);
    let result = fixture.select(&implementation(), &readings, Default::default());
    assert_chosen(&result, NEON);
    let chosen = result.chosen.unwrap();
    assert_eq!(
        (chosen.adapter.as_str(), chosen.effort.as_deref()),
        ("antigravity-cli", Some("high"))
    );
    let mut readings = capacity(70, 5);
    readings.orchestrator = orchestrator(NEON);
    observe(&mut readings, "kimi-suscripcion", 5);
    antigravity(&mut readings, 14, 14, 5);
    let result = fixture.select(&implementation(), &readings, Default::default());
    assert_excluded(&result, NEON, "reserva");
    assert!(candidate(&result, ARGON).excluded.is_none());
    assert_chosen(&result, OPUS);
    assert_eq!(result.chosen.unwrap().adapter, "claude-cli");
}

#[test]
fn test_primera_vez_pide_autorizacion_una_sola_vez_y_baneo_excluye_siempre() {
    let mut fixture = Fixture::new();
    let mut readings = capacity(50, 50);
    observe(&mut readings, "kimi-suscripcion", 50);
    antigravity(&mut readings, 95, 40, 40);
    let search = Task {
        role: "exploracion".into(),
        description: Some("inspeccionar modulo X".into()),
        ..task("investigacion", 2, "media")
    };
    let mut state = ModelState::default();
    let result = fixture.select(
        &search,
        &readings,
        SelectionOptions {
            model_state: Some(&state),
            ..Default::default()
        },
    );
    assert_chosen(&result, NEON);
    assert!(result.requires_user_authorization);
    let pending = result.pending_authorization.unwrap();
    assert_eq!(
        pending.options.map(|option| option.id),
        ["autorizar", "banear", "rechazar_esta_vez"]
    );
    assert!(pending.suggested_question.contains("inspeccionar modulo X"));
    assert!(result.explanation.contains("Autorización requerida"));
    let result = fixture.select(
        &search,
        &readings,
        SelectionOptions {
            model_state: Some(&state),
            excluded: &[NEON.into()],
            ..Default::default()
        },
    );
    assert_ne!(chosen(&result).as_deref(), Some(NEON));
    assert_excluded(&result, NEON, "descartado");
    state.authorized.insert(key(NEON, "4"));
    let result = fixture.select(
        &search,
        &readings,
        SelectionOptions {
            model_state: Some(&state),
            ..Default::default()
        },
    );
    assert_chosen(&result, NEON);
    assert!(!result.requires_user_authorization);
    assert!(result.pending_authorization.is_none());
    fixture.seed(
        NEON,
        12,
        Seed {
            category: "investigacion",
            quality: 1.0,
            ..Seed::default()
        },
    );
    state.banned.insert(key(NEON, ""), "no usar nunca".into());
    let result = fixture.select(
        &search,
        &readings,
        SelectionOptions {
            model_state: Some(&state),
            ..Default::default()
        },
    );
    assert_ne!(chosen(&result).as_deref(), Some(NEON));
    assert_excluded(&result, NEON, "baneado por el usuario");
}

#[test]
fn test_nuevo_proveedor_solo_con_configuracion() {
    let mut fixture = Fixture::new();
    fixture.config.budgets.insert(
        "nuevo-plan".into(),
        serde_json::from_value(json!({
            "proveedor": "nuevo", "fuente_cuota": "manual", "medidor": {},
            "reserva_cierre_pct": 10, "umbral_presion_pct": 30
        }))
        .unwrap(),
    );
    fixture.config.providers.push(serde_json::from_value(json!({
        "id": "nuevo", "nombre": "Proveedor simulado", "habilitado": true, "estado_verificacion": "verificado",
        "integraciones": [{"adaptador": "simulado", "tipo": "simulado", "ejecutable": "simulado",
                           "escritura": true, "solo_lectura": "forzada"}],
        "orden_esfuerzos": ["bajo", "alto"], "concurrencia_max": 1,
        "timeouts_s": {"exploracion": 60, "implementacion": 60, "integracion": 60, "revision": 60},
        "modelo_predeterminado": "n1",
        "modelos": [{"id": "n1", "familia": "n", "version": "1", "gama": "premium", "habilitado": true,
                     "esfuerzos": ["bajo", "alto"], "esfuerzo": "maximo", "presupuestos": ["nuevo-plan"]}]
    })).unwrap());
    let registry = ValidationRegistry::new(
        &DESCRIPTORS,
        DESCRIPTORS[0]
            .integrations
            .iter()
            .filter_map(|adapter| adapter.quota_source),
        "medidor no válido",
    );
    assert!(
        validate_providers(&serde_json::to_value(&fixture.config).unwrap(), &registry).is_empty()
    );
    let mut readings = capacity(20, 20);
    observe(&mut readings, "nuevo-plan", 90);
    fixture.seed(
        "nuevo/n1",
        12,
        Seed {
            quality: 0.95,
            ..Seed::default()
        },
    );
    let result = fixture.select(&implementation(), &readings, Default::default());
    assert_chosen(&result, "nuevo/n1");
    assert_eq!(result.chosen.unwrap().effort.as_deref(), Some("alto"));
}

#[test]
fn test_codex_presupuesto_especifico_configurado() {
    let mut fixture = Fixture::new();
    fixture.config.budgets.insert("codex-sol".into(), serde_json::from_value(json!({
        "proveedor": "codex", "fuente_cuota": "codex-app-server", "medidor": {"limit_id": "codex-sol"},
        "reserva_cierre_pct": 10, "umbral_presion_pct": 30
    })).unwrap());
    fixture.model_mut(SOL).budgets.push("codex-sol".into());
    let mut readings = capacity(80, 36);
    observe(&mut readings, "codex-sol", 10);
    for (reference, expected) in [(SOL, QuotaState::Reserve), (LUNA, QuotaState::Normal)] {
        let (provider, model) = reference.split_once('/').unwrap();
        let model = find_model(&fixture.config, provider, model).unwrap();
        let quota =
            assess_quota(&fixture.config, &fixture.policy, model, &readings, now()).unwrap();
        assert_eq!(quota.state, expected);
    }
}

#[test]
fn test_half_even_profile_boundary_and_numeric_shape() {
    let mut fixture = Fixture::new();
    fixture.seed(
        SOL,
        1,
        Seed {
            confidence: 0.125,
            ..Seed::default()
        },
    );
    fixture.history[0].finished_at = Some(now());
    let rows = statistics(&fixture.history, &fixture.policy, None, now()).unwrap();
    assert_eq!(rows[0].profile.effective_samples, 0.12);
    let row = serde_json::to_value(&rows[0]).unwrap();
    assert!(row["duracion_mediana_s"].is_f64());
    assert!(row["tareas"].is_u64());
}

#[test]
fn test_stable_equivalents_and_compact_candidate_order() {
    let fixture = Fixture::new();
    let mut readings = capacity(85, 80);
    observe(&mut readings, "kimi-suscripcion", 80);
    let mut result = fixture.select(&implementation(), &readings, Default::default());
    assert_chosen(&result, OPUS);
    assert!(
        result
            .reason
            .contains(&format!("misma gama que {SOL}, {KIMI}"))
    );
    let expected: Vec<_> = result
        .candidates
        .iter()
        .filter_map(|candidate| match candidate {
            CandidateOutput::Detailed(candidate) if candidate.excluded.is_none() => {
                Some(candidate.reference.clone())
            }
            _ => None,
        })
        .collect();
    result.compact_candidates();
    let json = serde_json::to_value(&result).unwrap();
    let candidates = json["candidatos"].as_array().unwrap();
    let actual: Vec<_> = candidates[..expected.len()]
        .iter()
        .map(|candidate| candidate["ref"].as_str().unwrap())
        .collect();
    assert_eq!(actual, expected);
    assert!(
        candidates[expected.len()..]
            .iter()
            .all(|candidate| candidate.as_object().unwrap().len() == 2)
    );
}

#[test]
fn test_formerly_cyclic_reliability_preferences_follow_the_total_order() {
    let mut fixture = Fixture::new();
    for (reference, instructions) in [(OPUS, 0.84), (SOL, 0.88), (KIMI, 0.92)] {
        fixture.seed(
            reference,
            12,
            Seed {
                quality: 0.95,
                instructions,
                ..Seed::default()
            },
        );
    }
    let mut readings = capacity(95, 80);
    observe(&mut readings, "kimi-suscripcion", 70);
    let result = fixture.select(&implementation(), &readings, Default::default());
    assert_chosen(&result, SOL);
    assert_eq!(
        serde_json::to_string_pretty(&result).unwrap(),
        include_str!("esperado_empates.json").trim_end()
    );
}

fn crowd_codex(fixture: &mut Fixture, count: usize) {
    let template = fixture.model_mut(SOL).clone();
    let codex = fixture
        .config
        .providers
        .iter_mut()
        .find(|provider| provider.id == "codex")
        .unwrap();
    codex.models = (0..count)
        .rev()
        .map(|index| Model {
            id: format!("m-{index:03}"),
            alias: None,
            ..template.clone()
        })
        .collect();
}

#[test]
fn test_tie_break_has_no_limit_on_equivalent_candidates() {
    for count in [64, 200] {
        let mut fixture = Fixture::new();
        crowd_codex(&mut fixture, count);
        let result = fixture.select(&implementation(), &capacity(80, 80), Default::default());
        assert_chosen(&result, "codex/m-000");
        assert_eq!(result.reason.matches("codex/m-").count(), count - 1);
        let alternatives = result.reason.split_once("misma gama que ").unwrap().1;
        assert!(alternatives.starts_with("codex/m-001, codex/m-002, "));
    }
}

#[test]
fn test_tie_break_ignores_the_order_of_the_configuration() {
    let fixture = Fixture::new();
    let mut reversed = Fixture::new();
    reversed.config.providers.reverse();
    for provider in &mut reversed.config.providers {
        provider.models.reverse();
    }
    let mut observed = capacity(80, 80);
    observe(&mut observed, "kimi-suscripcion", 80);
    antigravity(&mut observed, 80, 80, 80);
    for readings in [capacity(80, 80), observed] {
        let expected = fixture.select(&implementation(), &readings, Default::default());
        let actual = reversed.select(&implementation(), &readings, Default::default());
        assert_eq!(chosen(&actual), chosen(&expected));
        assert_eq!(actual.reason, expected.reason);
    }
}

#[test]
fn test_texts_without_task_id_or_orchestrator() {
    let fixture = Fixture::new();
    let task = Task {
        id: None,
        ..implementation()
    };
    let result = fixture.select(&task, &capacity(80, 80), Default::default());
    assert!(
        result
            .explanation
            .starts_with("Tarea sin id (implementacion, "),
        "{}",
        result.explanation
    );
    let mut codex = fixture.config.providers[1].clone();
    for integration in &mut codex.integrations {
        integration.solo_desde = Some("claude".into());
    }
    assert_eq!(
        resolve_integration(&codex, None, None).unwrap_err(),
        "codex: ninguna integración utilizable sin orquestador indicado"
    );
}

#[test]
fn test_statistics_operational_only() {
    let mut fixture = Fixture::new();
    for category in ["implementacion", "revision"] {
        fixture.seed(
            SOL,
            1,
            Seed {
                category,
                cause: Some("infraestructura"),
                ..Seed::default()
            },
        );
    }
    let rows = statistics(&fixture.history, &fixture.policy, Some("revision"), now()).unwrap();
    let rows = serde_json::to_value(rows).unwrap();
    assert_eq!(
        rows,
        json!([{
            "proveedor": "codex", "modelo": "gpt-6.1-sol", "version": null, "categoria": "revision",
            "tareas": 0, "n_eff": 0.0, "media": 0.5, "lcb": 0.025, "fiabilidad": null,
            "duracion_mediana_s": null, "cuota_mediana": {}, "complejidad_media": null,
            "contradicciones": 0, "fuentes": [], "fallos_operativos": 2
        }])
    );
}

#[test]
fn test_exact_selection_json() {
    let mut fixture = Fixture::new();
    fixture.config.providers.truncate(2);
    for provider in &mut fixture.config.providers {
        provider.models.truncate(1);
    }
    let task = Task {
        description: Some("revisar módulo".into()),
        ..implementation()
    };
    let results =
        [80, 5].map(|codex| fixture.select(&task, &capacity(14, codex), Default::default()));
    assert_eq!(
        serde_json::to_string_pretty(&results).unwrap(),
        include_str!("esperado.json").trim_end()
    );
}

#[test]
fn test_statistics_quota_median_wire_order() {
    let mut fixture = Fixture::new();
    fixture.seed(SOL, 3, Seed::default());
    fixture.history[0].metrics = Some(
        serde_json::from_value(json!({
            "cuota": [
                {"presupuesto": "zeta", "observado": true, "delta_pct": 5},
                {"presupuesto": "alfa", "observado": true, "delta_pct": 4.0},
                {"presupuesto": "cero", "observado": true, "delta_pct": 0.0},
                {"presupuesto": "sin-lectura", "observado": true, "delta_pct": "desconocido"}
            ]
        }))
        .unwrap(),
    );
    fixture.history[1].metrics = Some(
        serde_json::from_value(json!({
            "cuota": [
                {"presupuesto": "alfa", "observado": true, "delta_pct": 2},
                {"presupuesto": "cero", "observado": true, "delta_pct": -0.0}
            ]
        }))
        .unwrap(),
    );
    fixture.history[2].metrics = Some(
        serde_json::from_value(json!({
            "cuota": [{"presupuesto": "cero", "observado": true, "delta_pct": 1}]
        }))
        .unwrap(),
    );
    let result = statistics(&fixture.history, &fixture.policy, None, now()).unwrap();
    let quota = &result[0].profile.median_quota;
    assert_eq!(
        serde_json::to_string(quota).unwrap(),
        r#"{"zeta":5,"alfa":3.0,"cero":-0.0}"#
    );
}

#[test]
fn profile_counts_unique_category_matches_with_the_original_denominator() {
    let mut fixture = Fixture::new();
    fixture.seed(
        SOL,
        1,
        Seed {
            confidence: 1.0,
            ..Seed::default()
        },
    );
    let row = &mut fixture.history[0];
    row.categories.push("implementacion".into());
    row.started_at = None;
    row.finished_at = None;
    fixture
        .policy
        .selection
        .source_weights
        .insert("objetiva".into(), json!(1));
    let evidence = build_evidence(&fixture.history, &fixture.policy);
    for (categories, weight) in [
        (vec![], 1.0),
        (vec!["implementacion".into()], 1.0),
        (
            vec![
                "implementacion".into(),
                "implementacion".into(),
                "diseno".into(),
            ],
            0.33,
        ),
    ] {
        let result = profile(
            &evidence.samples,
            &categories,
            None,
            &fixture.policy.selection,
            now(),
        )
        .unwrap();
        assert_eq!((result.task_count, result.effective_samples), (1, weight));
    }
}

#[test]
fn releases_reserve_only_for_the_limiting_window_of_a_provider_budget() {
    let mut fixture = Fixture::new();
    fixture
        .config
        .budgets
        .get_mut("claude-suscripcion")
        .unwrap()
        .reserve_pct = 10.into();
    let readings = |codex_reset: &str| {
        serde_json::from_value::<Capacity>(json!({
            "orquestador": {"proveedor": "claude", "modelo": "claude-opus-5-5"},
            "presupuestos": {
                "claude-suscripcion": {"restante_pct": 14, "hora": now(), "ventanas": [
                    {"restante_pct": 14, "reset": "2026-11-05T13:00:00Z"}
                ]},
                "codex-suscripcion": {"restante_pct": 9.1, "hora": now(), "ventanas": [
                    {"restante_pct": 50, "reset": "2026-11-05T12:15:00Z"},
                    {"restante_pct": 9.1, "reset": codex_reset}
                ]}
            }
        }))
        .unwrap()
    };
    let near = readings("2026-11-05T13:30:00Z");
    let far = readings("2026-11-05T14:00:01Z");
    let past = readings("2026-11-05T11:59:59Z");
    let task = implementation();
    let result = fixture.select(&task, &near, Default::default());
    assert_excluded(&result, SOL, "cuota en reserva");
    fixture.policy.reserve_release_minutes = Some(120.into());
    let result = fixture.select(&task, &near, Default::default());
    assert_chosen(&result, SOL);
    assert_eq!(candidate(&result, SOL).quota, Some(QuotaState::Pressure));
    assert!(
        result
            .limitations
            .contains(&"reserva liberada: reset en 90 min".into())
    );
    assert_excluded(&result, OPUS, "cuota en reserva");
    let mut tied = readings("2026-11-05T13:30:00Z");
    tied.budgets.get_mut("codex-suscripcion").unwrap().windows = json!([{"restante_pct": 9.1, "reset": "2026-11-05T12:30:00Z"},
               {"restante_pct": 9.5, "reset": "2026-11-09T12:00:00Z"}]);
    for capacity in [&far, &past, &tied] {
        let result = fixture.select(&task, capacity, Default::default());
        assert_excluded(&result, SOL, "cuota en reserva");
    }
    fixture.policy.reserve_release_minutes = Some(0.into());
    let result = fixture.select(&task, &readings("2026-11-05T12:00:00Z"), Default::default());
    assert_excluded(&result, SOL, "cuota en reserva");
}

#[test]
fn warns_when_observed_median_meets_the_budget_headroom() {
    let mut fixture = Fixture::new();
    fixture.seed(SOL, 4, Seed::default());
    for (row, (delta, observed)) in
        fixture
            .history
            .iter_mut()
            .zip([(4, true), (8, true), (9, true), (90, false)])
    {
        row.metrics = Some(serde_json::from_value(json!({
            "cuota": [{"presupuesto": "codex-suscripcion", "delta_pct": delta, "observado": observed}]
        })).unwrap());
    }
    let task = implementation();
    let result = fixture.select(&task, &capacity(14, 18), Default::default());
    assert_chosen(&result, SOL);
    assert!(
        result
            .limitations
            .contains(&"consumo típico 8 % ≥ margen 8 % en codex-suscripcion".into())
    );
    let result = fixture.select(&task, &capacity(14, 19), Default::default());
    assert!(
        result
            .limitations
            .iter()
            .all(|note| !note.contains("consumo típico"))
    );
    let result = fixture.select(&task, &capacity(14, 9), Default::default());
    assert!(
        candidate(&result, SOL)
            .limitations
            .iter()
            .all(|note| !note.contains("consumo típico"))
    );
}

#[test]
fn evidence_motive_distinguishes_low_weight_from_low_lower_bound() {
    let mut fixture = Fixture::new();
    let task = implementation();
    let capacity = capacity(14, 80);
    let result = fixture.select(&task, &capacity, Default::default());
    assert_chosen(&result, SOL);
    assert!(
        result
            .reason
            .contains("peso efectivo 0.0 < mínimo 5 para criticidad media; 0 tareas")
    );
    assert!(
        result
            .explanation
            .contains("baja: sin evidencia suficiente (0 tareas evaluadas; peso efectivo 0.0)")
    );

    fixture.seed(
        SOL,
        6,
        Seed {
            quality: 0.76,
            instructions: 0.76,
            ..Seed::default()
        },
    );
    let result = fixture.select(&task, &capacity, Default::default());
    assert_chosen(&result, SOL);
    let profile = candidate(&result, SOL);
    assert!(
        result.reason.contains(&format!(
            "evidencia no concluyente (cota inferior {} < calidad mínima 0.6; peso efectivo {})",
            profile.lower_bound, profile.effective_samples
        )),
        "{}",
        result.reason
    );
}

#[test]
fn exploration_skips_launch_confirmation_families_and_keeps_other_families() {
    const SOL_62: &str = "codex/gpt-6.2-sol";
    const ASTRA_63: &str = "codex/gpt-6.3-astra";
    let mut fixture = Fixture::new();
    fixture.policy.exploration.criticalities = Some(json!(["baja", "media"]));
    let codex = fixture
        .config
        .providers
        .iter_mut()
        .find(|provider| provider.id == "codex")
        .unwrap();
    codex.models[0].id = "gpt-6.2-sol".into();
    codex.models[0].version = json!("6.2");
    codex.models.push(
        serde_json::from_value(json!({
            "id": "gpt-6.3-astra",
            "familia": "gpt-astra",
            "version": "6.3",
            "gama": "premium",
            "habilitado": true,
            "esfuerzos": ["low", "medium", "high", "xhigh", "max", "ultra"],
            "esfuerzo": "high",
            "presupuestos": ["codex-suscripcion"]
        }))
        .unwrap(),
    );
    for provider in &mut fixture.config.providers {
        if provider.id != "codex" {
            provider.enabled = false;
        }
    }
    fixture.seed(
        SOL_62,
        8,
        Seed {
            category: "testing",
            complexity: 3,
            quality: 0.92,
            ..Seed::default()
        },
    );
    let testing_task = Task {
        verifiable: true,
        reversible: true,
        ..task("testing", 3, "media")
    };
    let readings = capacity(80, 80);
    let options = SelectionOptions {
        prior_explorations: Some(&[false; 5]),
        ..Default::default()
    };

    let result = fixture.select(&testing_task, &readings, options);
    assert_chosen(&result, SOL_62);
    assert!(!result.exploration);
    assert!(!result.requires_launch_confirmation);
    let serialized = serde_json::to_value(&result).unwrap();
    assert!(
        serialized
            .get("requiere_confirmacion_lanzamiento")
            .is_none()
    );
    assert!(!result.explanation.contains("Confirmación:"));

    fixture.policy.launch_confirmation_families = Some(Vec::new());
    let explored_without_guard = fixture.select(&testing_task, &readings, options);
    assert_chosen(&explored_without_guard, ASTRA_63);
    assert!(explored_without_guard.exploration);

    fixture.policy.launch_confirmation_families = None;
    fixture
        .config
        .providers
        .iter_mut()
        .find(|provider| provider.id == "antigravity")
        .unwrap()
        .enabled = true;
    let mut readings_with_neon = readings;
    antigravity(&mut readings_with_neon, 80, 10, 10);
    let explored = fixture.select(&testing_task, &readings_with_neon, options);
    assert_chosen(&explored, NEON);
    assert!(explored.exploration);
    assert!(!explored.requires_launch_confirmation);
}

#[test]
fn launch_confirmation_flag_and_explanation_apply_for_forced_and_quality_selections() {
    const SOL_62: &str = "codex/gpt-6.2-sol";
    const ASTRA_63: &str = "codex/gpt-6.3-astra";
    let mut fixture = Fixture::new();
    let codex = fixture
        .config
        .providers
        .iter_mut()
        .find(|provider| provider.id == "codex")
        .unwrap();
    codex.models[0].id = "gpt-6.2-sol".into();
    codex.models[0].version = json!("6.2");
    codex.models.push(
        serde_json::from_value(json!({
            "id": "gpt-6.3-astra",
            "familia": "gpt-astra",
            "version": "6.3",
            "gama": "premium",
            "habilitado": true,
            "esfuerzos": ["low", "medium", "high", "xhigh", "max", "ultra"],
            "esfuerzo": "high",
            "presupuestos": ["codex-suscripcion"]
        }))
        .unwrap(),
    );
    for provider in &mut fixture.config.providers {
        if provider.id != "codex" {
            provider.enabled = false;
        }
    }
    let testing_task = task("testing", 3, "media");
    let readings = capacity(80, 80);
    let expected_line = "Confirmación: codex/gpt-6.3-astra pertenece a la familia gpt-astra, que requiere confirmación del usuario en cada lanzamiento.";

    let mut state = ModelState::default();
    state.authorized.insert(key(ASTRA_63, "6.3"));
    let forced = fixture.select_forced(
        &testing_task,
        &readings,
        SelectionOptions {
            model_state: Some(&state),
            ..Default::default()
        },
        Some(ForcedChoice {
            reference: ASTRA_63,
            reason: "usuario pidió Astra",
        }),
    );
    assert_chosen(&forced, ASTRA_63);
    assert!(!forced.requires_user_authorization);
    assert!(forced.requires_launch_confirmation);
    assert!(forced.explanation.ends_with(&format!("\n{expected_line}")));
    let raw = serde_json::to_string(&forced).unwrap();
    let pending_pos = raw.find("\"autorizacion_pendiente\"").unwrap();
    let confirm_pos = raw
        .find("\"requiere_confirmacion_lanzamiento\":true")
        .unwrap();
    let reason_pos = raw.find("\"motivo\"").unwrap();
    assert!(pending_pos < confirm_pos && confirm_pos < reason_pos);

    fixture.seed(
        SOL_62,
        8,
        Seed {
            category: "testing",
            complexity: 3,
            quality: 0.78,
            ..Seed::default()
        },
    );
    fixture.seed(
        ASTRA_63,
        8,
        Seed {
            category: "testing",
            complexity: 3,
            quality: 0.98,
            ..Seed::default()
        },
    );
    let by_quality = fixture.select(
        &testing_task,
        &readings,
        SelectionOptions {
            model_state: Some(&state),
            ..Default::default()
        },
    );
    assert_chosen(&by_quality, ASTRA_63);
    assert!(!by_quality.exploration);
    assert!(by_quality.requires_launch_confirmation);
    assert!(
        by_quality
            .explanation
            .ends_with(&format!("\n{expected_line}"))
    );
}

#[test]
fn launch_confirmation_precedes_warnings_in_explanation() {
    let mut fixture = Fixture::new();
    fixture.policy.launch_confirmation_families = Some(vec!["gpt-sol".into()]);
    let result = fixture
        .select(&implementation(), &capacity(14, 80), Default::default())
        .with_warnings(vec!["asignación huérfana".into()]);
    assert_chosen(&result, SOL);
    assert!(result.requires_launch_confirmation);
    let confirmation = "Confirmación: codex/gpt-6.1-sol pertenece a la familia gpt-sol, que requiere confirmación del usuario en cada lanzamiento.";
    let warning = "Aviso: asignación huérfana";
    let confirmation_pos = result.explanation.find(confirmation).unwrap();
    let warning_pos = result.explanation.find(warning).unwrap();
    assert!(confirmation_pos < warning_pos, "{}", result.explanation);
    assert!(
        result
            .explanation
            .ends_with(&format!("\n{confirmation}\n{warning}"))
    );
}

#[test]
fn pause_cuts_do_not_enter_evidence_or_penalize_attempts() {
    let mut fixture = Fixture::new();
    let pause_attempt = Attempt {
        provider: "codex".into(),
        model: "gpt-6.1-sol".into(),
        state: "cancelado".into(),
        failure_cause: Some("infraestructura".into()),
        metrics: json!({"aviso": "pausa"}),
    };
    assert!(pause_attempt.is_pause_cut());

    let pause_history: HistoricalAssignment = serde_json::from_value(json!({
        "ejecucion_id": "E-pause",
        "tarea_id": "T1",
        "proveedor": "codex",
        "modelo": "gpt-6.1-sol",
        "version_modelo": "6.1",
        "familia": "gpt-sol",
        "estado": "cancelado",
        "causa_fallo": "infraestructura",
        "categorias": ["implementacion"],
        "complejidad": 3,
        "inicio": "2026-12-10T10:00:00+00:00",
        "fin": "2026-12-10T10:05:00+00:00",
        "duracion_s": 300,
        "metricas": {"aviso": "pausa"},
        "evaluaciones": []
    }))
    .unwrap();
    let pause_without_cause: HistoricalAssignment = serde_json::from_value(json!({
        "ejecucion_id": "E-pause",
        "tarea_id": "T2",
        "proveedor": "codex",
        "modelo": "gpt-6.1-sol",
        "version_modelo": "6.1",
        "familia": "gpt-sol",
        "estado": "cancelado",
        "causa_fallo": null,
        "categorias": ["implementacion"],
        "complejidad": 3,
        "inicio": "2026-12-10T10:00:00+00:00",
        "fin": "2026-12-10T10:05:00+00:00",
        "duracion_s": 300,
        "metricas": {"aviso": "pausa"},
        "evaluaciones": []
    }))
    .unwrap();
    let resumed_success: HistoricalAssignment = serde_json::from_value(json!({
        "ejecucion_id": "E-pause",
        "tarea_id": "T2",
        "proveedor": "codex",
        "modelo": "gpt-6.1-sol",
        "version_modelo": "6.1",
        "familia": "gpt-sol",
        "estado": "terminado",
        "causa_fallo": null,
        "categorias": ["implementacion"],
        "complejidad": 3,
        "inicio": "2026-12-10T11:00:00+00:00",
        "fin": "2026-12-10T11:10:00+00:00",
        "duracion_s": 600,
        "metricas": {},
        "evaluaciones": [{
            "id": 1,
            "fuente": "objetiva",
            "fecha": "2026-12-10T11:10:00+00:00",
            "resultado": "exito",
            "confianza": 1.0,
            "calidad": 1.0,
            "cumplimiento_requisitos": 1.0,
            "cumplimiento_instrucciones": 1.0,
            "pruebas_ok": null,
            "pruebas_fallidas": null,
            "correcciones": 0,
            "intervenciones_humanas": 0
        }]
    }))
    .unwrap();
    fixture
        .history
        .extend([pause_history, pause_without_cause, resumed_success]);
    let evidence = build_evidence(&fixture.history, &fixture.policy);
    assert!(evidence.operational_failures.is_empty());
    assert_eq!(evidence.samples.len(), 1);
    assert_eq!(evidence.samples[0].score.score, 1.0);
}

#[test]
fn non_pause_cancellations_and_arbitrary_metrics_behave_as_before() {
    let fixture = Fixture::new();
    for attempt in [
        Attempt {
            provider: "codex".into(),
            model: "gpt-6.1-sol".into(),
            state: "cancelado".into(),
            failure_cause: Some("infraestructura".into()),
            metrics: Value::Null,
        },
        Attempt {
            provider: "codex".into(),
            model: "gpt-6.1-sol".into(),
            state: "cancelado".into(),
            failure_cause: Some("infraestructura".into()),
            metrics: json!({"aviso": "cuota"}),
        },
        Attempt {
            provider: "codex".into(),
            model: "gpt-6.1-sol".into(),
            state: "cancelado".into(),
            failure_cause: Some("infraestructura".into()),
            metrics: json!({"aviso": 123}),
        },
        Attempt {
            provider: "claude".into(),
            model: "claude-opus-5-5".into(),
            state: "fallido".into(),
            failure_cause: Some("implementacion".into()),
            metrics: json!({"aviso": "pausa"}),
        },
    ] {
        assert!(!attempt.is_pause_cut());
    }

    let rows: Vec<HistoricalAssignment> = serde_json::from_value(json!([
        {
            "ejecucion_id": "E1",
            "tarea_id": "T1",
            "proveedor": "codex",
            "modelo": "gpt-6.1-sol",
            "version_modelo": "6.1",
            "familia": "gpt-sol",
            "estado": "cancelado",
            "causa_fallo": "infraestructura",
            "categorias": ["implementacion"],
            "complejidad": 3,
            "inicio": "2026-12-10T10:00:00+00:00",
            "fin": "2026-12-10T10:01:00+00:00",
            "duracion_s": 60,
            "metricas": {"aviso": 42},
            "evaluaciones": []
        },
        {
            "ejecucion_id": "E1",
            "tarea_id": "T2",
            "proveedor": "codex",
            "modelo": "gpt-6.1-sol",
            "version_modelo": "6.1",
            "familia": "gpt-sol",
            "estado": "fallido",
            "causa_fallo": "infraestructura",
            "categorias": ["implementacion"],
            "complejidad": 3,
            "inicio": "2026-12-10T10:02:00+00:00",
            "fin": "2026-12-10T10:03:00+00:00",
            "duracion_s": 60,
            "metricas": {"aviso": "pausa"},
            "evaluaciones": []
        },
        {
            "ejecucion_id": "E1",
            "tarea_id": "T3",
            "proveedor": "codex",
            "modelo": "gpt-6.1-sol",
            "version_modelo": "6.1",
            "familia": "gpt-sol",
            "estado": "cancelado",
            "causa_fallo": null,
            "categorias": ["implementacion"],
            "complejidad": 3,
            "inicio": "2026-12-10T10:04:00+00:00",
            "fin": "2026-12-10T10:05:00+00:00",
            "duracion_s": 60,
            "metricas": {"aviso": "otro"},
            "evaluaciones": []
        },
        {
            "ejecucion_id": "E1",
            "tarea_id": "T3",
            "proveedor": "codex",
            "modelo": "gpt-6.1-sol",
            "version_modelo": "6.1",
            "familia": "gpt-sol",
            "estado": "terminado",
            "causa_fallo": null,
            "categorias": ["implementacion"],
            "complejidad": 3,
            "inicio": "2026-12-10T10:06:00+00:00",
            "fin": "2026-12-10T10:10:00+00:00",
            "duracion_s": 240,
            "metricas": null,
            "evaluaciones": [{
                "id": 2,
                "fuente": "objetiva",
                "fecha": "2026-12-10T10:10:00+00:00",
                "resultado": "exito",
                "confianza": 1.0,
                "calidad": 1.0,
                "cumplimiento_requisitos": 1.0,
                "cumplimiento_instrucciones": 1.0,
                "pruebas_ok": null,
                "pruebas_fallidas": null,
                "correcciones": 0,
                "intervenciones_humanas": 0
            }]
        }
    ]))
    .unwrap();
    let evidence = build_evidence(&rows, &fixture.policy);
    assert_eq!(
        evidence.operational_failures[&("codex", "gpt-6.1-sol")].count,
        2
    );
    assert_eq!(evidence.samples.len(), 1);
    assert!((evidence.samples[0].score.score - 0.9).abs() < 1e-9);
}

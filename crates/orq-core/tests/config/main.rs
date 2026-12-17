use orq_core::config::{
    Config, Policy, Prohibition, ValidationRegistry, detect_new_versions, find_model,
    find_provider, load, load_values, parse_document, prohibition, resolve_effort,
    validate_configuration, validate_policy, validate_provider_toggle, validate_providers,
};
use orq_core::provider::{IntegrationDescriptor, IntegrationKind, ProviderDescriptor};
use serde_json::{Value, json};

const PROVIDERS: &str = include_str!("fixture_proveedores.json");
const POLICY: &str = include_str!("fixture_politica.json");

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

const fn provider(
    id: &'static str,
    integrations: &'static [IntegrationDescriptor],
) -> ProviderDescriptor {
    ProviderDescriptor {
        id,
        name: id,
        color: "#3B6C75",
        icon: "◇",
        integrations,
    }
}

static DESCRIPTORS: [ProviderDescriptor; 5] = [
    provider(
        "claude",
        &[
            integration("claude-agent", IntegrationKind::Nativo, &[], None),
            integration(
                "claude-cli",
                IntegrationKind::Cli,
                &["claude"],
                Some("claude-usage"),
            ),
        ],
    ),
    provider(
        "codex",
        &[integration(
            "codex-cli",
            IntegrationKind::Cli,
            &["codex"],
            Some("codex-app-server"),
        )],
    ),
    provider(
        "kimi",
        &[integration(
            "kimi-cli",
            IntegrationKind::Cli,
            &["kimi"],
            Some("kimi-usages"),
        )],
    ),
    provider(
        "antigravity",
        &[integration(
            "antigravity-cli",
            IntegrationKind::Cli,
            &["agy"],
            Some("antigravity-usage"),
        )],
    ),
    provider(
        "simulado",
        &[integration(
            "simulado",
            IntegrationKind::Simulado,
            &["simulado"],
            None,
        )],
    ),
];

const METER_DIAGNOSTIC: &str = "objeto con 'scope' (Claude) o 'limit_id' (Codex/Kimi/Antigravity), o vacío para lectura manual";

fn registry() -> ValidationRegistry<'static> {
    ValidationRegistry::new(
        &DESCRIPTORS,
        DESCRIPTORS
            .iter()
            .flat_map(|provider| provider.integrations)
            .filter_map(|adapter| adapter.quota_source),
        METER_DIAGNOSTIC,
    )
}

fn raw() -> (Value, Value) {
    (
        serde_json::from_str(PROVIDERS).unwrap(),
        serde_json::from_str(POLICY).unwrap(),
    )
}

fn config() -> (Config, Policy) {
    load(PROVIDERS, POLICY, &registry()).unwrap()
}

fn entry<'a>(items: &'a mut Value, id: &str) -> &'a mut Value {
    items
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["id"] == id)
        .unwrap()
}

#[test]
fn test_fixture_valida() {
    let (providers, policy) = raw();
    assert!(validate_configuration(&providers, &policy, &registry()).is_empty());
    let (typed_providers, typed_policy) = config();
    assert_eq!(serde_json::to_value(typed_providers).unwrap(), providers);
    assert_eq!(serde_json::to_value(typed_policy).unwrap(), policy);
}

#[test]
fn test_ejecutable_arbitrario_rechazado() {
    let (mut providers, _) = raw();
    providers["proveedores"][1]["integraciones"][0]["ejecutable"] = json!("powershell");
    assert_eq!(
        validate_providers(&providers, &registry()),
        [
            "proveedores[codex].integraciones[0].ejecutable: 'powershell' no permitido para codex-cli; admitidos: 'codex'"
        ]
    );
}

#[test]
fn test_adaptador_desconocido() {
    let (mut providers, _) = raw();
    providers["proveedores"][1]["integraciones"][0]["adaptador"] = json!("curl");
    assert_eq!(
        validate_providers(&providers, &registry()),
        [
            "proveedores[codex].integraciones[0].adaptador: 'curl' no registrado; disponibles: 'antigravity-cli', 'claude-agent', 'claude-cli', 'codex-cli', 'kimi-cli', 'simulado'"
        ]
    );
}

#[test]
fn test_credenciales_prohibidas() {
    let (mut providers, _) = raw();
    providers["proveedores"][0]["api_key"] = json!("x");
    assert_eq!(
        validate_providers(&providers, &registry()),
        ["proveedores[claude].api_key: no almacenes credenciales en la configuración"]
    );
}

#[test]
fn test_no_habilita_proveedor_sin_verificar() {
    let (mut providers, _) = raw();
    entry(&mut providers["proveedores"], "kimi")["estado_verificacion"] = json!("parcial");
    let expected =
        "proveedores[kimi]: no se puede habilitar un proveedor con estado_verificacion 'parcial'";
    assert_eq!(validate_providers(&providers, &registry()), [expected]);
    assert_eq!(
        validate_provider_toggle("kimi", "parcial", true),
        Err(expected.into())
    );
    assert_eq!(validate_provider_toggle("kimi", "parcial", false), Ok(()));
    assert_eq!(validate_provider_toggle("kimi", "verificado", true), Ok(()));
}

#[test]
fn test_modelos_prohibidos_por_el_usuario() {
    let (_, policy) = config();
    assert_eq!(prohibition(&policy, "kimi", "kimi-code/k3.1-pro"), None);
    for model in [
        "kimi-code/k3",
        "kimi-code/k3-256k",
        "kimi-code/k3.1-pro-highspeed",
        "kimi-code/kimi-for-coding",
        "kimi-code/kimi-for-coding-highspeed",
    ] {
        assert!(prohibition(&policy, "kimi", model).is_some(), "{model}");
    }
    assert!(prohibition(&policy, "codex", "gpt-7-HighSpeed").is_some());
    for model in ["gemini-4-neon", "gemini-3.8-flash"] {
        assert_eq!(prohibition(&policy, "antigravity", model), None);
    }
    for model in [
        "gemini-3.7-flash",
        "gemini-3.6-flash",
        "gemini-3.1-pro",
        "claude-opus-4-6",
        "gemini-4-neon-highspeed",
    ] {
        assert!(
            prohibition(&policy, "antigravity", model).is_some(),
            "{model}"
        );
    }
    let (mut providers, policy) = raw();
    let kimi = entry(&mut providers["proveedores"], "kimi");
    let old_model = entry(&mut kimi["modelos"], "kimi-code/k3");
    old_model["gama"] = json!("premium");
    old_model["habilitado"] = json!(true);
    assert_eq!(
        load_values(providers, policy, &registry())
            .unwrap_err()
            .to_string(),
        "Configuración no válida:\n  - proveedores[kimi].modelos[kimi-code/k3]: habilitado pero prohibido (decisión del usuario: versión antigua de Kimi)"
    );
}

#[test]
fn test_esfuerzo_no_admitido() {
    let (mut providers, _) = raw();
    let codex = entry(&mut providers["proveedores"], "codex");
    entry(&mut codex["modelos"], "gpt-6-luna")["esfuerzo"] = json!("ultra");
    assert_eq!(
        validate_providers(&providers, &registry()),
        [
            "proveedores[codex].modelos[gpt-6-luna].esfuerzo: 'ultra' no está en esfuerzos admitidos; usa uno de 'low', 'medium', 'high', 'xhigh', 'max' o 'maximo'"
        ]
    );
}

#[test]
fn unlisted_model_effort_names_the_effort_and_both_fixes() {
    let (mut providers, _) = raw();
    let codex = entry(&mut providers["proveedores"], "codex");
    let model = entry(&mut codex["modelos"], "gpt-6-luna");
    model["esfuerzos"]
        .as_array_mut()
        .unwrap()
        .push(json!("persistent"));
    model["esfuerzo"] = Value::Null;

    assert_eq!(
        validate_providers(&providers, &registry()),
        [
            "proveedores[codex].modelos[gpt-6-luna].esfuerzos: faltan en orden_esfuerzos los esfuerzos 'persistent'. Quita esos valores de esfuerzos o añádelos a orden_esfuerzos"
        ]
    );
}

#[test]
fn test_presupuesto_inexistente_o_ajeno() {
    let (mut providers, _) = raw();
    let claude = entry(&mut providers["proveedores"], "claude");
    entry(&mut claude["modelos"], "claude-opus-5-5")["presupuestos"] = json!(["codex-suscripcion"]);
    assert_eq!(
        validate_providers(&providers, &registry()),
        [
            "proveedores[claude].modelos[claude-opus-5-5].presupuestos: 'codex-suscripcion' pertenece a otro proveedor"
        ]
    );
}

#[test]
fn test_errata_en_clave() {
    let (mut providers, _) = raw();
    entry(&mut providers["proveedores"], "claude")["concurencia_max"] = json!(2);
    assert_eq!(
        validate_providers(&providers, &registry()),
        [
            "proveedores[claude].concurencia_max: clave desconocida (¿errata?); las notas libres empiezan por '_'"
        ]
    );
}

#[test]
fn test_exploracion_nunca_en_criticas() {
    let (_, mut policy) = raw();
    policy["exploracion"]["criticidades"] = json!(["critica"]);
    assert_eq!(
        validate_policy(&policy),
        ["exploracion.criticidades: nunca uses tareas alta/critica como experimento"]
    );
}

#[test]
fn test_esfuerzo_maximo_y_explicito_sin_nombres_en_el_codigo() {
    let (config, _) = config();
    for (provider, id, expected) in [
        ("claude", "claude-opus-5-5", Some("high")),
        ("codex", "gpt-6.1-sol", Some("high")),
        ("codex", "gpt-6-luna", Some("max")),
        ("claude", "claude-haiku-5-5", Some("max")),
        ("antigravity", "gemini-4-neon", Some("high")),
        ("antigravity", "gemini-4-hydrogen", Some("xhigh")),
        ("antigravity", "gemini-3.8-flash", Some("high")),
        ("antigravity", "gemini-pro-orchestrator-neon", None),
    ] {
        assert_eq!(
            resolve_effort(
                find_provider(&config, provider).unwrap(),
                find_model(&config, provider, id).unwrap(),
                None
            )
            .0,
            expected
        );
    }
}

#[test]
fn test_integracion_sin_esfuerzo_por_invocacion_no_finge() {
    let (config, _) = config();
    let provider = find_provider(&config, "kimi").unwrap();
    let mut integration = provider.integrations[0].clone();
    integration.esfuerzo_por_invocacion = Some(false);
    let mut model = find_model(&config, "kimi", "kimi-code/k3.1-pro")
        .unwrap()
        .clone();
    model.effort = Some("maximo".into());
    let (effort, limitation) = resolve_effort(provider, &model, Some(&integration));
    assert_eq!(effort, None);
    assert!(limitation.unwrap().contains("no fija esfuerzo"));
    model.default_effort = resolve_effort(provider, &model, None)
        .0
        .map(|effort| json!(effort));
    assert_eq!(
        resolve_effort(provider, &model, Some(&integration))
            .1
            .as_deref(),
        Some("esfuerzo garantizado solo por el valor predeterminado del modelo")
    );
}

#[test]
fn test_validacion_perfil_breve_y_capacidades_sandbox() {
    let (mut providers, _) = raw();
    providers["presupuestos"]["antigravity-3p"]["perfil"] = json!("invalido");
    assert_eq!(
        validate_providers(&providers, &registry()),
        ["presupuestos.antigravity-3p.perfil: debe ser uno de 'normal', 'breve'"]
    );
    providers["presupuestos"]["antigravity-3p"]["perfil"] = json!("breve");
    providers["presupuestos"]["antigravity-3p"]["max_en_vuelo"] = json!(0);
    assert_eq!(
        validate_providers(&providers, &registry()),
        ["presupuestos.antigravity-3p.max_en_vuelo: entero entre 1 y 8"]
    );
    providers["presupuestos"]["antigravity-3p"]["max_en_vuelo"] = json!(1);
    entry(&mut providers["proveedores"], "antigravity")["integraciones"][0]["escritura_comandos"] =
        json!("no");
    assert_eq!(
        validate_providers(&providers, &registry()),
        ["proveedores[antigravity].integraciones[0].escritura_comandos: tipo no válido (cadena)"]
    );
    entry(&mut providers["proveedores"], "antigravity")["integraciones"][0]["escritura_comandos"] =
        json!(false);
    entry(&mut providers["proveedores"], "codex")["integraciones"][0]["red"] = json!("no");
    assert_eq!(
        validate_providers(&providers, &registry()),
        ["proveedores[codex].integraciones[0].red: tipo no válido (cadena)"]
    );
}

#[test]
fn test_detectar_versiones_nuevas_en_catalogo() {
    let (config, policy) = config();
    let codex = find_provider(&config, "codex").unwrap();
    let catalog = [
        "gpt-6.1-sol",
        "gpt-6.2-sol",
        "gpt-6.0-sol",
        "gpt-6.3-sol-highspeed",
        "gpt-6-luna",
    ];
    let notices = detect_new_versions(codex, catalog, &policy);
    assert_eq!(
        serde_json::to_value(&notices).unwrap(),
        json!([{
            "familia": "gpt-sol", "actual": "gpt-6.1-sol", "version_actual": "6.1",
            "nueva": "gpt-6.2-sol", "version_nueva": "6.2",
            "aviso": "codex: el catálogo ofrece gpt-6.2-sol (v6.2), más nueva que gpt-6.1-sol (v6.1) en la familia gpt-sol",
            "sugerencia": "Añade gpt-6.2-sol en proveedores.json (y deshabilita gpt-6.1-sol), ejecuta `orq validar` y banea la anterior: `orq modelo banear --proveedor codex --modelo gpt-6.1-sol --motivo \"versión antigua: sustituida por gpt-6.2-sol\"`"
        }])
    );
    let claude = find_provider(&config, "claude").unwrap();
    let notices = detect_new_versions(claude, ["claude-opus-5-6", "claude-opus-5-5"], &policy);
    assert_eq!(
        notices
            .iter()
            .map(|notice| (notice.current.as_str(), notice.new.as_str()))
            .collect::<Vec<_>>(),
        [("claude-opus-5-5", "claude-opus-5-6")]
    );
}

#[test]
fn configuration_preserves_optional_notes_nulls_and_unvalidated_policy_values() {
    let (mut providers, mut policy) = raw();
    providers["_root"] = json!({"future": [true, 0, "ä"]});
    providers["presupuestos"]["claude-suscripcion"]["nombre"] = Value::Null;
    providers["presupuestos"]["claude-suscripcion"]["_budget"] = json!(["note"]);
    let provider = &mut providers["proveedores"][0];
    provider["verificacion"] = Value::Null;
    provider["_provider"] = json!(false);
    provider["integraciones"][0]["_integration"] = Value::Null;
    provider["modelos"][0]["_model"] = json!(42);
    provider["modelos"][0]["alias"] = Value::Null;
    provider["modelos"][0]["esfuerzo_predeterminado"] = Value::Null;
    policy["seleccion"]["semivida_dias"] = Value::Null;
    policy["seleccion"]["min_muestras"]["baja"] = json!("unchecked");
    policy["escalado"]["max_reintentos_mismo_modelo"] = Value::Null;
    policy["escalado"]["_escalation"] = json!({"whatever": null});
    let (loaded, typed_policy) =
        load_values(providers.clone(), policy.clone(), &registry()).unwrap();
    assert_eq!(serde_json::to_value(loaded).unwrap(), providers);
    assert_eq!(serde_json::to_value(typed_policy).unwrap(), policy);
}

#[test]
fn validation_aggregates_verbatim_errors_in_field_order() {
    let (mut providers, mut policy) = raw();
    providers["oops"] = Value::Null;
    providers["_password"] = json!("x");
    providers
        .as_object_mut()
        .unwrap()
        .shift_remove("version_esquema");
    providers["presupuestos"]["claude-suscripcion"]["fuente_cuota"] = json!("unknown");
    providers["presupuestos"]["claude-suscripcion"]["medidor"] = json!({"bad": null});
    providers["presupuestos"]["claude-suscripcion"]["reserva_cierre_pct"] = json!(true);
    providers["presupuestos"]["claude-suscripcion"]["umbral_presion_pct"] = json!(0);
    providers["presupuestos"]["codex-suscripcion"]["umbral_presion_pct"] = json!(0);
    policy["seleccion"]["peso_fuente"]["trabajador"] = json!(0.5);
    assert_eq!(
        validate_configuration(&providers, &policy, &registry()),
        [
            "proveedores.json.oops: clave desconocida (¿errata?); las notas libres empiezan por '_'",
            "proveedores.json._password: no almacenes credenciales en la configuración",
            "proveedores.json: falta 'version_esquema'",
            "version_esquema: se esperaba 1",
            "presupuestos.claude-suscripcion.fuente_cuota: debe ser uno de 'claude-usage', 'codex-app-server', 'kimi-usages', 'antigravity-usage', 'manual'",
            "presupuestos.claude-suscripcion.medidor: objeto con 'scope' (Claude) o 'limit_id' (Codex/Kimi/Antigravity), o vacío para lectura manual",
            "presupuestos.claude-suscripcion.reserva_cierre_pct: tipo no válido (booleano)",
            "presupuestos.codex-suscripcion: umbral_presion_pct debe ser mayor que reserva_cierre_pct",
            "seleccion.peso_fuente: debe definir usuario, objetiva, revision y orquestador",
        ]
    );
}

#[test]
fn registry_can_validate_a_new_provider_and_quota_source() {
    static EXAMPLE: ProviderDescriptor = provider(
        "example",
        &[integration(
            "example-cli",
            IntegrationKind::Cli,
            &["example"],
            Some("example-usage"),
        )],
    );
    let (mut providers, _) = raw();
    let mut example = providers["proveedores"][1].clone();
    example["id"] = json!("example");
    example["integraciones"][0]["adaptador"] = json!("example-cli");
    example["integraciones"][0]["ejecutable"] = json!("example");
    for model in example["modelos"].as_array_mut().unwrap() {
        model["presupuestos"] = json!(["example-test"]);
    }
    providers["proveedores"] = json!([example]);
    let mut budget = providers["presupuestos"]["codex-suscripcion"].clone();
    budget["proveedor"] = json!("example");
    budget["fuente_cuota"] = json!("example-usage");
    providers["presupuestos"] = json!({"example-test": budget});
    let registry = ValidationRegistry::new([&EXAMPLE], ["example-usage"], METER_DIAGNOSTIC);
    assert!(validate_providers(&providers, &registry).is_empty());
}

#[test]
fn model_lookup_prefers_the_first_alias_and_reports_unknown_ids_plainly() {
    let (mut config, _) = config();
    config.providers[0].models[1].alias = Some(json!("opus"));
    assert_eq!(
        find_model(&config, "claude", "opus").unwrap().id,
        "claude-opus-5-5"
    );
    assert_eq!(
        find_model(&config, "claude", "missing")
            .unwrap_err()
            .to_string(),
        "modelo desconocido en claude: missing"
    );
    assert_eq!(
        find_provider(&config, "missing").unwrap_err().to_string(),
        "proveedor desconocido: missing"
    );
}

#[test]
fn prohibition_uses_glob_classes_crosses_slashes_and_takes_the_first_match() {
    let (_, mut policy) = config();
    policy.prohibited_models = Some(vec![
        Prohibition {
            pattern: "P/**[Á]2z".into(),
            reason: String::new(),
        },
        Prohibition {
            pattern: "P/**[!0-9][1-3]?".into(),
            reason: "first".into(),
        },
        Prohibition {
            pattern: "p/*".into(),
            reason: "fallback".into(),
        },
        Prohibition {
            pattern: "q/literal[".into(),
            reason: "literal".into(),
        },
        Prohibition {
            pattern: "r/[z-a]".into(),
            reason: "empty range".into(),
        },
        Prohibition {
            pattern: "r/[!z-a]".into(),
            reason: "negated empty range".into(),
        },
    ]);
    assert_eq!(prohibition(&policy, "p", "Nested/X2Z"), Some("first"));
    assert_eq!(prohibition(&policy, "P", "nested/42z"), Some("fallback"));
    assert_eq!(prohibition(&policy, "q", "literal["), Some("literal"));
    assert_eq!(prohibition(&policy, "r", "x"), Some("negated empty range"));
    assert_eq!(prohibition(&policy, "p", "Nested/Á2Z"), None);
}

#[test]
fn version_detection_matches_a_digit_bounded_token_and_compares_components() {
    let (config, policy) = config();
    let mut provider = find_provider(&config, "codex").unwrap().clone();
    provider.models.truncate(1);
    provider.models[0].id = "demo-16.1.1-end".into();
    provider.models[0].version = json!("1.1");
    let notices = detect_new_versions(
        &provider,
        [
            "demo-16.1.1.0-end",
            "demo-16.1.9-end",
            "demo-16.1.10-end",
            "demo-16.1.010-end",
            "demo-16.١.١١-end",
            "demo-17.5.0-end",
        ],
        &policy,
    );
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].new, "demo-16.١.١١-end");
    assert_eq!(notices[0].new_version, "١.١١");
}

#[test]
fn malformed_json_reports_the_input_and_location_in_spanish() {
    let error = parse_document("{\n  \"x\": }", "proveedores.json").unwrap_err();
    assert_eq!(
        error.to_string(),
        "Configuración no válida:\n  - proveedores.json: JSON no válido en línea 2, columna 8"
    );
}

#[test]
fn claude_equivalent_is_validated_and_round_trips() {
    let (mut providers, policy) = raw();
    for tier in ["fable", "opus", "sonnet", "haiku"] {
        providers["proveedores"][0]["modelos"][0]["equivalente_claude"] = json!(tier);
        let (config, _) = load_values(providers.clone(), policy.clone(), &registry()).unwrap();
        let exported = serde_json::to_value(config).unwrap();
        assert_eq!(
            exported["proveedores"][0]["modelos"][0]["equivalente_claude"],
            tier
        );
    }
    for invalid in [json!("premium"), json!(null), json!(1)] {
        providers["proveedores"][0]["modelos"][0]["equivalente_claude"] = invalid;
        let errors = validate_providers(&providers, &registry());
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0].ends_with(
                ".equivalente_claude: debe ser uno de 'fable', 'opus', 'sonnet', 'haiku'"
            )
        );
    }
}

#[test]
fn reserve_release_policy_requires_a_nonnegative_number_when_present() {
    let (_, mut policy) = raw();
    assert!(validate_policy(&policy).is_empty());
    for valid in [json!(0), json!(90.5)] {
        policy["reserva_libre_antes_reset_min"] = valid;
        assert!(validate_policy(&policy).is_empty());
    }
    for invalid in [json!(-1), json!(null), json!("120"), json!(true)] {
        policy["reserva_libre_antes_reset_min"] = invalid;
        assert_eq!(
            validate_policy(&policy),
            ["reserva_libre_antes_reset_min: debe ser un número mayor o igual que 0"]
        );
    }
}

#[test]
fn policy_rejects_non_boolean_escalation_and_exploration_flags() {
    let (providers, policy) = raw();
    for path in [
        &["escalado", "causas", "capacidad", "penaliza"][..],
        &["exploracion", "habilitada"],
        &["exploracion", "requiere_verificable"],
        &["exploracion", "requiere_reversible"],
    ] {
        let (name, parents) = path.split_last().unwrap();
        for (invalid, type_name) in [
            (json!(null), "null"),
            (json!("false"), "cadena"),
            (json!(1), "número"),
        ] {
            let mut changed = policy.clone();
            let parent = parents
                .iter()
                .fold(&mut changed, |value, key| &mut value[*key]);
            parent[*name] = invalid;
            let expected = vec![format!("{}: tipo no válido ({type_name})", path.join("."))];
            assert_eq!(validate_policy(&changed), expected);
            assert_eq!(
                load_values(providers.clone(), changed, &registry())
                    .unwrap_err()
                    .errors,
                expected
            );
        }
        let mut absent = policy.clone();
        let parent = parents
            .iter()
            .fold(&mut absent, |value, key| &mut value[*key]);
        parent.as_object_mut().unwrap().shift_remove(*name);
        assert!(validate_policy(&absent).is_empty(), "{path:?}");
    }
}

#[test]
fn launch_confirmation_families_default_when_absent_and_reject_invalid_values() {
    let (providers, mut policy) = raw();
    assert!(policy.get("familias_confirmacion_lanzamiento").is_none());
    let (_, loaded) = load_values(providers.clone(), policy.clone(), &registry()).unwrap();
    for family in ["claude-fable", "gpt-astra", "gemini-carbon"] {
        assert!(loaded.requires_launch_confirmation(&json!(family)));
    }
    assert!(!loaded.requires_launch_confirmation(&json!("gpt-sol")));
    assert_eq!(serde_json::to_value(loaded).unwrap(), policy);

    for (valid, expected_astra, expected_custom) in [
        (json!([]), false, false),
        (json!(["familia-tope"]), false, true),
    ] {
        policy["familias_confirmacion_lanzamiento"] = valid;
        assert!(validate_policy(&policy).is_empty());
        let (_, loaded) = load_values(providers.clone(), policy.clone(), &registry()).unwrap();
        assert_eq!(
            loaded.requires_launch_confirmation(&json!("gpt-astra")),
            expected_astra
        );
        assert_eq!(
            loaded.requires_launch_confirmation(&json!("familia-tope")),
            expected_custom
        );
        assert_eq!(serde_json::to_value(loaded).unwrap(), policy);
    }

    for invalid in [
        json!(null),
        json!("gpt-astra"),
        json!(123),
        json!({}),
        json!([""]),
        json!(["   "]),
        json!([1]),
        json!(["gpt-astra", null]),
    ] {
        policy["familias_confirmacion_lanzamiento"] = invalid;
        assert_eq!(
            validate_policy(&policy),
            ["familias_confirmacion_lanzamiento: lista de cadenas no vacías"]
        );
    }
}

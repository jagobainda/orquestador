use std::ffi::OsString;
use std::path::PathBuf;

use clap::{
    Arg, ArgAction, Args, Command, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum,
};

const HELP_TEMPLATE: &str =
    "{before-help}{about-with-newline}\nUso: {usage}\n\n{all-args}{after-help}";

const RECORD_HELP: &str = "Campos de --datos por tipo:

  ejecucion
    Obligatorios: id, orquestador_proveedor, orquestador_modelo.
    Opcionales: orquestador_version, fecha (ahora), scratchpad (hasta 300 caracteres),
    modo: normal|noche (por defecto normal),
    autorizaciones: lista de {familia, tareas (opcional), max_lanzamientos (opcional, >= 1)},
    como mucho una por familia con confirmación por lanzamiento; sin tareas cubre toda la ejecución.
    Si ya existe, se conserva la ejecución registrada; un modo o unas autorizaciones distintos de
    los registrados se rechazan.
    En modo noche, seleccionar, asignacion, comando --asignacion y lanzar --asignacion rechazan
    las familias con confirmación por lanzamiento que ninguna autorización cubre y los modelos
    sin autorizar ni probar.

  fin-ejecucion
    Obligatorio: id.
    Opcional: estado (texto libre, por defecto cerrada).

  tarea
    Obligatorios: ejecucion_id, id, rol, categorias (lista no vacía de la taxonomía),
    complejidad (entero 1–5), criticidad: baja|media|alta|critica.
    Opcionales: subcategoria (de una de las categorías), descripcion (hasta 200 caracteres).
    Si ya existe, se actualiza.

  asignacion
    Obligatorios: ejecucion_id, tarea_id, proveedor, modelo, adaptador.
    Opcionales: version_modelo y familia (por defecto, desde la configuración), esfuerzo,
    exploracion (booleano), escalado_desde y seleccion_id (ID existente, entero > 0),
    inicio (ahora), pid (entero > 0).
    La ejecución y la tarea deben existir. Rechaza modelos baneados y, si la ejecución está en
    modo noche, los que el modo noche excluye. orq calcula autorizacion_id: ignora el recibido.
    Estado inicial: lanzado.

  cierre
    Obligatorios: asignacion_id o tarea_id y proveedor, y estado: terminado|fallido|timeout|cancelado.
    Opcionales: causa_fallo (de escalado.causas), codigo_salida, duracion_s, fin,
    metricas (objeto; cuota[] con observado), evidencias (hasta 20, de hasta 300 caracteres cada una).
    aviso y reset_cuota (texto de hasta 300 caracteres) y tokens (enteros no negativos); se fusionan en metricas.
    Por tarea y proveedor debe haber una única asignación en estado lanzado.

  evaluacion
    Obligatorios: asignacion_id, fuente: usuario|objetiva|revision|orquestador,
    resultado: exito|parcial|fallo, confianza (0–1).
    Opcionales: evaluador (distinto del autor para revision), fecha (ahora), calidad,
    cumplimiento_requisitos y cumplimiento_instrucciones (0–1), pruebas_ok, pruebas_fallidas,
    iteraciones (1), correcciones (0), intervenciones_humanas (0), notas (hasta 500 caracteres)
    y evidencias (hasta 20, de hasta 300 caracteres cada una).
    La asignación debe estar cerrada.
";

const WAIT_HELP: &str = "Formatos de --hasta:
  HH:MM o H:MM                    próxima vez que llega esa hora local (hoy o mañana)
  AAAA-MM-DDTHH:MM[:SS]           fecha y hora local
  AAAA-MM-DDTHH:MM[:SS]Z o ±HH:MM instante exacto

Una hora local que no existe por el cambio de horario pasa al primer minuto válido
posterior; una hora repetida usa la primera. El instante debe ser posterior a ahora y
estar a 7 días como máximo.
Mientras espera impide que el equipo se suspenda (la pantalla puede apagarse) y compara
con el reloj del sistema cada 30 s como máximo. No lee la configuración ni el histórico.
Salida, en una línea: {\"hasta\",\"hasta_local\",\"esperado_s\"}.
";

const AWAKE_HELP: &str = "Impide que el equipo se suspenda (la pantalla puede apagarse) mientras la
ejecución sigue en_curso. Lee su estado cada 30 s y termina cuando deja de estar en_curso
o al cumplirse --max-horas.
Salida, en una línea: {\"ejecucion\",\"motivo\":\"fin_ejecucion\"|\"max_horas\",\"despierto_s\"}.
";

#[derive(Debug, Parser)]
#[command(
    name = "orq",
    version,
    about = "CLI del orquestador: configuración, capacidad, lanzamiento supervisado, selección e histórico.",
    after_help = "Ejemplos:\n  orq validar\n  orq capacidad --orquestador claude/claude-opus-5-5 --capacidad <scratch>/capacidad.json\n  orq cuota --proveedor codex --capacidad <scratch>/capacidad.json\n  orq seleccionar --tarea <scratch>/tareas/T1.json --capacidad ... --ejecucion E1 --registrar\n  orq stats [--proveedor p] [--modelo m] [--categoria c]"
)]
pub struct Cli {
    #[arg(long, help = "proveedores.json alternativo")]
    pub config: Option<PathBuf>,
    #[arg(long = "politica", help = "politica.json alternativo")]
    pub policy: Option<PathBuf>,
    #[arg(long, help = "histórico SQLite alternativo")]
    pub db: Option<PathBuf>,
    #[command(subcommand)]
    pub command: CliCommand,
}

#[derive(Debug, Subcommand)]
pub enum CliCommand {
    #[command(name = "validar", about = "valida proveedores.json y politica.json")]
    Validate,
    #[command(
        name = "comprobar",
        about = "disponibilidad de CLI e integraciones habilitadas"
    )]
    Check(CheckArgs),
    #[command(name = "capacidad", about = "inicia capacidad.json de la ejecución")]
    Capacity(CapacityArgs),
    #[command(
        name = "cuota",
        about = "lee cuota (automática o manual) y la aplica a capacidad.json"
    )]
    Quota(QuotaArgs),
    #[command(
        name = "modelos",
        about = "catálogo de modelos del proveedor, si lo expone"
    )]
    Models(ModelsArgs),
    #[command(name = "comando", about = "argv del trabajador")]
    Command(LaunchArgs),
    #[command(name = "lanzar", about = "lanza y supervisa")]
    Launch(LaunchWorkerArgs),
    #[command(
        name = "cancelar",
        about = "pide al supervisor que termine su árbol de procesos"
    )]
    Cancel(CancelArgs),
    #[command(name = "seleccionar", about = "selección por etapas para una tarea")]
    Select(SelectArgs),
    #[command(
        name = "registrar",
        about = "escribe en el histórico (solo el orquestador)",
        after_help = RECORD_HELP
    )]
    Record(RecordArgs),
    #[command(
        name = "stats",
        about = "estadísticas por proveedor, modelo y categoría"
    )]
    Stats(StatsArgs),
    #[command(
        name = "historial",
        about = "últimas asignaciones con motivo de selección"
    )]
    History(HistoryArgs),
    #[command(
        name = "metricas",
        about = "métricas del flujo por ejecución: roles, revisiones, fallos y evaluaciones"
    )]
    Metrics(MetricsArgs),
    #[command(
        name = "validar-plan",
        about = "propiedad de archivos, integración serial y revisión independiente"
    )]
    ValidatePlan(ValidatePlanArgs),
    #[command(
        name = "progreso",
        about = "estima el progreso y el tiempo restante de una ejecución"
    )]
    Progress(ProgressArgs),
    #[command(
        name = "modelo",
        about = "autorizar, banear, desbanear, listar o ver modelos pendientes"
    )]
    Model(ModelArgs),
    #[command(
        name = "proveedor",
        about = "activa o desactiva un proveedor configurado"
    )]
    Provider(ProviderArgs),
    #[command(
        name = "esperar",
        about = "espera hasta una hora sin dejar que el equipo se suspenda",
        after_help = WAIT_HELP
    )]
    Wait(WaitArgs),
    #[command(
        name = "despierto",
        about = "mantiene el equipo despierto mientras la ejecución está en curso",
        after_help = AWAKE_HELP
    )]
    Awake(AwakeArgs),
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    #[arg(
        long = "orquestador",
        help = "proveedor del orquestador (claude, codex, kimi, antigravity…)"
    )]
    pub orchestrator: Option<String>,
    #[arg(long = "capacidad")]
    pub capacity: Option<PathBuf>,
    #[arg(
        long = "catalogo",
        help = "consulta catálogos de modelos sin generar turnos"
    )]
    pub catalog: bool,
}

#[derive(Debug, Args)]
pub struct CapacityArgs {
    #[arg(long = "orquestador", help = "proveedor/modelo efectivo")]
    pub orchestrator_model: String,
    #[arg(long = "capacidad")]
    pub capacity: PathBuf,
}

#[derive(Debug, Args)]
pub struct QuotaArgs {
    #[arg(long = "proveedor")]
    pub provider: Option<String>,
    #[arg(long = "presupuesto")]
    pub budget: Option<String>,
    #[arg(long = "restante")]
    pub remaining: Option<f64>,
    #[arg(long = "fuente")]
    pub source: Option<String>,
    #[arg(long = "hora", help = "ISO 8601 de la observación manual")]
    pub time: Option<String>,
    #[arg(long = "capacidad")]
    pub capacity: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct ModelsArgs {
    #[arg(long = "proveedor")]
    pub provider: String,
}

#[derive(Debug, Args)]
pub struct LaunchArgs {
    #[arg(long = "proveedor")]
    pub provider: String,
    #[arg(long = "modelo")]
    pub model: String,
    #[arg(long = "rol", value_enum)]
    pub role: Role,
    #[arg(long = "orquestador", help = "proveedor del orquestador")]
    pub orchestrator: Option<String>,
    #[arg(long = "repo")]
    pub repo: PathBuf,
    #[arg(long = "scratch")]
    pub scratch: Option<PathBuf>,
    #[arg(long = "salida", help = "informe del trabajador (Codex -o)")]
    pub output: Option<PathBuf>,
    #[arg(long = "brief-ref")]
    pub brief_ref: Option<PathBuf>,
    #[arg(
        long = "add-dir",
        help = "directorio adicional legible por el trabajador"
    )]
    pub add_dirs: Vec<PathBuf>,
    #[arg(long = "solo-lectura")]
    pub read_only: bool,
    #[arg(
        long = "sin-sandbox-autorizado",
        help = "solo si ese es el modo autorizado del entorno"
    )]
    pub unsandboxed_authorized: bool,
    #[arg(
        long = "asignacion",
        help = "ID de asignación en histórico: aplica el modo de su ejecución; lanzar guarda el PID y la cierra al terminar"
    )]
    pub assignment: Option<i64>,
}

#[derive(Debug, Args)]
pub struct LaunchWorkerArgs {
    #[command(flatten)]
    pub launch: LaunchArgs,
    #[arg(
        long = "brief",
        required = true,
        help = "bloque común y de pista, en orden; '-' lee un bloque de stdin"
    )]
    pub briefs: Vec<PathBuf>,
    #[arg(long = "meta", help = "ruta de meta.json en el scratchpad")]
    pub meta: PathBuf,
    #[arg(long = "timeout")]
    pub timeout: Option<i64>,
    #[arg(
        long = "progreso",
        help = "escribe en stderr una línea por mensaje del trabajador o llamada a herramienta"
    )]
    pub progress: bool,
}

#[derive(Debug, Args)]
pub struct CancelArgs {
    #[arg(long = "meta")]
    pub meta: PathBuf,
}

#[derive(Debug, Args)]
pub struct SelectArgs {
    #[arg(long = "tarea")]
    pub task: String,
    #[arg(long = "capacidad")]
    pub capacity: Option<PathBuf>,
    #[arg(long = "ejecucion")]
    pub execution: Option<String>,
    #[arg(
        long = "autores",
        help = "refs proveedor/modelo que produjeron lo que se revisa"
    )]
    pub authors: Option<String>,
    #[arg(
        long = "excluir",
        help = "refs proveedor/modelo descartados solo para esta tarea (repetible o separado por comas)"
    )]
    pub exclude: Vec<String>,
    #[arg(long = "fallo", help = "proveedor/modelo:causa del intento anterior")]
    pub failure: Option<String>,
    #[arg(
        long = "forzar",
        requires = "force_reason",
        help = "elige proveedor/modelo con --motivo"
    )]
    pub force: Option<String>,
    #[arg(
        long = "motivo",
        requires = "force",
        help = "motivo de --forzar (1–200 caracteres)"
    )]
    pub force_reason: Option<String>,
    #[arg(long = "sin-exploracion")]
    pub no_exploration: bool,
    #[arg(
        long = "sin-sandbox-autorizado",
        help = "el usuario autorizó lanzar sin sandbox: no excluye adaptadores por su sandbox"
    )]
    pub unsandboxed_authorized: bool,
    #[arg(long = "registrar")]
    pub record: bool,
    #[arg(
        long = "asignar",
        requires = "execution",
        help = "registra la selección y la asignación del elegido si no requiere confirmación ni autorización"
    )]
    pub assign: bool,
    #[arg(long = "detalle")]
    pub detail: bool,
}

#[derive(Debug, Args)]
pub struct RecordArgs {
    #[arg(value_enum)]
    pub kind: RecordKind,
    #[arg(long = "datos", help = "ruta JSON, '-' para stdin o JSON en línea")]
    pub data: String,
}

#[derive(Debug, Args)]
pub struct StatsArgs {
    #[arg(long = "proveedor")]
    pub provider: Option<String>,
    #[arg(long = "modelo")]
    pub model: Option<String>,
    #[arg(long = "categoria")]
    pub category: Option<String>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct HistoryArgs {
    #[arg(long = "ultimos", default_value_t = 20)]
    pub last: i64,
    #[arg(
        long = "ejecucion",
        help = "solo las asignaciones y autorizaciones de esta ejecución"
    )]
    pub execution: Option<String>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct MetricsArgs {
    #[arg(long = "desde", help = "primer día UTC incluido, AAAA-MM-DD")]
    pub since: Option<String>,
    #[arg(long = "hasta", help = "último día UTC incluido, AAAA-MM-DD")]
    pub until: Option<String>,
    #[arg(long = "ejecucion")]
    pub execution: Option<String>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ValidatePlanArgs {
    #[arg(help = "ruta JSON, '-' para stdin o JSON en línea")]
    pub plan: String,
}

#[derive(Debug, Args)]
pub struct ProgressArgs {
    #[arg(long = "plan", help = "ruta JSON, '-' para stdin o JSON en línea")]
    pub plan: String,
    #[arg(long = "ejecucion")]
    pub execution: String,
}

#[derive(Debug, Args)]
pub struct ModelArgs {
    #[arg(value_enum)]
    pub action: ModelAction,
    #[arg(long = "proveedor", required_if_eq("action", "equivalente"))]
    pub provider: Option<String>,
    #[arg(long = "modelo", required_if_eq("action", "equivalente"))]
    pub model: Option<String>,
    #[arg(long = "motivo")]
    pub reason: Option<String>,
    #[arg(
        long = "capacidad",
        help = "capacidad.json para filtrar modelos pendientes"
    )]
    pub capacity: Option<PathBuf>,
    #[arg(
        long = "criticidad",
        value_enum,
        default_value_t = Criticality::Medium,
        help = "gama mínima según criticidad para pendientes (por defecto media)"
    )]
    pub criticality: Criticality,
    #[arg(
        long = "solo-version",
        help = "al banear, limita el bloqueo a la versión actual en proveedores.json"
    )]
    pub version_only: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ProviderArgs {
    #[command(subcommand)]
    pub action: ProviderAction,
}

#[derive(Debug, Subcommand)]
pub enum ProviderAction {
    #[command(name = "activar", about = "habilita un proveedor verificado")]
    Enable(ProviderIdArgs),
    #[command(name = "desactivar", about = "deshabilita un proveedor")]
    Disable(ProviderIdArgs),
}

#[derive(Debug, Args)]
pub struct ProviderIdArgs {
    pub id: String,
}

#[derive(Debug, Args)]
pub struct WaitArgs {
    #[arg(
        long = "hasta",
        help = "HH:MM local o fecha y hora ISO 8601, con o sin zona"
    )]
    pub until: String,
    #[arg(
        long = "comprobar",
        help = "valida la hora e imprime el JSON sin esperar"
    )]
    pub check: bool,
}

#[derive(Debug, Args)]
pub struct AwakeArgs {
    #[arg(long = "ejecucion")]
    pub execution: String,
    #[arg(
        long = "max-horas",
        default_value_t = 12,
        value_parser = clap::value_parser!(u8).range(1..=48),
        help = "horas máximas despierto, de 1 a 48 (por defecto 12)"
    )]
    pub max_hours: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Role {
    #[value(name = "exploracion")]
    Exploration,
    #[value(name = "implementacion")]
    Implementation,
    #[value(name = "integracion")]
    Integration,
    #[value(name = "revision")]
    Review,
}

impl Role {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exploration => "exploracion",
            Self::Implementation => "implementacion",
            Self::Integration => "integracion",
            Self::Review => "revision",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Criticality {
    #[value(name = "baja")]
    Low,
    #[value(name = "media")]
    Medium,
    #[value(name = "alta")]
    High,
    #[value(name = "critica")]
    Critical,
}

impl Criticality {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "baja",
            Self::Medium => "media",
            Self::High => "alta",
            Self::Critical => "critica",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum RecordKind {
    #[value(name = "ejecucion")]
    Execution,
    #[value(name = "fin-ejecucion")]
    ExecutionEnd,
    #[value(name = "tarea")]
    Task,
    #[value(name = "asignacion")]
    Assignment,
    #[value(name = "cierre")]
    Close,
    #[value(name = "evaluacion")]
    Evaluation,
}

impl RecordKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Execution => "ejecucion",
            Self::ExecutionEnd => "fin-ejecucion",
            Self::Task => "tarea",
            Self::Assignment => "asignacion",
            Self::Close => "cierre",
            Self::Evaluation => "evaluacion",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ModelAction {
    #[value(name = "autorizar")]
    Authorize,
    #[value(name = "banear")]
    Ban,
    #[value(name = "desbanear")]
    Unban,
    #[value(name = "listar")]
    List,
    #[value(name = "pendientes")]
    Pending,
    #[value(name = "equivalente")]
    Equivalent,
}

pub fn command() -> Command {
    let mut command = localize(
        Cli::command().disable_version_flag(true).arg(
            Arg::new("version")
                .short('V')
                .long("version")
                .action(ArgAction::Version)
                .help("Muestra la versión"),
        ),
    );
    command.build();
    localize_usage(&mut command);
    command
}

pub fn parse_from<I, T>(args: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let mut command = command();
    let matches = command.try_get_matches_from_mut(args)?;
    Cli::from_arg_matches(&matches).map_err(|error| error.format(&mut command))
}

fn localize(command: Command) -> Command {
    command
        .help_template(HELP_TEMPLATE)
        .subcommand_help_heading("Comandos")
        .subcommand_value_name("COMANDO")
        .disable_help_subcommand(true)
        .disable_help_flag(true)
        .arg(
            Arg::new("help")
                .short('h')
                .long("help")
                .action(ArgAction::Help)
                .help("Muestra esta ayuda"),
        )
        .mut_args(localize_arg)
        .mut_subcommands(localize)
}

fn localize_arg(arg: Arg) -> Arg {
    let heading = if arg.is_positional() {
        "Argumentos"
    } else {
        "Opciones"
    };
    let arg = arg.help_heading(heading);
    if !arg.get_action().takes_values() {
        return arg;
    }
    let arg = arg.hide_default_value(true);
    let choices: Vec<String> = arg
        .get_possible_values()
        .iter()
        .map(|value| value.get_name().to_owned())
        .collect();
    if !choices.is_empty() {
        let value_name = format!("{{{}}}", choices.join(","));
        return arg.hide_possible_values(true).value_name(value_name);
    }
    match arg.get_long() {
        Some(long) => {
            let value_name = long.to_uppercase().replace('-', "_");
            arg.value_name(value_name)
        }
        None => arg,
    }
}

fn localize_usage(command: &mut Command) {
    let usage = command.render_usage().to_string();
    let usage = usage
        .strip_prefix("Usage: ")
        .unwrap_or(&usage)
        .replace("[OPTIONS]", "[OPCIONES]");
    *command = std::mem::take(command).override_usage(usage);
    for subcommand in command.get_subcommands_mut() {
        localize_usage(subcommand);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use clap::ValueEnum;
    use clap::error::ErrorKind;

    use super::{
        CliCommand, Criticality, ModelAction, ProviderAction, RecordKind, Role, command, parse_from,
    };

    #[test]
    fn value_enum_as_str_matches_clap_names() {
        for role in Role::value_variants() {
            assert_eq!(role.as_str(), role.to_possible_value().unwrap().get_name());
        }
        for criticality in Criticality::value_variants() {
            assert_eq!(
                criticality.as_str(),
                criticality.to_possible_value().unwrap().get_name()
            );
        }
        for kind in RecordKind::value_variants() {
            assert_eq!(kind.as_str(), kind.to_possible_value().unwrap().get_name());
        }
    }

    #[test]
    fn command_definition_is_consistent() {
        command().debug_assert();
    }

    #[test]
    fn parses_global_options_before_the_command() {
        let cli = parse_from([
            "orq",
            "--config",
            "p.json",
            "--politica",
            "q.json",
            "--db",
            "h.sqlite3",
            "validar",
        ])
        .unwrap();
        assert!(cli.config.is_some() && cli.policy.is_some() && cli.db.is_some());
        assert!(matches!(cli.command, CliCommand::Validate));
        assert!(parse_from(["orq", "validar", "--config", "p.json"]).is_err());
    }

    #[test]
    fn parses_launch_with_repeated_briefs() {
        let cli = parse_from([
            "orq",
            "lanzar",
            "--proveedor",
            "codex",
            "--modelo",
            "m",
            "--rol",
            "revision",
            "--repo",
            "C:\\r",
            "--add-dir",
            "C:\\a",
            "--add-dir",
            "C:\\b",
            "--brief",
            "1.md",
            "--brief",
            "2.md",
            "--brief=-",
            "--progreso",
            "--meta",
            "m.json",
            "--timeout",
            "60",
            "--asignacion",
            "7",
            "--solo-lectura",
        ])
        .unwrap();
        let CliCommand::Launch(args) = cli.command else {
            panic!("lanzar expected");
        };
        assert_eq!(args.launch.role, Role::Review);
        assert_eq!(args.launch.add_dirs.len(), 2);
        assert_eq!(args.briefs, ["1.md", "2.md", "-"].map(PathBuf::from));
        assert_eq!(args.launch.assignment, Some(7));
        assert!(args.launch.read_only && args.progress);
        assert!(
            parse_from([
                "orq",
                "lanzar",
                "--proveedor",
                "c",
                "--modelo",
                "m",
                "--rol",
                "revision",
                "--repo",
                "r",
                "--meta",
                "m"
            ])
            .is_err()
        );
    }

    #[test]
    fn parses_spanish_choices_and_subcommands() {
        let cli = parse_from(["orq", "registrar", "fin-ejecucion", "--datos", "{}"]).unwrap();
        assert!(
            matches!(cli.command, CliCommand::Record(ref args) if args.kind == RecordKind::ExecutionEnd)
        );
        let cli = parse_from(["orq", "modelo", "pendientes"]).unwrap();
        assert!(
            matches!(cli.command, CliCommand::Model(ref args) if args.action == ModelAction::Pending)
        );
        let cli = parse_from(["orq", "proveedor", "desactivar", "example"]).unwrap();
        assert!(matches!(
            cli.command,
            CliCommand::Provider(ref args) if matches!(args.action, ProviderAction::Disable(ref id) if id.id == "example")
        ));
        let cli = parse_from(["orq", "historial"]).unwrap();
        assert!(
            matches!(cli.command, CliCommand::History(ref args) if args.last == 20 && args.execution.is_none())
        );
        let cli = parse_from(["orq", "historial", "--ejecucion", "E1"]).unwrap();
        assert!(
            matches!(cli.command, CliCommand::History(ref args) if args.execution.as_deref() == Some("E1"))
        );
        let cli = parse_from([
            "orq",
            "metricas",
            "--desde",
            "2026-12-01",
            "--ejecucion",
            "E1",
            "--json",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            CliCommand::Metrics(ref args)
                if args.since.as_deref() == Some("2026-12-01")
                    && args.until.is_none()
                    && args.execution.as_deref() == Some("E1")
                    && args.json
        ));
        let cli = parse_from(["orq", "validar-plan", "{\"tareas\":[]}"]).unwrap();
        assert!(matches!(cli.command, CliCommand::ValidatePlan(_)));
        let cli = parse_from([
            "orq",
            "progreso",
            "--plan",
            "{\"tareas\":[]}",
            "--ejecucion",
            "E1",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            CliCommand::Progress(ref args) if args.plan == "{\"tareas\":[]}" && args.execution == "E1"
        ));
        assert!(parse_from(["orq", "progreso", "--plan", "{}"]).is_err());
        assert!(parse_from(["orq", "progreso", "--ejecucion", "E1"]).is_err());
    }

    #[test]
    fn help_and_version_are_spanish_and_exit_zero() {
        let help = parse_from(["orq", "--help"]).unwrap_err();
        assert_eq!(help.kind(), ErrorKind::DisplayHelp);
        assert_eq!(help.exit_code(), 0);
        let text = help.to_string();
        assert!(text.contains("Uso: orq [OPCIONES] <COMANDO>"), "{text}");
        assert!(
            text.contains("Comandos:") && text.contains("Opciones:"),
            "{text}"
        );
        let sub = parse_from(["orq", "registrar", "-h"])
            .unwrap_err()
            .to_string();
        assert!(
            sub.contains("Uso: orq registrar") && sub.contains("Argumentos:"),
            "{sub}"
        );
        let version = parse_from(["orq", "--version"]).unwrap_err();
        assert_eq!(version.kind(), ErrorKind::DisplayVersion);
        assert_eq!(version.exit_code(), 0);
    }

    #[test]
    fn usage_errors_exit_with_code_two() {
        let error = parse_from(["orq", "seleccionar"]).unwrap_err();
        assert_eq!(error.exit_code(), 2);
        assert!(
            parse_from([
                "orq",
                "comando",
                "--proveedor",
                "p",
                "--modelo",
                "m",
                "--rol",
                "otro",
                "--repo",
                "r"
            ])
            .is_err()
        );
    }
}

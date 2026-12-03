import {
  controlReply,
  host,
  readHostLog,
  type AskedQuestion,
  type ToolRequest,
} from "../../fixtures/fakeHost";
import {
  capture,
  chatDialog,
  conversation,
  expect,
  startRun,
  test,
} from "../../fixtures/hosted";

const QUESTIONS: AskedQuestion[] = [
  {
    question: "¿Qué color prefieres?",
    header: "Color",
    options: [
      { label: "Azul", description: "Frío" },
      { label: "Rojo", description: "Cálido" },
    ],
    multiSelect: false,
  },
  {
    question: "¿Dónde guardo el resultado?",
    header: "Destino",
    options: [
      { label: "En el proyecto", description: "" },
      { label: "En una carpeta temporal", description: "" },
    ],
    multiSelect: false,
  },
  {
    question: "¿Qué comprobaciones ejecuto?",
    header: "Pruebas",
    options: [
      { label: "Lint", description: "" },
      { label: "Tests", description: "" },
      { label: "Build", description: "" },
    ],
    multiSelect: true,
  },
];

const DISMISSED_QUESTION: AskedQuestion[] = [
  {
    question: "¿Sigo con la fase siguiente?",
    header: "Fase",
    options: [
      { label: "Sí", description: "" },
      { label: "No", description: "" },
    ],
    multiSelect: false,
  },
];

const BASH: ToolRequest = {
  tool_name: "Bash",
  input: { command: "echo ok > ok.txt", description: "Escribe ok.txt" },
  permission_suggestions: [
    {
      type: "addRules",
      rules: [{ toolName: "Bash", ruleContent: "echo ok *" }],
      behavior: "allow",
      destination: "localSettings",
    },
    {
      type: "addDirectories",
      directories: ["C:\\proyecto"],
      destination: "session",
    },
  ],
};

const SUBAGENT_WRITE: ToolRequest = {
  tool_name: "Write",
  input: { file_path: "notas.md", content: "Notas del revisor" },
  agent_id: "agente-revisor",
};

test("answers questions and permissions from the orchestrator and its subagents", async ({
  page,
  app,
}) => {
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Necesito unas decisiones."),
    ...host.ask("pregunta-1", QUESTIONS),
    ...host.permission("permiso-1", BASH),
    ...host.permission("permiso-2", BASH),
    ...host.permission("permiso-3", SUBAGENT_WRITE),
    ...host.ask("pregunta-2", DISMISSED_QUESTION),
    host.say("Decisiones recibidas."),
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);
  await startRun(page, app, "Prepara la entrega.");

  const dialog = chatDialog(page);
  await expect(dialog).toBeVisible();
  const runStatus = dialog
    .getByRole("status")
    .filter({ hasText: "Ejecución:" });
  const cards = dialog
    .getByRole("region", { name: "Preguntas y permisos" })
    .getByRole("article");
  const open = cards.filter({ hasText: "Pendiente de tu respuesta" });

  await expect(open).toHaveCount(1);
  await expect(open.getByRole("heading")).toHaveText(
    "Pregunta del orquestador",
  );
  await expect(runStatus).toHaveText(
    "Ejecución: Esperando tu respuesta · 1 pendiente",
  );
  await open
    .getByRole("group", { name: "Color" })
    .getByRole("radio", { name: "Azul" })
    .check();
  await open
    .getByRole("group", { name: "Destino" })
    .getByRole("radio", { name: "Otro" })
    .check();
  await open.getByLabel("Tu respuesta a «Destino»").fill("En docs/resultados");
  const checks = open.getByRole("group", { name: "Pruebas" });
  await checks.getByRole("checkbox", { name: "Build" }).check();
  await checks.getByRole("checkbox", { name: "Lint" }).check();
  await capture(page, "pregunta");
  await open.getByRole("button", { name: "Responder" }).click();

  await expect(open.getByRole("heading")).toHaveText("Solicitud de permiso");
  await expect(open).toContainText("Herramienta: Bash");
  await expect(open).toContainText("echo ok > ok.txt");
  await open.getByRole("button", { name: "Denegar" }).click();

  await expect(cards.filter({ hasText: "Respondida" })).toHaveCount(2);
  await expect(open).toContainText("Herramienta: Bash");
  await expect(
    open.getByRole("list", { name: "Reglas que se recordarán" }),
  ).toHaveText("Bash(echo ok *)");
  await open
    .getByRole("checkbox", { name: "Recordar este permiso durante la sesión" })
    .check();
  await capture(page, "permiso");
  await open.getByRole("button", { name: "Permitir en esta sesión" }).click();

  await expect(open).toContainText("Herramienta: Write");
  await expect(open).toContainText("Origen: task:agente-revisor");
  await expect(open.getByRole("checkbox")).toHaveCount(0);
  await open.getByRole("button", { name: "Permitir una vez" }).click();

  await expect(open.getByRole("group", { name: "Fase" })).toBeVisible();
  await open.getByRole("button", { name: "Descartar pregunta" }).click();

  await expect(conversation(page)).toContainText("Decisiones recibidas.");
  await expect(open).toHaveCount(0);
  await expect(cards).toHaveCount(5);
  await expect(cards.filter({ hasText: "Respondida" })).toHaveCount(5);
  await expect(runStatus).toHaveText("Ejecución: Esperando tu mensaje");

  const log = readHostLog(app.logPath);
  expect(controlReply(log, "pregunta-1")).toEqual({
    behavior: "allow",
    updatedInput: {
      questions: QUESTIONS,
      answers: {
        "¿Qué color prefieres?": "Azul",
        "¿Dónde guardo el resultado?": "En docs/resultados",
        "¿Qué comprobaciones ejecuto?": "Lint, Build",
      },
    },
  });
  expect(controlReply(log, "permiso-1")).toEqual({
    behavior: "deny",
    message: "El usuario denegó el permiso.",
  });
  expect(controlReply(log, "permiso-2")).toEqual({
    behavior: "allow",
    updatedInput: BASH.input,
    updatedPermissions: [
      { ...BASH.permission_suggestions![0], destination: "session" },
    ],
  });
  expect(controlReply(log, "permiso-3")).toEqual({
    behavior: "allow",
    updatedInput: SUBAGENT_WRITE.input,
  });
  expect(controlReply(log, "pregunta-2")).toEqual({
    behavior: "deny",
    message: "El usuario descartó la pregunta.",
  });
});

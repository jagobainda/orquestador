import { describe, expect, it } from "vitest";

import type { Permission, Question, QuestionItem } from "../../api/types";
import {
  buildQuestionAnswer,
  chooseOption,
  chooseOther,
  draftFor,
  FREE_TEXT_LIMIT,
  permissionAnswer,
} from "./answers";

const item = (id: string, multiSelect: boolean): QuestionItem => ({
  id,
  title: `Título ${id}`,
  prompt: `¿Pregunta ${id}?`,
  multiSelect,
  allowFreeText: true,
  options: ["o1", "o2", "o3"].map((option) => ({
    id: option,
    label: option.toUpperCase(),
    description: "",
  })),
});

const single = item("q1", false);
const multi = item("q2", true);

const question: Question = {
  kind: "question",
  id: "22222222-2222-4222-8222-222222222222",
  sourceAgentId: null,
  createdAt: "2026-12-02T18:00:00Z",
  questions: [single, multi],
};

const empty = draftFor({}, "q1");

const permission = (remember: boolean): Permission => ({
  kind: "permission",
  id: "33333333-3333-4333-8333-333333333333",
  sourceAgentId: "task:a",
  createdAt: "2026-12-02T18:00:00Z",
  tool: "Bash",
  inputSummary: "ls",
  rememberRules: remember ? [{ toolName: "Bash", ruleContent: "ls" }] : [],
});

describe("question drafts", () => {
  it("replaces the selection for single-select questions", () => {
    const first = chooseOption(single, empty, "o1");
    expect(chooseOption(single, first, "o2").optionIds).toEqual(["o2"]);
  });

  it("toggles distinct options in request order for multi-select questions", () => {
    let draft = chooseOption(multi, empty, "o3");
    draft = chooseOption(multi, draft, "o1");
    draft = chooseOption(multi, draft, "o3");
    draft = chooseOption(multi, draft, "o2");
    expect(draft.optionIds).toEqual(["o1", "o2"]);
  });

  it("makes the free answer exclusive with the options", () => {
    const withOption = chooseOption(multi, empty, "o1");
    const other = chooseOther(multi, withOption);
    expect(other).toEqual({ optionIds: [], other: true, text: "" });
    expect(chooseOther(multi, other).other).toBe(false);
    expect(chooseOption(multi, other, "o2")).toMatchObject({
      optionIds: ["o2"],
      other: false,
    });
    expect(chooseOther(single, chooseOther(single, empty)).other).toBe(true);
  });
});

describe("buildQuestionAnswer", () => {
  it("builds exactly one answer per question", () => {
    expect(
      buildQuestionAnswer(question, {
        q1: chooseOption(single, empty, "o2"),
        q2: { optionIds: [], other: true, text: "Una carpeta temporal" },
      }),
    ).toEqual({
      ok: true,
      answer: {
        kind: "question",
        answers: [
          { questionId: "q1", optionIds: ["o2"] },
          { questionId: "q2", text: "Una carpeta temporal" },
        ],
      },
    });
  });

  it("rejects a question without selection", () => {
    expect(
      buildQuestionAnswer(question, { q1: chooseOption(single, empty, "o1") }),
    ).toEqual({ ok: false, error: "Elige una opción en «Título q2»." });
  });

  it("rejects blank or oversized free text", () => {
    const answer = (text: string) =>
      buildQuestionAnswer(question, {
        q1: { optionIds: [], other: true, text },
        q2: chooseOption(multi, empty, "o1"),
      });
    expect(answer("   ")).toEqual({
      ok: false,
      error: "Escribe tu respuesta en «Título q1».",
    });
    expect(answer("😀".repeat(FREE_TEXT_LIMIT)).ok).toBe(true);
    expect(answer("a".repeat(FREE_TEXT_LIMIT + 1))).toEqual({
      ok: false,
      error: "La respuesta de «Título q1» supera 4000 caracteres.",
    });
  });
});

describe("permissionAnswer", () => {
  it("remembers only an allowed permission that can be remembered", () => {
    expect(permissionAnswer(permission(true), "allow", true)).toEqual({
      kind: "permission",
      decision: "allow",
      remember: true,
    });
    expect(permissionAnswer(permission(true), "deny", true).remember).toBe(
      false,
    );
    expect(permissionAnswer(permission(false), "allow", true).remember).toBe(
      false,
    );
  });
});

import type {
  Permission,
  PermissionAnswer,
  Question,
  QuestionAnswer,
  QuestionItem,
} from "../../api/types";

export const FREE_TEXT_LIMIT = 4000;

export interface QuestionDraft {
  optionIds: string[];
  other: boolean;
  text: string;
}

export type QuestionDrafts = Record<string, QuestionDraft>;

export type BuiltAnswer =
  | { ok: true; answer: QuestionAnswer }
  | { ok: false; error: string };

type ItemAnswer = QuestionAnswer["answers"][number];

const EMPTY_DRAFT: QuestionDraft = { optionIds: [], other: false, text: "" };

export function draftFor(
  drafts: QuestionDrafts,
  questionId: string,
): QuestionDraft {
  return drafts[questionId] ?? EMPTY_DRAFT;
}

export function chooseOption(
  item: QuestionItem,
  draft: QuestionDraft,
  optionId: string,
): QuestionDraft {
  if (!item.multiSelect) {
    return { ...draft, optionIds: [optionId], other: false };
  }
  const selected = draft.optionIds.includes(optionId)
    ? draft.optionIds.filter((id) => id !== optionId)
    : [...draft.optionIds, optionId];
  return {
    ...draft,
    other: false,
    optionIds: item.options
      .map((option) => option.id)
      .filter((id) => selected.includes(id)),
  };
}

export function chooseOther(
  item: QuestionItem,
  draft: QuestionDraft,
): QuestionDraft {
  return {
    ...draft,
    optionIds: [],
    other: item.multiSelect ? !draft.other : true,
  };
}

function answerFor(
  item: QuestionItem,
  draft: QuestionDraft,
): ItemAnswer | string {
  if (draft.other) {
    if (draft.text.trim() === "") {
      return `Escribe tu respuesta en «${item.title}».`;
    }
    if ([...draft.text].length > FREE_TEXT_LIMIT) {
      return `La respuesta de «${item.title}» supera ${FREE_TEXT_LIMIT} caracteres.`;
    }
    return { questionId: item.id, text: draft.text };
  }
  if (draft.optionIds.length === 0) {
    return `Elige una opción en «${item.title}».`;
  }
  return { questionId: item.id, optionIds: draft.optionIds };
}

export function buildQuestionAnswer(
  question: Question,
  drafts: QuestionDrafts,
): BuiltAnswer {
  const answers: ItemAnswer[] = [];
  for (const item of question.questions) {
    const answer = answerFor(item, draftFor(drafts, item.id));
    if (typeof answer === "string") {
      return { ok: false, error: answer };
    }
    answers.push(answer);
  }
  return { ok: true, answer: { kind: "question", answers } };
}

export function permissionAnswer(
  permission: Permission,
  decision: PermissionAnswer["decision"],
  remember: boolean,
): PermissionAnswer {
  return {
    kind: "permission",
    decision,
    remember:
      decision === "allow" && permission.rememberRules.length > 0 && remember,
  };
}

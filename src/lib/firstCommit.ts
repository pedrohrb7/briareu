// The first commit's checks the frontend runs before it asks the core (spec 17.3, rule 70). The core
// is authoritative; these mirror it so the dialog can show a problem next to its field. They return
// error kinds, never copy: the words live with the component that shows them.

import type { ApiError } from "../bindings/ApiError";
import type { FirstCommitBlocker } from "../bindings/FirstCommitBlocker";
import type { FirstCommitFailure } from "../bindings/FirstCommitFailure";
import type { FirstCommitOffer } from "../bindings/FirstCommitOffer";

export type IdentityError =
  /** Nothing left after trimming. */
  | "empty"
  /** A control character, line breaks included. */
  | "control"
  /** `<` or `>`, which would break the author line. */
  | "angle_bracket"
  /** Whitespace inside an email. */
  | "space";

const CONTROL = /\p{Cc}/u;
const WHITESPACE = /\s/u;
const ANGLE = /[<>]/;

function checkText(value: string): IdentityError | null {
  const trimmed = value.trim();
  if (trimmed === "") {
    return "empty";
  }
  if (CONTROL.test(trimmed)) {
    return "control";
  }
  if (ANGLE.test(trimmed)) {
    return "angle_bracket";
  }
  return null;
}

/** The author name: trimmed, not empty, no control character, no `<` or `>`. */
export function checkName(value: string): IdentityError | null {
  return checkText(value);
}

/** The author email: the name's checks, and no whitespace. */
export function checkEmail(value: string): IdentityError | null {
  const error = checkText(value);
  if (error !== null) {
    return error;
  }
  return WHITESPACE.test(value.trim()) ? "space" : null;
}

export interface Identity {
  name: string;
  email: string;
}

export interface IdentityErrors {
  name: IdentityError | null;
  email: IdentityError | null;
}

export function identityErrors(identity: Identity): IdentityErrors {
  return { name: checkName(identity.name), email: checkEmail(identity.email) };
}

export function identityValid(identity: Identity): boolean {
  const errors = identityErrors(identity);
  return errors.name === null && errors.email === null;
}

/** What git gets: the trimmed values. */
export function trimmedIdentity(identity: Identity): Identity {
  return { name: identity.name.trim(), email: identity.email.trim() };
}

/** The offer a `repo_not_git` or `repo_no_commits` refusal carries; `null` when it has none. */
export function offerOf(error: ApiError): FirstCommitOffer | null {
  return error.details?.kind === "first_commit_offer" ? error.details.offer : null;
}

/** Why a `first_commit_blocked` refusal blocked; `null` for any other error. */
export function blockerOf(error: ApiError): FirstCommitBlocker | null {
  return error.details?.kind === "first_commit_blocked" ? error.details.blocker : null;
}

/** What a `first_commit_failed` error reports; `null` for any other error. */
export function failureOf(error: ApiError): FirstCommitFailure | null {
  return error.details?.kind === "first_commit_failed" ? error.details.failure : null;
}

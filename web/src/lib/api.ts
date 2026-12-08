// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { translate } from "../i18n";

/** Error with the server's message (Sovrel returns plain-text reasons for 4xx). */
export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}

async function failure(res: Response): Promise<ApiError> {
  const text = (await res.text().catch(() => "")).trim();
  if (text.startsWith("step_up_required:")) return new ApiError(res.status, translate("error.stepUpNeeded"));
  return new ApiError(res.status, text && text.length < 300 ? text : translate("error.server", { status: res.status }));
}

export async function apiGet<T>(url: string): Promise<T> {
  const res = await fetch(url, { credentials: "same-origin" });
  if (!res.ok) throw await failure(res);
  return (await res.json()) as T;
}

/** What a dangerous action needs before it runs (see crates/core-api/src/mfa.rs). */
export type StepUpLevel = "webauthn" | "any";
type StepUpHandler = (level: StepUpLevel, action: string) => Promise<boolean>;
let stepUpHandler: StepUpHandler | null = null;

/** Set by the step-up dialog: asks the user to confirm with a passkey or code. */
export function setStepUpHandler(handler: StepUpHandler | null) {
  stepUpHandler = handler;
}

const STEP_UP = /^step_up_required:(webauthn|any):([a-z._]*)$/;

/** POST / PUT / DELETE with a JSON body. Resolves to the parsed JSON response, if any.
 *  A `401 step_up_required` opens the confirm dialog and, once confirmed, retries once. */
export async function apiSend<T = unknown>(method: "POST" | "PUT" | "DELETE", url: string, body?: unknown): Promise<T | null> {
  const send = () =>
    fetch(url, {
      method,
      credentials: "same-origin",
      headers: body === undefined ? undefined : { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  let res = await send();
  if (res.status === 401 && stepUpHandler) {
    const m = STEP_UP.exec((await res.clone().text().catch(() => "")).trim());
    if (m) {
      if (!(await stepUpHandler(m[1] as StepUpLevel, m[2]))) throw new ApiError(401, translate("error.notConfirmed"));
      res = await send();
    }
  }
  if (!res.ok) throw await failure(res);
  const text = await res.text();
  return text ? (JSON.parse(text) as T) : null;
}

export const errorMessage = (e: unknown) => (e instanceof Error ? e.message : translate("error.network"));

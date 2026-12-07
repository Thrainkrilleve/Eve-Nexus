// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Passkey and security-key ceremonies. The server (webauthn-rs) sends options with binary
 * fields as base64url strings and expects the browser's answer in the same form.
 */
import { apiSend } from "./api";


const toBuffer = (s: string): ArrayBuffer => {
  const b64 = s.replace(/-/g, "+").replace(/_/g, "/");
  const bin = atob(b64 + "=".repeat((4 - (b64.length % 4)) % 4));
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out.buffer;
};

const toBase64url = (
  buf: ArrayBuffer | null | undefined,
): string | undefined => {
  if (!buf) return undefined;
  const bytes = new Uint8Array(buf);
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
};

const withIds = (list: any[] | undefined) =>
  list?.map((c) => ({ ...c, id: toBuffer(c.id) }));

export const passkeysSupported = () =>
  typeof window !== "undefined" && !!window.PublicKeyCredential;

/** Browser refusals ("cancelled", "timed out") in plain words. */
export function ceremonyMessage(e: unknown): string {
  if (e instanceof DOMException) {
    if (e.name === "NotAllowedError")
      return "Cancelled, or the key didn't answer in time.";
    if (e.name === "InvalidStateError")
      return "That key is already registered on this account.";
    if (e.name === "SecurityError")
      return "The browser refused: Sovrel must be opened at its own address (PUBLIC_URL).";
  }
  return e instanceof Error ? e.message : "Something went wrong";
}

async function create(options: { publicKey: any }) {
  const pk = options.publicKey;
  const cred = (await navigator.credentials.create({
    publicKey: {
      ...pk,
      challenge: toBuffer(pk.challenge),
      user: { ...pk.user, id: toBuffer(pk.user.id) },
      excludeCredentials: withIds(pk.excludeCredentials),
    },
  })) as PublicKeyCredential | null;
  if (!cred) throw new Error("No key answered");
  const r = cred.response as AuthenticatorAttestationResponse;
  return {
    id: cred.id,
    rawId: toBase64url(cred.rawId),
    type: cred.type,
    response: {
      attestationObject: toBase64url(r.attestationObject),
      clientDataJSON: toBase64url(r.clientDataJSON),
      transports:
        typeof r.getTransports === "function" ? r.getTransports() : undefined,
    },
    extensions: cred.getClientExtensionResults(),
  };
}

async function get(options: { publicKey: any }) {
  const pk = options.publicKey;
  const cred = (await navigator.credentials.get({
    publicKey: {
      ...pk,
      challenge: toBuffer(pk.challenge),
      allowCredentials: withIds(pk.allowCredentials),
    },
  })) as PublicKeyCredential | null;
  if (!cred) throw new Error("No key answered");
  const r = cred.response as AuthenticatorAssertionResponse;
  return {
    id: cred.id,
    rawId: toBase64url(cred.rawId),
    type: cred.type,
    response: {
      authenticatorData: toBase64url(r.authenticatorData),
      clientDataJSON: toBase64url(r.clientDataJSON),
      signature: toBase64url(r.signature),
      userHandle: toBase64url(r.userHandle),
    },
    extensions: cred.getClientExtensionResults(),
  };
}

interface Started {
  challenge_id: string;
  options: { publicKey: any };
}

/** Adds a passkey or security key to the signed-in account. */
export async function registerPasskey(name: string) {
  const start = await apiSend<Started>(
    "POST",
    "/api/v1/me/mfa/webauthn/register/start",
    { name },
  );
  if (!start) throw new Error("No answer from Sovrel");
  const credential = await create(start.options);
  await apiSend("POST", "/api/v1/me/mfa/webauthn/register/finish", {
    challenge_id: start.challenge_id,
    credential,
  });
}

/** Proves a passkey for this session (step-up). `action` only labels the audit row. */
export async function provePasskey(action?: string) {
  const start = await apiSend<Started>(
    "POST",
    "/api/v1/me/mfa/verify/webauthn/start",
  );
  if (!start) throw new Error("No answer from Sovrel");
  const credential = await get(start.options);
  await apiSend("POST", "/api/v1/me/mfa/verify/webauthn/finish", {
    challenge_id: start.challenge_id,
    credential,
    action,
  });
}

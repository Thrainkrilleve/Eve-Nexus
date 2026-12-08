// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import {
  Check,
  KeyRound,
  Loader2,
  Plus,
  Smartphone,
  Trash2,
} from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import {
  ceremonyMessage,
  passkeysSupported,
  registerPasskey,
} from "../lib/webauthn";
import { MFA_CHANGED, type MfaStatus } from "../components/StepUp";
import { useMe } from "../lib/me";

const card = "rounded-2xl border border-line bg-surface p-4 space-y-3";
const input =
  "rounded-lg border border-line bg-canvas px-3 py-1.5 text-sm text-slate-100 placeholder:text-slate-500 focus:border-accent focus:outline-none";
const button =
  "inline-flex items-center gap-1.5 rounded-lg border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-accent disabled:opacity-50";
const when = (s: string | null) =>
  s
    ? new Date(s).toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      })
    : "never";

export function Security() {
  const { state: meState } = useMe();
  const me = meState.status === "ready" ? meState.me : null;
  const [status, setStatus] = useState<MfaStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const reload = useCallback(() => {
    apiGet<MfaStatus>("/api/v1/me/mfa")
      .then((s) => {
        setStatus(s);
        window.dispatchEvent(new Event(MFA_CHANGED));
      })
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(reload, [reload]);

  if (error) return <p className="text-sm text-red-300">{error}</p>;
  if (!status)
    return (
      <Loader2 className="mx-auto mt-16 h-5 w-5 animate-spin text-slate-500" />
    );
  const none = status.credentials.length === 0 && !status.totp;
  return (
    <div className="nx-quick mx-auto max-w-3xl space-y-4">
      <header>
        <h1 className="text-xl font-bold text-slate-100">Security</h1>
        <p className="mt-1 text-sm text-slate-400">
          {me?.local ? "A second factor for the local admin account." : "A second factor on top of your EVE sign-in."} Sovrel asks for it again
          before changes that could hurt the whole install, like granting
          superadmin, the tunnel or revoking every ESI grant, and it stays
          confirmed for 5 minutes.
        </p>
      </header>
      {me?.recovery && (
        <p className="rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-2 text-xs text-amber-200">
          You signed in with a recovery code. Add a passkey or a new authenticator app before anything else.
        </p>
      )}
      {none && status.is_superadmin && !me?.local && (
        <p className="rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-2 text-xs text-amber-200">
          {status.required
            ? "Admin actions are refused until you add a passkey or security key."
            : "You're a superadmin with no second factor. Add a passkey or security key now: once MFA is required, admin actions need one."}
        </p>
      )}
      {status.fresh_until && (
        <p className="text-xs text-emerald-300">
          Confirmed with{" "}
          {status.fresh_method === "webauthn"
            ? "a passkey"
            : "an authenticator code"}{" "}
          until {when(status.fresh_until)}.
        </p>
      )}
      <Passkeys status={status} reload={reload} />
      <Authenticator status={status} reload={reload} />
      {status.is_superadmin && !me?.local && <Required status={status} reload={reload} />}
      {me?.local && <RecoveryCodes />}
    </div>
  );
}

function useAction() {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(
    null,
  );
  const run = async (f: () => Promise<string | void>, passkey = false) => {
    setBusy(true);
    setMessage(null);
    try {
      const text = await f();
      if (text) setMessage({ ok: true, text });
    } catch (e) {
      setMessage({
        ok: false,
        text: passkey ? ceremonyMessage(e) : errorMessage(e),
      });
    } finally {
      setBusy(false);
    }
  };
  const view = message && (
    <p
      className={`text-xs ${message.ok ? "text-emerald-300" : "text-red-300"}`}
    >
      {message.text}
    </p>
  );
  return { busy, run, view };
}

function Passkeys({
  status,
  reload,
}: {
  status: MfaStatus;
  reload: () => void;
}) {
  const [name, setName] = useState("");
  const a = useAction();
  const supported = passkeysSupported();
  return (
    <section className={card}>
      <h2 className="flex items-center gap-2 text-sm font-semibold text-slate-200">
        <KeyRound className="h-4 w-4" /> Passkeys and security keys
      </h2>
      <p className="text-xs text-slate-400">
        A YubiKey or other security key, Windows Hello, Touch ID, or a passkey
        in your phone or password manager. The key keeps its secret; Sovrel
        stores only its public half. Needed for the most sensitive actions.
      </p>
      {status.credentials.length > 0 && (
        <ul className="divide-y divide-line/60 text-sm">
          {status.credentials.map((c) => (
            <li key={c.id} className="flex items-center gap-2 py-1.5">
              <span className="flex-1 text-slate-100">{c.name}</span>
              <span className="text-xs text-slate-500">
                added {when(c.created_at)} · last used {when(c.last_used_at)}
              </span>
              <button
                className="text-slate-500 hover:text-red-300"
                aria-label={`Remove ${c.name}`}
                disabled={a.busy}
                onClick={() =>
                  window.confirm(`Remove ${c.name}?`) &&
                  a.run(async () => {
                    await apiSend("DELETE", `/api/v1/me/mfa/webauthn/${c.id}`);
                    reload();
                  })
                }
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            </li>
          ))}
        </ul>
      )}
      {!status.passkeys_available ? (
        <p className="text-xs text-slate-500">
          Passkeys need Sovrel on https (PUBLIC_URL).
        </p>
      ) : !supported ? (
        <p className="text-xs text-slate-500">
          This browser doesn't support passkeys.
        </p>
      ) : (
        <form
          className="flex flex-wrap gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            a.run(async () => {
              await registerPasskey(name.trim());
              setName("");
              reload();
              return "Added.";
            }, true);
          }}
        >
          <input
            className={`${input} min-w-48 flex-1`}
            placeholder="Name it, e.g. YubiKey or Phone"
            maxLength={64}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          <button className={button} disabled={a.busy || !name.trim()}>
            <Plus className="h-3.5 w-3.5" /> Add
          </button>
        </form>
      )}
      {a.view}
    </section>
  );
}

interface TotpSetup {
  secret: string;
  uri: string;
  qr_svg: string;
}

function Authenticator({
  status,
  reload,
}: {
  status: MfaStatus;
  reload: () => void;
}) {
  const [setup, setSetup] = useState<TotpSetup | null>(null);
  const [code, setCode] = useState("");
  const a = useAction();
  return (
    <section className={card}>
      <h2 className="flex items-center gap-2 text-sm font-semibold text-slate-200">
        <Smartphone className="h-4 w-4" /> Authenticator app
      </h2>
      <p className="text-xs text-slate-400">
        A 6-digit code from an app like Aegis, Google Authenticator or
        1Password. Enough for everyday confirmations; the most sensitive actions
        still need a passkey.
      </p>
      {status.totp ? (
        <div className="flex items-center gap-3">
          <span className="flex items-center gap-1 text-sm text-emerald-300">
            <Check className="h-4 w-4" /> Set up
          </span>
          <button
            className={button}
            disabled={a.busy}
            onClick={() =>
              window.confirm("Remove the authenticator app?") &&
              a.run(async () => {
                await apiSend("DELETE", "/api/v1/me/mfa/totp");
                reload();
              })
            }
          >
            <Trash2 className="h-3.5 w-3.5" /> Remove
          </button>
        </div>
      ) : setup ? (
        <div className="space-y-3">
          <p className="text-xs text-slate-300">
            Scan this with the app, or type the key in. It's shown once.
          </p>
          <div className="flex flex-wrap items-center gap-4">
            <img
              src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(setup.qr_svg)}`}
              alt="QR code for the authenticator app"
              className="h-44 w-44 rounded-lg bg-white p-1"
            />
            <code className="break-all rounded bg-canvas px-2 py-1 text-xs text-slate-200">
              {setup.secret.replace(/(.{4})/g, "$1 ").trim()}
            </code>
          </div>
          <form
            className="flex flex-wrap gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              a.run(async () => {
                await apiSend("POST", "/api/v1/me/mfa/totp/confirm", { code });
                setSetup(null);
                setCode("");
                reload();
                return "Authenticator app set up.";
              });
            }}
          >
            <input
              className={`${input} w-32 text-center font-mono tracking-widest`}
              placeholder="123456"
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={7}
              value={code}
              onChange={(e) => setCode(e.target.value)}
              aria-label="Code from the app"
            />
            <button
              className={button}
              disabled={a.busy || code.trim().length < 6}
            >
              Confirm
            </button>
            <button
              type="button"
              className="text-xs text-slate-400 hover:text-slate-200"
              onClick={() =>
                a.run(async () => {
                  await apiSend("DELETE", "/api/v1/me/mfa/totp");
                  setSetup(null);
                })
              }
            >
              Cancel
            </button>
          </form>
        </div>
      ) : (
        <button
          className={button}
          disabled={a.busy}
          onClick={() =>
            a.run(async () => {
              setSetup(
                await apiSend<TotpSetup>("POST", "/api/v1/me/mfa/totp/start"),
              );
            })
          }
        >
          <Plus className="h-3.5 w-3.5" /> Set up
        </button>
      )}
      {a.view}
    </section>
  );
}

function Required({
  status,
  reload,
}: {
  status: MfaStatus;
  reload: () => void;
}) {
  const a = useAction();
  // Turning it on needs a passkey on your own account: some actions accept only a passkey,
  // so with just an authenticator app you'd lock yourself out of them. An app isn't needed.
  const hasPasskey = status.credentials.length > 0;
  return (
    <section className={card}>
      <h2 className="text-sm font-semibold text-slate-200">
        Require MFA for admin actions
      </h2>
      <p className="text-xs text-slate-400">
        Off: admins without a second factor can still do the guarded admin
        actions (superadmins see a reminder). On: anyone without the right
        factor is refused them. Most actions accept either a passkey or an
        authenticator code; the most sensitive (granting superadmin, the tunnel,
        revoking every ESI grant) accept only a passkey or security key. Pilots
        without admin rights aren't affected.
      </p>
      <p className="text-xs text-slate-400">
        To turn it on, your own account needs a passkey or security key. An
        authenticator app is optional. Turn it on once every admin has a factor
        and every superadmin a passkey.
      </p>
      {!status.required && !hasPasskey && (
        <p className="text-xs text-amber-300">
          Add a passkey or security key above first. An authenticator app alone
          isn&apos;t enough, because the most sensitive actions only accept a
          passkey.
        </p>
      )}
      <label className="flex items-center gap-2 text-sm text-slate-200">
        <input
          type="checkbox"
          checked={status.required}
          disabled={a.busy || (!status.required && !hasPasskey)}
          onChange={(e) => {
            const required = e.target.checked;
            a.run(async () => {
              await apiSend("PUT", "/api/v1/admin/mfa/required", { required });
              reload();
            });
          }}
        />
        Required
      </label>
      {a.view}
    </section>
  );
}

/** The local admin account's ten single-use codes. New codes replace every old one. */
function RecoveryCodes() {
  const { busy, run, view } = useAction();
  const [codes, setCodes] = useState<string[] | null>(null);
  return (
    <section className={card}>
      <h2 className="flex items-center gap-2 text-sm font-semibold text-slate-100">
        <KeyRound className="h-4 w-4" /> Recovery codes
      </h2>
      <p className="text-xs text-slate-400">
        Each code signs the local admin account in once, in place of an authenticator code. Making new codes
        cancels every old one. Store them offline, away from the password.
      </p>
      {codes && (
        <ul className="font-mono-tabular grid grid-cols-1 gap-1 rounded-lg border border-line bg-canvas p-3 text-sm text-slate-100 sm:grid-cols-2">
          {codes.map((c) => (
            <li key={c}>{c}</li>
          ))}
        </ul>
      )}
      {view}
      <button
        type="button"
        className={button}
        disabled={busy}
        onClick={() =>
          void run(async () => {
            const next = await apiSend<string[]>("POST", "/api/v1/local-admin/recovery-codes");
            setCodes(next ?? []);
            return "New codes made. They are shown once: write them down now.";
          })
        }
      >
        <Plus className="h-3.5 w-3.5" /> Make new codes
      </button>
    </section>
  );
}

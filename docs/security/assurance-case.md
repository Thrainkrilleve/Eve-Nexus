<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Assurance case

Why we believe Sovrel meets its security requirements, and where the evidence is. It ties
together the [threat model](threat-model.md), the [architecture](../wiki/Architecture.md) and
the [CI checks](ci.md). Update it when one of those changes in a way that affects an argument
below.

## Claim

A Sovrel install, configured as documented, keeps pilots' EVE tokens and private character data
confidential, lets each person do only what their role allows, and keeps a record of access
that an ordinary admin can't erase.

## Security requirements

1. **Confidentiality of secrets.** ESI refresh tokens, the vault key, session tokens, the
   Discord bot token and OIDC secrets can't be read by anyone who doesn't hold them.
2. **Access control.** Every action is allowed only to accounts with the matching permission;
   anything not explicitly allowed is refused.
3. **Integrity of access decisions.** States, Groups and Discord roles change only through the
   rules and the admin actions designed for that, and dangerous changes need a second factor.
4. **Accountability.** Changes to access, and views of other pilots' data, are recorded in an
   audit log the application's database role can't edit or delete.
5. **Compliance.** EVE data is read-only and used under CCP's developer license; Sovrel never
   automates in-game actions.

## Threats and trust boundaries

The threat model lists what is worth stealing and the trust boundaries: browser → edge →
`core-api` → PostgreSQL, plus `core-api` → CCP and Discord. Everything arriving from the
browser is untrusted, forwarding headers are trusted only from configured proxies, and the
database never holds a secret in clear. See [Threat model](threat-model.md#trust-boundaries).

## Arguments

### Secure design principles

| Principle | How Sovrel applies it |
|---|---|
| Economy of mechanism | One program and one database; the job queue is a PostgreSQL table, not another service. |
| Fail-safe defaults | API routes refuse unless the handler grants a named permission. Telemetry, Discord and the tunnel are off until an admin turns them on. Unknown OIDC clients allow only superadmins. |
| Complete mediation | The session and permissions are checked on every request; OIDC authorize, refresh and userinfo re-check State, group and blacklist each time. |
| Least privilege | The API connects to PostgreSQL as a role that doesn't own the tables and can't disable the audit trigger. The container runs as a non-root user. The tunnel connector token is removed from the API process's environment at startup. |
| Separation of privilege | Dangerous admin actions need a fresh second factor (passkey or authenticator code) on top of the session. |
| Open design | The code, threat model and this argument are public; security doesn't rely on secrecy of the design. |
| Least common mechanism | Each cookie has its own path, purpose and key; sealed secrets are bound to their row or purpose so they can't be swapped. |
| Psychological acceptability | Pilots sign in with EVE Online, which they already use; step-up is asked for only on the few dangerous actions. |

### Countering common weaknesses

| Weakness (CWE) | Countermeasure | Evidence |
|---|---|---|
| SQL injection (CWE-89) | SQLx with bound parameters only; no SQL built from strings with user input | Code review; CodeQL |
| Cross-site scripting (CWE-79) | React escapes output; strict Content-Security-Policy (`script-src 'self'`, no inline script) | CSP unit test in `main.rs`; CodeQL |
| Cross-site request forgery (CWE-352) | `SameSite=Lax` session cookie plus a same-origin check on every state-changing request | `session::require_same_origin`; [CSRF and abuse](threat-model.md#csrf-and-abuse) |
| Missing authorization (CWE-862) | Deny-by-default permission checks per handler | CI API scan: every `/api/v1` route must refuse a request without a session |
| Broken authentication (CWE-287) | EVE SSO with PKCE, JWT verified against CCP's keys; 256-bit random session tokens stored only as SHA-256; MFA step-up | [Cookies and tokens](threat-model.md#cookies-and-tokens) |
| Sensitive data exposure (CWE-311, CWE-312) | AES-256-GCM sealing of every stored secret, enforced by a database CHECK constraint | Migration 0004; vault tests |
| Clickjacking (CWE-1021) | `frame-ancestors 'none'` and `X-Frame-Options: DENY` | CSP unit test |
| Server-side request forgery (CWE-918) | Outbound calls only to fixed CCP, Discord and Cloudflare hosts, and admin-configured `https://` URLs | Code review |
| Vulnerable dependencies (CWE-1395) | `Cargo.lock` and `package-lock.json` pinned; cargo-deny advisories, Dependabot, Trivy | [CI checks](ci.md) |
| Hard-coded credentials (CWE-798) | Secrets only from the environment or sealed in the database; gitleaks and GitHub secret scanning | [CI checks](ci.md) |
| Memory safety (CWE-119 family) | Written in Rust; one documented `unsafe` block at startup | `main.rs` |

### Verification

- **Static analysis** on every pull request and push: Clippy with warnings as errors, CodeQL
  for Rust and TypeScript.
- **Dynamic analysis** on every pull request and push: the API scan's unauthenticated sweep of
  every route and Schemathesis fuzzing as a signed-in admin, failing on any server error.
- **Tests**: unit and PostgreSQL integration tests run in CI; security-relevant features
  (sessions, MFA, OIDC, sealing) carry their own tests.
- **Supply chain**: actions pinned by commit SHA, base images pinned by digest, downloaded
  tools checked by checksum, release images signed with cosign and shipped with an SBOM and
  provenance.
- **Review**: a public [threat model](threat-model.md) kept current with each new cookie, token
  or trust boundary, and a private vulnerability reporting process ([SECURITY.md](https://github.com/Thrainkrilleve/Sovrel/blob/main/SECURITY.md)).

## Known limits

The threat model's [known gaps](threat-model.md#known-gaps) are part of this case: they are the
places where the claim depends on how an install is run (MFA required, log shipping, one
instance), or on work not yet built.

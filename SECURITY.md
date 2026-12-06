# Security policy

## Reporting a vulnerability

Do not file a public GitHub issue for a security report.

- Use [GitHub private vulnerability reporting](https://github.com/Thrainkrilleve/Eve-Nexus/security/advisories/new).

Say what you found, how to reproduce it, and the version or commit. Do not include live credentials, tokens, or information about real pilots.

## Supported versions

| Version | Supported |
| --- | --- |
| Latest GitHub release | yes |
| `main` | yes |
| Older releases and other branches | no |

Until the first release, `main` is the supported line.

## Response targets

| Step | Target |
| --- | --- |
| Acknowledgement | 72 hours |
| Triage | 7 days |
| Fix for a critical issue | as soon as we can |

These are targets, not a guarantee. A critical issue is one that exposes tokens, sessions, or private character data, or that lets someone act as another pilot.

## Scope

In scope:

- `core-api`, including the OIDC provider
- the web UI (`web/`)
- the Docker images published for this project
- the OIDC provider

Out of scope:

- CCP, EVE SSO, and ESI themselves
- Misconfiguration of a self-hosted install, such as a world-readable secrets file, a database exposed to the network, or proxy trust set wider than the proxy that is actually in front of Nexus

## Safe harbor

We will not pursue legal action against research that:

- stays limited to this project
- avoids privacy violations, destruction of data, and interruption of someone else's running install
- gives us a reasonable chance to fix the issue before any public write-up
- is not used to harm other players or CCP

A good-faith report that follows this policy is welcome.

## Credit

If you want to be named, we will credit you in the advisory or the fix. Say if you would rather stay anonymous. We will not publish a name you did not agree to.

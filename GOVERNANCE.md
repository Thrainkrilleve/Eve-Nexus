# Governance

Sovrel is a small project with one maintainer today. This page says who decides what, how
decisions are made, and what happens if the maintainer becomes unavailable.

## Roles

| Role | Who | Responsibilities |
|---|---|---|
| **Maintainer** | The account listed in [`.github/CODEOWNERS`](.github/CODEOWNERS) | Sets direction and the [roadmap](docs/ROADMAP.md). Reviews and merges pull requests. Cuts and signs releases. Handles security reports under [SECURITY.md](SECURITY.md) and Code of Conduct reports under [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). Owns the project's accounts and services (listed below). |
| **Contributor** | Anyone who opens an issue or pull request | Follows [CONTRIBUTING.md](CONTRIBUTING.md) and the Code of Conduct. Signs off commits (DCO). |
| **Co-maintainer** | Nobody yet | Has the same access as the maintainer, so the project survives the loss of either. See [Continuity](#continuity). |

Admins who run Sovrel for their alliance are users of the project, not maintainers. They decide
how their own install is configured.

## How decisions are made

- **Day-to-day changes** are proposed as pull requests and merged by the maintainer once the
  required CI checks pass.
- **Larger changes** (new features, data model changes, anything touching security) start as
  an issue or a design note in [`docs/design/`](docs/design/), so the approach can be discussed
  before code is written.
- **Lasting decisions** with trade-offs are recorded in [`docs/decisions/`](docs/decisions/),
  with the context and the reasoning, even when they are later superseded.
- The maintainer has the final say. Disagreement is welcome in issues and pull requests; the
  reasoning behind a decision is written down where the discussion happened.

## Releases

Releases are tagged `vX.Y.Z` from `main` following [Semantic Versioning](https://semver.org/).
The release workflow builds the container image, signs it with cosign and drafts release notes;
the maintainer reviews and publishes them. How to check a release is genuine:
[Verifying a release](docs/wiki/Installation.md#recommended-the-signed-release-image).

## Continuity

The project must be able to carry on if the maintainer is unavailable for good. Today there is
one maintainer, so this is a plan, not yet a guarantee.

**What a successor needs access to:**

| Asset | Where |
|---|---|
| Source repository, issues, releases, security advisories | GitHub |
| Container images | GitHub Container Registry (`ghcr.io`) |
| Documentation site | Cloudflare Pages project `sovrel-docs` |
| Docs and telemetry domains | DNS and Cloudflare Workers |
| Telemetry receiver and its database | Cloudflare Workers and D1 |
| OpenSSF Best Practices entry | bestpractices.dev project 17597 |

**The plan:**

1. The maintainer will appoint a co-maintainer and give them admin access to each asset above,
   so no single person holds the only keys.
2. Until then, nothing about the project depends on private material: the full source, build,
   CI, documentation and release process are in this repository under AGPL-3.0, and the
   container image builds from it. Anyone can continue the project from a fork.
3. Release signing is keyless (cosign with GitHub's OIDC identity), so there is no private
   signing key that could be lost. A new home would sign with its own identity and say so in
   its release notes.
4. If the maintainer is unreachable for 90 days and a co-maintainer exists, the co-maintainer
   takes over the maintainer role and updates this page.

## Changing this document

Changes to this page go through a pull request like any other change, and the maintainer
approves them.

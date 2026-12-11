# Getting Help

## Before you ask

1. Search [Troubleshooting](Troubleshooting.md) for the exact error text.
2. Search the Discord help forum and [GitHub issues](https://github.com/Thrainkrilleve/Sovrel/issues?q=is%3Aissue). Someone may have solved it already.
3. Check <https://status.eveonline.com>. If CCP's SSO or ESI is down, Sovrel can't fix it.

## Ask on Discord

Post in the **#sovrel-help** forum, **one post per problem**, using this template:

```
**What I was doing:**
(e.g. "first install, signing in for the first time")

**What happened:**
(exact error text or a screenshot — see "Never share" below)

**What I expected:**

**Setup:**
- Sovrel version: (shown on Admin → System Health, or the release tag you checked out)
- Image: (signed release image / built on the server)
- OS and Docker: (e.g. Ubuntu 24.04 with Docker Engine, Windows 11 with Docker Desktop)
- In front of Sovrel: (Cloudflare Tunnel / built-in Caddy / my own proxy / nothing)

**System Health:** (screenshot of Admin → System Health, if you can sign in)

**Log:** (the 20–30 lines around the error, see "Sharing logs safely")

**What I've tried:**
```

Pick the tag that fits (see [the forum tags](#discord-help-section-setup)). When it's fixed, reply
with what solved it and add the **solved** tag, so the next person finds the answer.

## Open a GitHub issue

For a bug or a feature request, open an issue on
[GitHub](https://github.com/Thrainkrilleve/Sovrel/issues/new/choose). Fill in the same details as the
Discord template above. Issues are public, so the "Never share" list below applies.

Found a security hole? Don't open an issue. Report it privately as described in the
[security policy](https://github.com/Thrainkrilleve/Sovrel/security/policy).

## Never share

These are **Secrets**. Anyone holding them can impersonate your alliance's application or read
pilots' data:

- The `.env` file, or any line from it
- `VAULT_MASTER_KEYS`
- `EVE_CLIENT_SECRET`
- `POSTGRES_PASSWORD` and `POSTGRES_APP_PASSWORD`
- `CLOUDFLARE_TUNNEL_TOKEN`, the Cloudflare API token, and the `DISCORD_*` secrets
- Cookies (`sovrel_session`), or anything copied from the browser's developer tools
- Database dumps or `esi_tokens` rows

Your **Client ID** and **public URL** are fine to share.

Pasted a secret by mistake? Delete the message, then rotate the secret: regenerate the EVE Secret
Key on developers.eveonline.com, change the database password, or rotate the vault key
([Operations](Operations.md#rotating-the-vault-key)).

## Sharing logs safely

Sovrel never writes secrets or tokens to its log. It does write **character IDs** and **IP
addresses**. For a public channel, replace IPs with `x.x.x.x`.

```bash
docker compose logs --no-color --since 15m sovrel | sed -E 's/[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+/x.x.x.x/g' > sovrel-log.txt
```

On Windows (PowerShell):

```powershell
docker compose logs --no-color --since 15m sovrel | ForEach-Object { $_ -replace '\d+\.\d+\.\d+\.\d+','x.x.x.x' } | Set-Content sovrel-log.txt
```

For more detail, turn on debug logging first ([Operations → Logs](Operations.md#logs)), reproduce
the problem, then collect the log.

## Is it a bug?

| It's probably **configuration** if… | It's probably a **bug** if… |
|---|---|
| It never worked on this install | It worked, then broke after an upgrade with no config change |
| System Health shows a warning | The log shows `ERROR` with a database message, or a crash/panic |
| The error is listed in Troubleshooting | The same steps fail on a clean test install |

Report bugs in the **bug-report** tag, or as a GitHub issue on the Sovrel repository, with the same
template. A crash or panic message is the most useful single thing to include.

## Response expectations

Help is given by volunteers. A clear post with the template filled in gets answered first. For
something urgent ("nobody in the alliance can sign in"), say so in the title and tag **urgent**.

---

## Discord help section setup

For server admins setting up the help area. Suggested layout:

**Category: SOVREL SUPPORT**

| Channel | Type | Who can post | Purpose |
|---|---|---|---|
| `#sovrel-announcements` | Announcement | IT leads | Releases, planned downtime, breaking changes |
| `#sovrel-wiki` | Text, read-only | IT leads | Pinned links to this wiki's pages |
| `#sovrel-help` | **Forum** | Everyone | One post per problem, using the template above |
| `#sovrel-it` | Text, private | IT team | Coordination, and anything that involves secrets |

**Forum tags for `#sovrel-help`** (Forum settings → Tags, and require a tag on new posts):

`install` · `sign-in` · `names-data` · `proxy-network` · `upgrade` · `bug-report` · `question` · `urgent` · `solved`

**Forum settings:**
- *Post guidelines:* paste the template and the "Never share" list.
- *Default layout:* list view; *sort by:* recent activity.
- *Auto-archive:* after 1 week of inactivity.

**Pinned in `#sovrel-wiki`:** links to [Home](Home.md), [Installation](Installation.md),
[Troubleshooting](Troubleshooting.md) and this page. Once the wiki is published (GitHub Wiki or the
Sovrel site), pin the published URLs instead of repository files.

**Roles:** give `@Sovrel IT` the job of triaging `#sovrel-help` daily, adding `solved`, and turning
repeated questions into new Troubleshooting entries.

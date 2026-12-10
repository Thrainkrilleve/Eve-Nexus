<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Recruitment, applications and the HR snapshot

Status: built (December 2026). Code: `crates/core-api/src/recruitment.rs` (recruiting pages,
forms, applications), `crates/core-api/src/hr_snapshot.rs` (the snapshot), the switch-off path
in `scopes.rs`, `web/src/pages/Recruitment.tsx`, `Apply.tsx` and `Applications.tsx`.
Migration 0044. Slice 3 of the [scope model](scope-model.md).

## Goal

A corporation recruits in Sovrel from start to finish: it publishes what it is looking for, a
pilot applies with its questions answered and everything shared, and the corporation's
recruiters decide. Leaders keep what the pilot shared when they applied, even if the pilot
switches a category off afterwards.

## Decisions (2026-12-09)

- **A public recruiting page per corporation.** Its leaders write it: a headline, a text and
  its requirements, and open or close it. Open pages are listed on the sign-in page, before
  anyone signs in, each with an **Apply** button. Holding corps can't recruit.
- **Each corporation writes its own questions.** Short text, long text, or one choice of a
  list, each required or not, at most 30. The pilot answers them when applying.
- **Each corporation's recruiters decide.** An application to a corporation goes to that
  corporation's leaders and to a recruiter group the corporation picks. Global HR
  (`hr.applications.act`) and superadmins see every application.
- **Applying shares everything.** Apply goes through the existing HR sign-in (`hr=1`), which
  asks for every category that isn't Off. The form can be sent without it, but the
  application then says which categories were not shared.

## Recruiting pages

- `recruitment_pages`: one row per corporation page (`org_units`, not a holding corp): open or
  closed, headline (120 characters), text and requirements (4,000 each), recruiter group.
- `GET /api/v1/recruitment` (public, shown at `/join`): the open pages: corporation name and ID (for the logo),
  alliance, headline, text, requirements.
- `GET /api/v1/recruitment/{unit}` (public): one open page and its questions.
- `GET`/`PUT /api/v1/recruitment/{unit}/settings`: the page and its questions, for the
  corporation's leaders (`can_lead`). Every save is audit-logged (`recruitment.page_saved`).
- Questions are stored with the page (`recruitment_questions`). Changing them never changes an
  application already sent: each application keeps the questions as they were asked.

## Applications

- `hr_applications`: who (account and the character they applied as), to which corporation,
  the answers (each with its question's text), the categories not shared at the time, status
  (`new`, `claimed`, `approved`, `rejected`, `withdrawn`), who claimed and decided it and when,
  and a note visible to reviewers only.
- **One open application per account and corporation.** Open means `new` or `claimed`.
- **The pilot** sees their own applications under **Applications → Mine**, with the status, and
  can withdraw an open one. They never see the reviewers' note.
- **Reviewers** (`GET /api/v1/applications`) see the applications to the corporations they
  recruit for, newest first, filtered by status. One application shows the answers, the
  categories not shared and the pilot's characters, with a link to the account overview.
- **Reviewers read the applicant while the application is open.** An applicant is usually not
  in the corporation yet, so the leaders' rank rule alone would show recruiters nothing. While
  an application is `new` or `claimed`, its reviewers may open the applicant's account overview,
  report and HR snapshot (`account::access`, "Application to <corporation>" in the audit log).
  Once it is decided or withdrawn, the usual rules apply again.
- **Deciding** (`POST /api/v1/applications/{id}`): claim, release, approve or reject, with a
  note (`note` saves the note alone). Global HR without `hr.applications.act` only reads. Approve and reject are final; the pilot sees the outcome. Approving gives no State or
  group: membership still comes from the pilot's corporation in EVE, as everywhere in Sovrel.
- Audit log: `application.submitted`, `application.withdrawn`, `application.claimed`,
  `application.released`, `application.approved`, `application.rejected`, `application.noted`.
- **The menu:** pilots find open pages and their own applications under **Recruitment**.
  Reviewers get **Applications** under Management (`hr.recruit` in `/me`, not a real
  permission), where a corporation's leaders also edit its recruiting page. The sign-in page
  links to `/join` when any corporation is recruiting.
- The existing HR queue (`/hr/queue`, accounts in the default State) stays as it is.

## HR snapshot

As the scope model describes, with the application record above:

- When a pilot switches a category off for a character and the account has an application
  that isn't withdrawn, what Sovrel stored for that category is **copied into a snapshot**
  first: readable tables (names resolved), captured at the time of the switch. The stored rows
  are then deleted as today, so the pilot's own view, the background checks and every other
  use stop at once. Nothing new is fetched.
- `hr_snapshots`: character, category, the tables, the latest fetch time (captured on) and the
  switch-off time. At most 5,000 rows per table are kept. Mail keeps headers only, as Sovrel
  never stores mail text. Audit log: `hr.snapshot_frozen`.
- **Who sees it:** the same people who may read that pilot's account overview (`access`,
  including the reviewers of an open application), except the pilot themselves. Each opening is audit-logged as an account view (tab
  `hr_snapshot`). It shows as an **HR snapshot** tab on the account page, labelled "captured
  on <date>, switched off since <date>".
- **Retention:** the background-check report retention (Admin → Background Checks, 180 days by
  default) from the switch-off. Deleting the account or the character deletes it at once.
  Switching the category back on deletes the snapshot: the live data replaces it.
- Without an application, switching off deletes at once, as today.
- The privacy policy says so, and the consent policy version goes from 3 to 4, so pilots
  confirm once more at their next sign-in.

## Not covered yet

- Interviews, messages between recruiter and pilot, and Discord notices for new applications.
- Alliance-level recruiting pages (a corporation recruits; the alliance doesn't).
- Moving an application to another corporation.

<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Custom menus

Status: built 2026-12-10.

An admin sets the organisation's default menu, and each pilot can arrange their own on top of
it. Both can:

- reorder the sections (Personal, Operations, Management, Apps, Admin);
- reorder pages within a section, and move a page or an app to another section;
- hide pages they don't use;
- pin pages and apps to **Favourites**, a section at the top. A pinned entry stays in its own
  section too.

## The rule

**A layout only arranges the menu.** The web app first works out what the pilot may open (their
permissions, Guest lockdown, modules that are off, the apps their access rules allow), then
applies the layout to that. Hiding or moving an entry never grants or removes access, and the
server still checks every request. A hidden page is still found by the search (Ctrl+K) and by
links.

## Which layout applies

1. The pilot's own, if they saved one (**Customize menu** at the bottom of the menu).
2. Otherwise the org's default (Admin → Organisation → **Default menu**).
3. Otherwise Sovrel's built-in menu.

A pilot's own layout replaces the default as a whole; **Use the default menu** deletes it.
Entries a layout doesn't mention (a page added in a later Sovrel version, a new app) appear at
the end of their built-in section, and a section a layout doesn't list goes back to its
built-in place. Entries that no longer exist are ignored.

## Data

- A layout: `{ "sections": [{ "id": "apps", "items": ["app:wormies", "/ops/fleets"] }],
  "hidden": ["/srp"], "favourites": ["/ops/fleets"] }`. Entries are page paths or
  `app:<client_id>`; sections are short ids.
- The default is in `system_config` under `org.menu_layout`, set with
  `PUT /api/v1/admin/org/menu` (needs `admin.org.manage`, audited as `org.menu_changed`).
- A pilot's own is in `account_menu_layouts`, one row per account, through
  `GET/PUT/DELETE /api/v1/me/menu`. It's deleted with the account.
- The server checks a layout's shape: at most 20 sections and 300 entries, each entry once, page
  paths and app ids only (no outside links).

## Not in this change

- Renaming sections or adding new ones.
- Drag and drop. The editor uses up/down buttons and a section picker, which work with a
  keyboard and a screen reader.

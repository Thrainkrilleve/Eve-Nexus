# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only
"""Reads an Alliance Auth install into one export file for Sovrel (docs/design/aa-import.md).

Read only: every query runs in a read-only transaction, nothing is written to Alliance Auth,
and ESI is never called. ESI tokens, passwords, sessions, secrets and mail bodies are never
read.

Two ways to run it, both the same code:

* the plugin (`sovrel_export` in INSTALLED_APPS): Export to Sovrel page, or
  ``python manage.py sovrel_export export.json.gz``;
* no install at all: ``SOVREL_EXPORT_OUT=/tmp/export.json.gz python manage.py shell < exporter.py``.

The file is gzip. Inside: one header line of JSON, a newline, then the body JSON. The header's
``body_sha256`` is the SHA-256 of the body bytes exactly as written.
"""

import gzip
import hashlib
import json
import os
from datetime import datetime, timezone

FORMAT = "sovrel-aa-export"
VERSION = 1

# Sections Sovrel imports now, by the app they come from. Apps not listed are named in the
# header as skipped, so the admin knows what to set up by hand.
EXPORTED_APPS = {
    "allianceauth.authentication",
    "allianceauth.eveonline",
    "allianceauth.groupmanagement",
    "allianceauth.services.modules.discord",
    "securegroups",
}


# Libraries and AA's own plumbing: nothing to import, so not worth naming as skipped.
PLUMBING = {
    "allianceauth", "allianceauth.framework", "allianceauth.admin_status", "allianceauth.services",
    "allianceauth.notifications", "allianceauth.thirdparty.navhelper", "allianceauth.analytics",
    "allianceauth.menu", "allianceauth.custom_css", "allianceauth.crontab", "allianceauth.permissions_tool",
    "django_celery_beat", "django_celery_results", "solo", "django_bootstrap5", "sortedm2m", "esi", "sri",
    "modeltranslation", "oauth2_provider", "eveuniverse", "eve_sde", "package_monitor", "taskmonitor",
    "celeryanalytics", "aa_customizer",
}


def _iso(value):
    return value.astimezone(timezone.utc).isoformat() if value else None


def _perm(p):
    return f"{p.content_type.app_label}.{p.codename}"


def _installed():
    from django.conf import settings

    return [a for a in settings.INSTALLED_APPS if not a.startswith("django.")]


def _version(app):
    try:
        from importlib.metadata import version

        return version(app.split(".")[0].replace("_", "-"))
    except Exception:  # noqa: BLE001 - a missing version is fine
        return None


def _core():
    from django.contrib.auth.models import Group, User
    from allianceauth.authentication.models import (
        CharacterOwnership,
        OwnershipRecord,
        State,
        UserProfile,
    )

    permissions = {}

    def note(perms):
        out = []
        for p in perms:
            code = _perm(p)
            permissions[code] = p.name
            out.append(code)
        return sorted(out)

    try:
        from allianceauth.authentication.models import get_guest_state

        guest = get_guest_state().pk
    except Exception:  # noqa: BLE001
        guest = None

    states = []
    for s in State.objects.all().prefetch_related(
        "member_characters", "member_corporations", "member_alliances", "member_factions", "permissions__content_type"
    ):
        states.append(
            {
                "id": s.pk,
                "name": s.name,
                "priority": s.priority,
                "public": bool(getattr(s, "public", False)),
                "default": s.pk == guest,
                "characters": sorted(c.character_id for c in s.member_characters.all()),
                "corporations": sorted(c.corporation_id for c in s.member_corporations.all()),
                "alliances": sorted(a.alliance_id for a in s.member_alliances.all()),
                "factions": sorted(f.faction_id for f in s.member_factions.all()),
                "permissions": note(s.permissions.all()),
            }
        )

    profiles = {
        p.user_id: p
        for p in UserProfile.objects.select_related("main_character", "state")
    }
    users = []
    for u in User.objects.all().order_by("pk"):
        p = profiles.get(u.pk)
        users.append(
            {
                "id": u.pk,
                "username": u.username,
                "is_active": u.is_active,
                "is_superuser": u.is_superuser,
                "date_joined": _iso(u.date_joined),
                "last_login": _iso(u.last_login),
                "main_character_id": p.main_character.character_id if p and p.main_character else None,
                "state": p.state.name if p and p.state else None,
            }
        )

    characters = []
    for o in CharacterOwnership.objects.select_related("character"):
        c = o.character
        characters.append(
            {
                "character_id": c.character_id,
                "name": c.character_name,
                "corporation_id": c.corporation_id,
                "corporation_name": c.corporation_name,
                "corporation_ticker": c.corporation_ticker,
                "alliance_id": c.alliance_id,
                "alliance_name": c.alliance_name,
                "faction_id": c.faction_id,
                "owner_hash": o.owner_hash,
                "user_id": o.user_id,
            }
        )

    records = [
        {
            "character_id": r.character.character_id,
            "owner_hash": r.owner_hash,
            "user_id": r.user_id,
            "created": _iso(r.created),
        }
        for r in OwnershipRecord.objects.select_related("character")
    ]

    groups, memberships, requests = [], [], []
    try:
        from allianceauth.groupmanagement.models import GroupRequest
    except Exception:  # noqa: BLE001
        GroupRequest = None
    for g in Group.objects.all().select_related("authgroup").prefetch_related("permissions__content_type"):
        ag = getattr(g, "authgroup", None)
        groups.append(
            {
                "id": g.pk,
                "name": g.name,
                "description": (ag.description or "") if ag else "",
                "internal": bool(ag and ag.internal),
                "hidden": bool(ag and ag.hidden),
                "open": bool(ag and ag.open),
                "public": bool(ag and ag.public),
                "restricted": bool(ag and getattr(ag, "restricted", False)),
                "states": sorted(s.name for s in ag.states.all()) if ag else [],
                "leaders": sorted(u.pk for u in ag.group_leaders.all()) if ag else [],
                "leader_groups": sorted(x.pk for x in ag.group_leader_groups.all()) if ag else [],
                "permissions": note(g.permissions.all()),
            }
        )
    for user_id, group_id in User.groups.through.objects.values_list("user_id", "group_id"):
        memberships.append({"user_id": user_id, "group_id": group_id})
    if GroupRequest is not None:
        for r in GroupRequest.objects.all():
            requests.append({"user_id": r.user_id, "group_id": r.group_id, "leave": bool(r.leave_request)})

    return {
        "users": users,
        "characters": characters,
        "ownership_records": records,
        "states": states,
        "groups": groups,
        "group_memberships": memberships,
        "group_requests": requests,
        "permissions": permissions,
    }


def _discord():
    try:
        from allianceauth.services.modules.discord.models import DiscordUser
    except Exception:  # noqa: BLE001
        return []
    return [
        {"user_id": d.user_id, "uid": d.uid, "username": getattr(d, "username", None)}
        for d in DiscordUser.objects.all()
    ]


# Related models a smart filter may point at, and the EVE (or AA) ID to export for each.
_REF = {
    "EveCorporationInfo": "corporation_id",
    "EveAllianceInfo": "alliance_id",
    "EveFactionInfo": "faction_id",
    "Group": "pk",
    "SmartFilter": "pk",
}


_NAME = {
    "EveCorporationInfo": ("corporation", "corporation_name"),
    "EveAllianceInfo": ("alliance", "alliance_name"),
    "EveFactionInfo": ("faction", "faction_name"),
}


def _ref(obj, names=None):
    if obj is None:
        return None
    kind = type(obj).__name__
    value = getattr(obj, _REF[kind], None)
    if names is not None and kind in _NAME and value is not None:
        category, attr = _NAME[kind]
        names[str(value)] = {"category": category, "name": getattr(obj, attr, None)}
    return value


def _filter_fields(obj, names):
    """A smart filter's settings: plain fields as they are, links as IDs, nothing else."""
    out = {}
    for f in obj._meta.get_fields():
        if f.auto_created and not f.concrete:
            continue
        rel = getattr(f, "related_model", None)
        if f.many_to_many:
            if rel is not None and rel.__name__ in _REF:
                out[f.name] = [_ref(o, names) for o in getattr(obj, f.name).all()]
        elif f.is_relation:
            if rel is not None and rel.__name__ in _REF:
                out[f.name] = _ref(getattr(obj, f.name, None), names)
        elif f.concrete:
            value = getattr(obj, f.attname, None)
            out[f.name] = value.isoformat() if hasattr(value, "isoformat") else value
    return out


def _smart_groups():
    """Secure Groups: which groups are smart, their filters and grace settings."""
    try:
        from securegroups.models import SmartFilter, SmartGroup
    except Exception:  # noqa: BLE001
        return {}
    filters = []
    names = {}
    for sf in SmartFilter.objects.select_related("content_type"):
        obj = sf.filter_object
        filters.append({
            "id": sf.pk,
            "app": sf.content_type.app_label,
            "model": sf.content_type.model,
            "grace_period": sf.grace_period,
            "fields": _filter_fields(obj, names) if obj is not None else None,
        })
    groups = [
        {
            "group_id": g.group_id,
            "description": g.description,
            "auto_group": g.auto_group,
            "enabled": g.enabled,
            "can_grace": g.can_grace,
            "filters": [f.pk for f in g.filters.all()],
        }
        for g in SmartGroup.objects.all()
    ]
    return {"smart_groups": groups, "smart_filters": filters, "smart_filter_names": names}


def build():
    """Reads everything in one read-only transaction. Returns (header, body bytes)."""
    import django
    from django.db import connection, transaction

    if connection.vendor == "mysql":
        with connection.cursor() as cur:
            cur.execute("SET SESSION TRANSACTION READ ONLY")
    try:
        with transaction.atomic():
            if connection.vendor == "postgresql":
                with connection.cursor() as cur:
                    cur.execute("SET TRANSACTION READ ONLY")
            body = _core()
            installed = _installed()
            if "allianceauth.services.modules.discord" in installed:
                body["discord"] = _discord()
            if "securegroups" in installed:
                body.update(_smart_groups())
    finally:
        if connection.vendor == "mysql":
            with connection.cursor() as cur:
                cur.execute("SET SESSION TRANSACTION READ WRITE")

    import allianceauth

    raw = json.dumps(body, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    header = {
        "format": FORMAT,
        "version": VERSION,
        "exported_at": datetime.now(timezone.utc).isoformat(),
        "allianceauth": getattr(allianceauth, "__version__", None),
        "django": django.get_version(),
        "exported": sorted(a for a in installed if a in EXPORTED_APPS),
        "skipped": sorted(
            a
            for a in installed
            if a not in EXPORTED_APPS and a not in PLUMBING and not a.startswith("allianceauth.theme")
        ),
        "counts": {k: len(v) for k, v in body.items() if k != "smart_filter_names"},
        "body_sha256": hashlib.sha256(raw).hexdigest(),
    }
    return header, raw


def write(path_or_file):
    header, raw = build()
    data = json.dumps(header, separators=(",", ":")).encode("utf-8") + b"\n" + raw
    if hasattr(path_or_file, "write"):
        path_or_file.write(gzip.compress(data))
    else:
        with open(path_or_file, "wb") as f:
            f.write(gzip.compress(data))
    return header


# `python manage.py shell < exporter.py` with SOVREL_EXPORT_OUT set.
if os.environ.get("SOVREL_EXPORT_OUT"):
    _h = write(os.environ["SOVREL_EXPORT_OUT"])
    print(json.dumps({k: _h[k] for k in ("allianceauth", "counts", "skipped")}, indent=1))

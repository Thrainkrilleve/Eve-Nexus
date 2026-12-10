# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only
import io
from datetime import datetime, timezone

from django.contrib.auth.decorators import login_required, user_passes_test
from django.http import HttpResponse
from django.shortcuts import render
from django.views.decorators.http import require_POST

from . import exporter

superuser = user_passes_test(lambda u: u.is_superuser)


@login_required
@superuser
def index(request):
    return render(request, "sovrel_export/index.html", {"exported": sorted(exporter.EXPORTED_APPS)})


@login_required
@superuser
@require_POST
def download(request):
    buf = io.BytesIO()
    exporter.write(buf)
    stamp = datetime.now(timezone.utc).strftime("%Y%m%d-%H%M")
    response = HttpResponse(buf.getvalue(), content_type="application/gzip")
    response["Content-Disposition"] = f'attachment; filename="sovrel-aa-export-{stamp}.json.gz"'
    response["Cache-Control"] = "no-store"
    return response

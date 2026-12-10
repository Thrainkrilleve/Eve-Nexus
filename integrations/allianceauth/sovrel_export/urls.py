# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only
from django.urls import path

from . import views

app_name = "sovrel_export"

urlpatterns = [
    path("", views.index, name="index"),
    path("download/", views.download, name="download"),
]

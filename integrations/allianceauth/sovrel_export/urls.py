# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: MIT
from django.urls import path

from . import views

app_name = "sovrel_export"

urlpatterns = [
    path("", views.index, name="index"),
    path("download/", views.download, name="download"),
]

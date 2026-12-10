# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only
from django.core.management.base import BaseCommand

from ... import exporter


class Command(BaseCommand):
    help = "Writes an export file for Sovrel's Admin → Import. Reads only."

    def add_arguments(self, parser):
        parser.add_argument("path", help="Where to write the export, e.g. export.json.gz")

    def handle(self, *args, **options):
        header = exporter.write(options["path"])
        self.stdout.write(f"Wrote {options['path']}: " + ", ".join(f"{k} {v}" for k, v in header["counts"].items()))

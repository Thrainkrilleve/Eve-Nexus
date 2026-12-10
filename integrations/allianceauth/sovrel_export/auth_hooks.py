# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only
from allianceauth import hooks
from allianceauth.menu.hooks import MenuItemHook
from allianceauth.services.hooks import UrlHook

from . import urls


class ExportMenu(MenuItemHook):
    def __init__(self) -> None:
        MenuItemHook.__init__(self, "Export to Sovrel", "fa-solid fa-file-export", "sovrel_export:index", navactive=["sovrel_export:"])

    def render(self, request) -> str:
        # Superusers only: the export holds every account and group.
        return MenuItemHook.render(self, request) if request.user.is_superuser else ""


@hooks.register("menu_item_hook")
def register_menu() -> ExportMenu:
    return ExportMenu()


@hooks.register("url_hook")
def register_url() -> UrlHook:
    return UrlHook(urls, "sovrel_export", r"^sovrel-export/")

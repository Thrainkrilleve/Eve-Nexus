<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: MIT -->

# aa-sovrel-export

Exports an Alliance Auth install into one file for Sovrel's **Admin → Import**
([design](../../docs/design/aa-import.md)).

It only reads: no models, no migrations, no Celery tasks, no ESI calls, and every query runs in a
read-only transaction. The file never holds ESI tokens, passwords, sessions, secrets or mail
bodies. It does hold character names, owner hashes and Discord IDs, so keep it private and
delete it once imported.

This is not an Alliance Auth project and isn't supported by the Alliance Auth team. For help,
use [Sovrel's issues](https://github.com/Thrainkrilleve/Sovrel/issues).

## Without installing anything

Copy `sovrel_export/exporter.py` to the Alliance Auth server and run it through AA's shell. In
the AA Docker setup:

```sh
docker cp exporter.py allianceauth_gunicorn:/tmp/exporter.py
docker exec -e SOVREL_EXPORT_OUT=/tmp/export.json.gz allianceauth_gunicorn \
  sh -c "cd /home/allianceauth/myauth && python manage.py shell < /tmp/exporter.py"
docker cp allianceauth_gunicorn:/tmp/export.json.gz .
docker exec allianceauth_gunicorn rm -f /tmp/exporter.py /tmp/export.json.gz
```

## As an Alliance Auth app

```sh
pip install "aa-sovrel-export @ git+https://github.com/Thrainkrilleve/Sovrel#subdirectory=integrations/allianceauth"
```

Add `"sovrel_export",` to `INSTALLED_APPS` in `local.py` and restart AA. There is nothing to
migrate. Superusers get **Export to Sovrel** in the menu, and there is a command:

```sh
python manage.py sovrel_export export.json.gz
```

The **Download export** button builds the whole file while the browser waits. On a large install
(a few thousand users or more) that can run past the web server's timeout; use the command
instead.

Remove it the same way: take it out of `INSTALLED_APPS`, restart, `pip uninstall aa-sovrel-export`.

## License

MIT, unlike the rest of Sovrel (AGPL-3.0-only): this app runs inside Alliance Auth, next to
plugins under many licenses, and MIT fits beside all of them. See [LICENSE](LICENSE).

<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Übersetzung von translating.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an translating.md bitte hier nachziehen. -->

# Sovrel übersetzen

Danke, dass du hilfst, Sovrel zu übersetzen. Diese Seite wird Übersetzern auch in Weblate
angezeigt. Wie Sprachen unter der Haube funktionieren, steht in der
[Design-Notiz](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/design/i18n.md).

## Übersetzungen einreichen

- Übersetze in [Weblate](https://weblate.thrainkrill.space/engage/sovrel/). Deine Arbeit wird
  sofort gespeichert; du brauchst kein Git.
- Zu jedem Text zeigt Weblate unter „Automatic suggestions“ maschinelle Vorschläge von DeepL und
  LibreTranslate. Behandle sie als grobe Entwürfe: lies einen, korrigiere ihn und speichere dann.
  EVE-Begriffe sind oft falsch, und LibreTranslate wechselt manchmal zum förmlichen „Sie“/„vous“.
- Halte den Ton kurz, freundlich und locker, wie im Englischen. Auf Deutsch nutze „du“, auf
  Französisch „tu“, wo es natürlich klingt.
- Lass `{{placeholders}}` genau so, wie sie sind, mit den Klammern. Du darfst sie innerhalb des
  Satzes verschieben. Weblate warnt dich, wenn einer fehlt.
- Pluralformen: Fülle jede Form aus, die Weblate für deine Sprache zeigt. Russisch hat zum
  Beispiel one, few, many und other.
- Nicht übersetzen:
    - Namen aus dem Spiel: Schiffe, Strukturen (Fortizar, Keepstar), Systeme und Regionen
    - EVE-Zeiten wie `2026-12-10 14:30` und Eingaben wie `1d 4h 30m`
    - `@here`, `@everyone` und Berechtigungscodes wie `org.lead`
- Für EVE-Begriffe (reinforced, hull timer, cyno, SRP) nimm, was Spieler in deiner Sprache im
  Spiel und im Voice tatsächlich sagen. Trag sie ins Glossar ein, damit alle dieselben Wörter
  verwenden.
- Für Discord-Buttons und -Menüs nimm Discords eigene Wörter in deiner Sprache.

Du kannst Übersetzungen auch als Pull Request auf GitHub schicken: siehe
[Eine Sprache hinzufügen](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/design/i18n.md#adding-a-language).

## Prüfung

- Ein Muttersprachler prüft jede Sprache, bevor sie im Sprachmenü von Sovrel erscheint.
- Texte, die als „Needs editing“ markiert sind, werden Piloten nicht angezeigt, bis jemand sie
  korrigiert.
- Prüfer ändern vielleicht deine Formulierung, damit Begriffe in der ganzen App einheitlich
  bleiben. Das ist normal, kein Urteil über dich.

## Probleme mit dem englischen Text

- Wenn ein englischer Text unklar, falsch oder kaum gut zu übersetzen ist, hinterlasse in
  Weblate einen Kommentar dazu und wähle „Source string issue“.
- Für größere Probleme eröffne ein [Issue auf GitHub](https://github.com/Thrainkrilleve/Sovrel/issues).

## Testen und Releases

- Weblate schickt Übersetzungen als Pull Request an das Sovrel-Repository. Sie erscheinen im
  nächsten Sovrel-Release, sobald dieser Pull Request gemergt ist.
- Eine neue Sprache kommt ins Sprachmenü, sobald die Menüs, der Anmeldebildschirm und das
  Timer-Board übersetzt und geprüft sind.
- Um deinen Text im Zusammenhang zu sehen, frag im [Sovrel-Discord](https://discord.gg/SpJGhxCha2)
  nach einem Blick auf eine Testinstallation.

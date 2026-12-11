<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Übersetzung von index.md. Bei Änderungen an index.md bitte hier nachziehen. -->

# Sovrel

Ein Ort, um deine EVE-Online-Corporation, -Allianz oder -Koalition zu führen. Piloten melden
sich mit EVE Online an; Leiter sehen ihre Mitglieder; Admins legen auf übersichtlichen Seiten
fest, wer hineinkommt und was er tun darf. Du betreibst es selbst, auf jedem Rechner mit Docker.
Es ist kostenlos und quelloffen.

![Die Startseite von Sovrel](screenshots/home-page.png)

## Was du bekommst

**Für Piloten**

- Melde dich mit EVE Online an. Sovrel sieht dein EVE-Passwort nie.
- Verknüpfe deine Twinks und sieh sie an einem Ort, mit automatisch geladenen Daten.
- Du entscheidest pro Charakter, was du teilst, und kannst alles jederzeit abschalten.

**Für Leiter**

- Sieh, wer in deiner Corporation oder Allianz ist und wer noch nicht richtig eingerichtet ist.
- Sieh, was deine Mitglieder fliegen können, was sie besitzen und wohin ihre ISK fließen.
- Leiter sehen nur ihre eigenen Mitglieder, und jeder Blick wird protokolliert.

**Für Admins**

- Lege fest, wer hineinkommt, was er tun darf, Gruppen, Discord-Rollen und verbundene Apps,
  auf übersichtlichen Seiten statt in einem Admin-Panel.
- Discord-Rollen und Spitznamen aktualisieren sich von selbst. Wer geht, verliert den Zugang
  automatisch.
- Deine anderen Werkzeuge (Wikis, Flottentracker) können Sovrel als Anmeldung nutzen und die
  Charaktere und Gruppen eines Piloten über die [Lese-API](wiki/Connecting-Apps.md#read-what-the-pilot-shares) abrufen.

**Auf Sicherheit gebaut**

- EVE-Anmeldungen werden verschlüsselt gespeichert.
- Admin-Rechte können einen zweiten Schritt verlangen: einen Passkey, Sicherheitsschlüssel oder
  eine Authenticator-App.
- Ein Not-Aus sperrt alles, wenn etwas schiefgeht.
- Releases sind signiert. Siehe das [Bedrohungsmodell](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md).

## Wo du anfängst

| Ich möchte… | Lies |
|---|---|
| Sovrel installieren | [Installation](wiki/Installation.md) (prüfe zuerst die [Voraussetzungen](wiki/Requirements.md)) |
| Sovrel betreiben, aktualisieren oder sichern | [Betrieb](wiki/Operations.md) |
| Erfahren, was Piloten, Leiter und Admins tun können | [Sovrel benutzen](wiki/Using-Sovrel.md) |
| Etwas reparieren | [Fehlerbehebung](wiki/Troubleshooting.md), dann [Hilfe bekommen](wiki/Getting-Help.md) |
| Eine andere App mit Sovrel verbinden | [Apps anbinden](wiki/Connecting-Apps.md) |
| Ein Add-on schreiben | [Add-ons schreiben](wiki/Writing-Add-ons.md) |
| Prüfen, wie Sovrel Daten schützt | [Bedrohungsmodell](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md) |

Quellcode und Releases liegen auf [GitHub](https://github.com/Thrainkrilleve/Sovrel).
Sovrel steht unter der GNU Affero General Public License v3.0.

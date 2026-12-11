<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Übersetzung von Using-Sovrel.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Using-Sovrel.md bitte hier nachziehen. -->

# Sovrel benutzen

Was Piloten, Leiter und Admins in Sovrel tun und wo sie es finden. Die Admin-Seiten werden unter
[Betrieb](Operations.md) ausführlicher behandelt.

> Jeder Screenshot hier zeigt eine erfundene Allianz, Ashen Meridian, mit erfundenen Piloten.

## Für Piloten

### Anmelden und Twinks verknüpfen

1. Öffne das Sovrel deiner Organisation und wähle **Sign in with EVE Online**. Es gibt kein
   eigenes Passwort, und Sovrel sieht nie dein EVE-Passwort.
2. Lies die Seite, die erklärt, was Sovrel bei EVE anfragen wird, und melde dich dann auf der
   Seite von EVE an.
3. Um einen Twink hinzuzufügen, nutze **+ Link Alt Character** unter **Charaktere & Tokens** und
   melde dich mit diesem Charakter an.
4. Um festzulegen, welcher Charakter dein Main ist, nutze **Make main** unter
   **Charaktere & Tokens**. Den Namen deines Mains sehen die Leiter, und Discord zeigt ihn an.

Dein Startbildschirm zeigt deinen Main, deine Twinks und ob alles synchron ist.

![Übersicht](../screenshots/command-overview.png)

### Wählen, was du teilst

Jeder Charakter hat unter **Charaktere & Tokens** eigene Schalter: Skills, Wallet, Assets, Mails
und so weiter.

- Schaltest du einen aus, entfernt Sovrel diese Daten sofort und prüft sie nicht mehr neu.
- Leiter sehen, dass etwas ausgeschaltet ist, aber nie die Daten.
- Eine Seite, die eine Kategorie braucht, die du nicht teilst, fragt beim ersten Öffnen danach.

![Charaktere & Tokens](../screenshots/characters.png)

### Die Seiten deiner Corporation und Allianz lesen

**Startseiten** hat eine Seite für jede Corporation, Allianz und Koalition, zu der du gehörst,
mit Neuigkeiten ihrer Leiter, wer die Leiter sind, und einem kurzen Abschnitt über sie. Du siehst
nur deine eigenen.

![Die Startseite einer Allianz](../screenshots/home-page.png)

### Gruppen beitreten

Öffne **Gruppen & SIGs**, um Flotten-, Capital-, Industrie- oder anderen Interessengruppen
beizutreten. Offene Gruppen lassen dich direkt hinein; bei anderen muss ein Manager dich
bestätigen. Manche Gruppen nehmen dich von selbst auf, wenn du ihre Regeln erfüllst. Eine Gruppe
kann eine Discord-Rolle mitbringen.

![Gruppen & SIGs](../screenshots/groups.png)

### Discord und deine anderen Tools verknüpfen

- **Link Discord** unter **Verbundene Dienste** verknüpft dein Discord-Konto und fügt dich dem
  Server hinzu. Deine Rollen folgen deinem State und deinen Gruppen, und dein Nickname wird auf
  den Namen deines Mains gesetzt.
- Tools, die sich mit Sovrel anmelden, öffnest du aus dem Bereich **Apps** im Menü. Beim ersten
  Mal siehst du, was das Tool anfragt. **Verbundene Dienste** listet jedes Tool und Add-on, das
  du erlaubt hast, und welchen EVE-Zugriff es sich geliehen hat. **Revoke** oder
  **Stop lending** schneidet eines sofort ab.

### Dich bei einer Corporation bewerben

**Rekrutierung** listet die Corporations, die rekrutieren. Wähle eine, beantworte ihre Fragen und
schick die Bewerbung ab. Für die Bewerbung wirst du gebeten, jede Kategorie für die Prüfung des
Recruiters zu teilen; sobald HR fertig ist, kannst du Kategorien wieder ausschalten.

### Operationen

Jeder dieser Punkte erscheint nur, wenn deine Organisation ihn eingeschaltet hat:

- **Timer-Board:** anstehende Struktur-Timer deiner Corporation, Allianz oder Koalition.
- **Flotten & PAPs:** öffne den PAP-Link, den dein FC postet, und hak an, welche deiner
  Charaktere dabei waren.
- **Doktrinen:** sieh, welche Doktrin-Fits jeder deiner Charaktere fliegen kann, und speichere
  ein Fit in deine Fittings im Spiel.
- **Mein SRP:** beantrage einen Verlust erstattet, oder füge den Killmail-Link ein.
- **Buyback:** füge deine Items ein, um ein Angebot zu bekommen, und erstelle dann im Spiel den
  Item-Exchange-Vertrag.

## Für Leiter

CEOs und Direktoren werden aus dem Spiel erkannt. Admins können außerdem eine Gruppe zu den
Leitern einer Corporation, Allianz oder Koalition machen.

### Prüfen, wer eingerichtet ist

**Mitglieder** listet jeden Piloten, dessen Main in deiner Einheit ist, wie viele aus jeder
Corporation registriert sind und wer Aufmerksamkeit braucht: Tokens, die nicht mehr
funktionieren, fehlende Berechtigungen, ausgeschaltete Daten oder kein verknüpftes Discord.
**Export CSV** lädt es als Tabelle herunter.

![Mitglieder & Compliance](../screenshots/members.png)

### Das Konto eines Mitglieds ansehen

Öffne ein Mitglied unter **Mitglieder**, um sein ganzes Konto zu sehen: jeden Charakter,
Skillpunkte, Wallets, was ihm gehört und welche Schiffe es hat.

![Kontoübersicht](../screenshots/account-overview.png)

| Tab | Was du siehst |
| --- | --- |
| **Skills** | Skillpunkte nach Gruppe und wohin die Queue geht. Wähle einen Skill, um zu sehen, was er braucht, wozu er führt und welche Schiffe er freischaltet |
| **Clones** | Jump Clones und ihre Implantate |
| **Assets** | Alles, was ihm gehört, Station für Station, mit geöffneten Schiffen und Containern und einem geschätzten Wert |
| **Wallet** | Kontostände, woher ISK kam und wohin sie ging (nach Art, nach Tag und nach Gegenpartei), das Journal und Markttransaktionen |
| **Market** | Offene Orders und abgeschlossene der letzten 90 Tage |
| **Contracts** | Ausgestellte oder erhaltene Verträge |
| **Mail** | Die Kopfzeilen seiner Mails. Das Öffnen einer Mail liest sie aus EVE, und jedes Öffnen wird protokolliert |
| **Notifications** | Strukturalarme, Kriegserklärungen, Bewerbungen bei Corporations und der Rest |
| **Contacts** | Kontakte und Standings, und NPC-Standings |
| **Kills** | Kills und Verluste, mit ihrem jeweiligen Wert |
| **History** | In welchen Corporations jeder Charakter war, und wie lange |

![Skills](../screenshots/account-skills.png)

![Woher ISK kam und wohin sie ging](../screenshots/account-wallet.png)

Was es für den Piloten fair hält:

- Du siehst nur Mitglieder der Einheiten, die du leitest.
- Alles, was ein Pilot ausgeschaltet hat, bleibt vor dir verborgen.
- Jedes Konto, das du öffnest, und jede Mail, die du liest, wird ins Audit-Log geschrieben.

### Die Wallet deiner Corporation verbinden

Verbinde unter **Corp-Wallets** deine Corporation einmal, indem du dich mit einem Direktor oder
Accountant anmeldest. Dann siehst du, woher die ISK der Corporation kommen und wohin sie gehen,
Division für Division. Seiten von Allianz und Koalition rechnen alle verbundenen Corporations
zusammen. Verbinden und Trennen werden protokolliert.

![Wallets der Corporation](../screenshots/corp-wallets.png)

### Neuigkeiten posten

Unter **Startseiten** können die Leiter einer Einheit ihren Info-Text bearbeiten und Updates
posten, in Markdown mit Vorschau.

## Für Admins

Jeder dieser Punkte hat einen eigenen Abschnitt unter [Betrieb](Operations.md).

### Deine Organisation einrichten

**Admin → Organisation** enthält deine Koalition, ihre Allianzen und deren Corporations, die
Leitungsgruppe für jede, welche Arten von Daten Sovrel bei Piloten anfragt und welche Module an
sind.

![Organisation](../screenshots/organisation.png)

### Entscheiden, wer hineinkommt

Unter **Admin → Zugriffskontrolle**:

- **States** entscheiden, was jemand ist. Zum Beispiel ist jeder, dessen Main in deiner Allianz
  ist, ein „Member“, und alle anderen sind „Guest“. Jeder State hat eigene Berechtigungen und
  eine eigene Discord-Rolle.
- **Gruppen** fügen Zugriff obendrauf hinzu, und eigene Discord-Rollen. Eine Gruppe kann Regeln
  folgen, sodass Piloten ihr von selbst beitreten und sie verlassen.

Piloten werden jede Stunde neu geprüft, sodass jemand, der deine Corporation verlässt, den
Zugriff verliert, ohne dass jemand etwas tun muss. Siehe
[Zugriffskontrolle](Operations.md#access-control).

### Benutzer verwalten

**Admin → Benutzer** findet jedes Konto über jeden seiner Charaktere. Von dort kannst du den Main
ändern, Gruppen hinzufügen oder entfernen, den State neu prüfen oder das Konto überall abmelden.

![Benutzer](../screenshots/users.png)

### Admin-Rechte schützen

Füge unter **Sicherheit** einen Passkey, Sicherheitsschlüssel oder eine Authenticator-App zu
deinem Konto hinzu. Sovrel fragt erneut danach, bevor etwas Gefährliches passiert, zum Beispiel
jemanden zum Superadmin machen, einen Piloten auf die Sperrliste setzen oder den Tunnel ändern.
Du kannst es für jeden Admin verpflichtend machen. Siehe
[Admin-MFA](Operations.md#admin-mfa-passkeys-and-authenticator-app).

### Deine anderen Tools mit Sovrel anmelden lassen

Registriere ein Wiki, einen Mapper oder ein anderes Tool unter **Admin → OIDC-Clients**, und
Piloten melden sich dort mit Sovrel an. Sovrel prüft jedes Mal ihren State und ihre Gruppen.
Siehe [Apps anbinden](Connecting-Apps.md).

### Add-ons installieren

**Admin → Add-ons** installiert Add-ons aus einer signierten Paketdatei oder von einer
https-Adresse. Jedes läuft abgeschottet vom Rest von Sovrel und bekommt nur, was sein
Installationsbildschirm auflistet und du genehmigst. Siehe [Add-ons](Operations.md#add-ons),
oder [Add-ons schreiben](Writing-Add-ons.md), um selbst eines zu bauen.

### Von Alliance Auth umziehen

**Admin → Import** übernimmt einen Export aus Alliance Auth: Konten, Charaktere, States, Gruppen
und ihre Mitglieder, Gruppenanfragen, Discord-Verknüpfungen und Smart Groups. Daten aus den
anderen Apps von Alliance Auth kommen noch nicht mit. Siehe
[Import aus Alliance Auth](Operations.md#importing-from-alliance-auth).

### Online bringen

**Admin → Tunnel** richtet aus deiner Domain und einem Cloudflare-Token einen Cloudflare Tunnel
ein: HTTPS, ohne Ports in deinem Netzwerk zu öffnen.

![Tunnel](../screenshots/tunnel.png)

### Im Notfall

**Admin → Notfall** kappt in einem Schritt jede EVE-Verbindung, die Sovrel hält, meldet alle aus
Sovrel und den Tools ab, die sich damit anmelden, und kann die Seite in den Wartungsmodus
versetzen. Siehe den [Notfallplan](../security/incident-runbook.md).

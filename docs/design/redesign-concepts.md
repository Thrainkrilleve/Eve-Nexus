# UI redesign concepts (round 2)

**Brief, from round 1 feedback:** a polished modern app. No sci-fi costume (HUD brackets, hazard
stripes, "Bay 01"), and not the generic grid of stat cards either. Dark by default, with a
light-mode toggle.

Each mockup is the home screen with real data from the live app: your main character, corporation,
alliance, state, access level and token health. The Activity concept uses the real events from
the first sign-in.

- Live mockups: the private "EVE Nexus UI Redesign Concepts" design canvas. In Play, click the
  sun or moon to switch theme; the Tweaks panel also changes the accent colour.
- Source: the `mockups/` folder next to this page (Design Component `.dc.html` files; they render on the canvas).

## Shared foundation

All five use the same base so the comparison is about **layout and interaction**:

| | Dark | Light |
|---|---|---|
| Background | `#0B0B0D` | `#F7F7F8` |
| Surface | `#111114` | `#FFFFFF` |
| Border | `#26262B` | `#E4E4E8` |
| Text / muted | `#EDEDF0` / `#A0A0AB` | `#0B0B0D` / `#55555F` |
| Success | `#5EE29A` on `#0E2A1C` | `#146C3C` on `#E3F6EA` |

- **Type:** Geist, with Geist Mono for times, IDs and counts.
- **Accent:** one colour per concept, all readable with white text: indigo `#5B5BD6`, blue
  `#0B68CB`, violet `#6E56CF`, green `#18794E`, amber `#A35200`.
- **Shape:** 8–12 px radii, 1 px borders, no gradients, no glow.

## The five directions

| | Concept | Layout | Best at | Watch out for |
|---|---|---|---|---|
| A | **Workspace** ([source](mockups/Workspace.dc.html)) | Sidebar with an alliance switcher and a search box; one centred column of "needs attention", characters and account details as lists | Feels like Linear or Notion. Scales to many modules in the sidebar | Home can feel quiet until modules add content |
| B | **Profile** ([source](mockups/Profile.dc.html)) | Top nav; large profile header with actions; tabs; characters as tiles plus an account panel | Pilot-facing. Alts are front and centre, with an obvious "Link an alt" tile | Admin screens need a different, denser template |
| C | **Command** ([source](mockups/Command.dc.html)) | Almost no chrome; a central command/search box lists actions and characters; status line in the footer | Fastest for regular users; keyboard-first, like Raycast | Less discoverable for first-time pilots; needs a normal nav too |
| D | **Activity** ([source](mockups/Activity.dc.html)) | Top nav; activity timeline on the left (sign-ins, state changes, syncs); account summary and quick actions on the right | Uses the audit log people already generate; great for HR and admins | Needs enough events to feel alive |
| E | **Panes** ([source](mockups/Panes.dc.html)) | Icon rail, a character list, and a detail pane (affiliation, token, scopes, IDs) | Managing many alts and, later, HR reviewing pilots. Mail-app familiar | Tight on phones (the panes stack); heavier for a pilot with one character |

## Suggested pairing

These mix well. A common, strong setup would be **A (Workspace) as the app shell**, with **E
(Panes)** for Characters and HR, and **D (Activity)** as the home feed once modules generate
events, plus the **C (Command)** palette everywhere via Ctrl+K (the app already has one).

## Next step

Pick a direction or pairing, then:
1. Put the tokens above (or adjusted ones) in `web/src/index.css`, with a `data-theme` switch and
   the choice saved per user.
2. Restyle the shell, then Overview, Characters and System Health.

Tracked in the UI redesign section of [ROADMAP.md](../ROADMAP.md).

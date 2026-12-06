# Visual direction: options for a "that looks incredible" Nexus

Status: exploration. The current UI stays as it is for now; this decides where the redesign goes.

## Why the mockups so far read as "AI generated"

Both rounds of concepts (and the current app) share the same tells:

- **No imagery.** Grey boxes and initials where a pilot's face, their corp, their ships should be.
- **Default ingredients.** Tailwind greys, Lucide icons, Google Fonts, 8–12 px rounded cards with
  1 px borders, tiny uppercase labels. Every generated dashboard uses this exact kit.
- **Everything has the same weight.** No hero, no focal point; every panel shouts equally quietly.
- **No motion and no moments.** Nothing happens when you sign in, link an alt, or open a page.
- **No brand.** No mark, no voice, nothing that says *this alliance's* tool.

Swapping colours or layouts doesn't fix any of these. The fixes below do.

## What we have that generic apps don't

Verified against CCP's live services:

| Asset | Source | Detail |
|---|---|---|
| Character portraits | `images.evetech.net/characters/{id}/portrait?size=1024` | Up to 1024 px, real in-game portraits |
| Ship, structure and item renders | `images.evetech.net/types/{id}/render?size=1024` | Studio renders (Ragnarok, Fortizar, etc.) on black, up to 1024 px |
| Corp and alliance logos | `images.evetech.net/{corporations,alliances}/{id}/logo` | Up to 256 px PNG with transparency |
| The whole map of New Eden | SDE `mapSolarSystems`, `mapStargates` | 3D and 2D coordinates for 8,490 systems, every stargate link, security status |
| Live game state | ESI | Locations, ships flown, kills, sov, structures (as scopes are granted) |

CCP's [Developer License Agreement](https://developers.eveonline.com/license-agreement) covers
using these images and data inside an app that supports EVE players. Rules: no CCP logos used to
imply endorsement, include the licence credit line, and no redistributing the assets outside the app.

## The options

Each one is independent. Effort is rough: S = days, M = 1–2 weeks, L = a month or more.

### 1. The pilot is the hero (S)
Make the signed-in character's **1024 px portrait** the centrepiece of the home screen: full-height,
colour-graded into the UI palette with CSS blend modes, name set large over it, corp and alliance
logos beside it. Alts become a filmstrip of portraits.
*Why it lands:* it's *their* face, in game-quality art. Nobody else's dashboard looks like that.

### 2. A living map of New Eden (L, the signature piece)
A WebGL map built from the SDE's real coordinates and gate links: 8,490 stars you can pan, zoom
and fly through, coloured by security, with your characters, staging systems and (later) timers,
sov and fleets pinned on it. It doubles as the sign-in background, slowly drifting.
*Why it lands:* it's the "holy shit" moment, and it's genuinely useful for Ops. Use three.js or
regl; fall back to a static render on weak devices and when the user prefers reduced motion.

### 3. Ships as art direction (S)
Use **type renders** wherever ships appear: doctrine cards, SRP claims, killmails, fleet
compositions. The sign-in screen can feature a rotating render of the alliance's doctrine hulls.
*Why it lands:* CCP's renders are gorgeous, and players love their ships.

### 4. Every alliance gets its own look (S–M)
Extract the palette from the **alliance logo** (a canvas colour quantiser in the browser) and
derive the accent, glows and chart colours from it. Admins can override it and upload a banner.
One alliance's install looks like that alliance; another's looks like theirs.
*Why it lands:* it stops looking like a template, because it literally isn't one.

### 5. A real motion system (M)
- **View Transitions:** a portrait in the character list morphs into the detail page header.
- **Sign-in reveal:** CCP's SSO returns → portrait fades up, name types on, stats count up.
- **Micro-interactions:** token status "lights up" on re-auth, numbers tick, lists stagger in.
- Everything respects `prefers-reduced-motion`.
*Why it lands:* motion is the clearest signal that someone *designed* this.

### 6. A real identity: wordmark and typography (M, costs money)
Commission a Nexus wordmark and icon, and license a distinctive typeface instead of Inter or Geist:
a characterful grotesk for headlines, and a monospace with personality for numbers and EVE time.
*Why it lands:* custom type is the single biggest "a human designed this" signal there is.
*Options:* a freelance brand designer (Contra, Dribbble), or an EVE community artist, credited.

### 7. A cinematic first run (M)
The first sign-in is an *event*: map backdrop → "Welcome to Example Alliance., Demo Pilot" → portrait
reveal → guided "link your alts" with portraits dropping into the filmstrip as each one links.
*Why it lands:* first impressions are what people screenshot and post in Discord.

### 8. Data visualisation with character (M)
No default chart library look. Purpose-built visuals for EVE data:
- a 24-hour **EVE-time ring** for timers and fleet times;
- a **calendar heatmap** for PAPs;
- **gate-hop distance** to staging, shown on the map;
- **token health** as portrait rings that glow, dim or pulse.
*Why it lands:* charts that only make sense in EVE can't look generic.

## Recommendation

Stop mocking up with placeholder boxes; real art is the whole point. Build a **vertical slice in
the real app**, behind a feature flag, so it's judged with live data and real images:

1. **Slice 1 (about 2 weeks):** options **1 + 3 + 4 + 5** on the home screen and sign-in. These are
   the cheapest and give the biggest visual jump.
2. **Slice 2:** option **2** (the map) as the sign-in backdrop first, then as the Ops view.
3. **In parallel:** option **6** if there's budget for a designer; it lifts everything else.

Keep all of it on top of the existing page structure, so the theming work (dark and light, density)
carries over.

## Where to look for inspiration (real products, not AI galleries)

- **Game launchers and companion apps:** Riot Client, Battle.net, Destiny's companion app. Hero
  art, character-first, motion.
- **[Awwwards](https://www.awwwards.com) and [Godly](https://godly.website):** WebGL and motion
  done well.
- **[Mobbin](https://mobbin.com):** how real shipping apps solve navigation and data density.
- **EVE's own tools:** the community tool lists
  ([EVE University](https://wiki.eveuniversity.org/Third-party_tools),
  [awesome-eve](https://github.com/Zifrian/awesome-eve)). Most are utilitarian, which is the gap
  Nexus can stand out in.
- **[Codrops](https://tympanus.net/codrops/):** WebGL and shader techniques with source code.

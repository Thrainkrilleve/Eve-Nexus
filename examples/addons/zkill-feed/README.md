<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Kill feed

A Sovrel add-on that shows your organisation's kills and losses from
[zKillboard](https://zkillboard.com) on a page, and posts new ones to a Discord channel.

Every 10 minutes it reads your members' mains, takes their alliances (or corporations, for
mains outside an alliance; the 10 with the most members), and asks zKillboard for each one's
recent kills and losses. It names them through ESI and keeps the latest 200. The first poll
only fills the feed, as does the first poll of an alliance that joins later; after that, kills
it has never seen, worth at least 100M ISK, go to Discord. Pilots with
the add-on's **settings** permission change that on the page.

It asks for: a page, the `poll` job, 20 MB of storage, zkillboard.com and esi.evetech.net,
reading members, and a Discord channel (set it on its card on Admin → Add-ons).

## Build

With the [author kit](../../../crates/addon-kit) (`cargo install --path crates/addon-kit`
from the Sovrel repository) and `rustup target add wasm32-wasip2`:

```
sovrel-addon pack --key ../zkill-feed.key
```

Then upload `zkill-feed-0.1.0.sovrel-addon` on Admin → Add-ons.

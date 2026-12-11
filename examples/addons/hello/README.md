<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Hello, an example Sovrel add-on

Greets the signed-in pilot, counts their visits in the add-on's storage, and lets pilots with
`addon.hello.reset` reset the counts. Its page (`ui/visits.html`) appears under Apps in the
menu and talks to the add-on through Sovrel's bridge. Its `status` job reads EVE's server status
from ESI (`esi.evetech.net`, its one network host) every 5 minutes, and the page shows how many
pilots are online. It reads Sovrel's member count, borrows a Location token (after the pilot
agrees) to show where their main is, and posts to Discord when someone resets the counts. See
[Writing add-ons](../../../docs/wiki/Writing-Add-ons.md) in the wiki.

With the author kit (`cargo install --path crates/addon-kit` from the Sovrel repository):

```sh
rustup target add wasm32-wasip2
sovrel-addon pack --key my-addon.key
```

Then upload `hello-0.4.0.sovrel-addon` on Admin → Add-ons and open **Hello** under Apps in the
menu.

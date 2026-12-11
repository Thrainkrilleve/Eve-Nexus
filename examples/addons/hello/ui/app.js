// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Runs in a sandboxed frame: no network, no access to Sovrel. Everything goes through
// window.Sovrel, the bridge from /addon-ui/sovrel-addon.js.
(async function () {
  const $ = (id) => document.getElementById(id);
  const theme = await Sovrel.theme();
  document.documentElement.style.setProperty("--accent", theme.accent);

  const me = await Sovrel.me();
  $("greeting").textContent = `Hello, ${me.character_name ?? "pilot"}!`;
  $("reset").hidden = !me.permissions.includes("reset");

  const count = async () => {
    const r = await Sovrel.call("POST", "/visits");
    $("visits").textContent = r.status === 200 ? r.body.visits : "?";
  };
  $("count").addEventListener("click", count);
  $("reset").addEventListener("click", async () => {
    const r = await Sovrel.call("DELETE", "/visits");
    $("note").textContent = r.status === 200 ? `Reset ${r.body.reset} counts.` : r.body.error;
    $("visits").textContent = "0";
  });
  await count();

  // Filled in by the add-on's "status" job, which reads ESI every 5 minutes.
  const tq = await Sovrel.call("GET", "/tranquility");
  if (tq.status === 200 && tq.body.players !== null) {
    const at = new Date(tq.body.checked_at * 1000).toISOString().slice(11, 16);
    $("tq").textContent = `Tranquility: ${tq.body.players.toLocaleString()} pilots online at ${at} UTC.`;
  }

  // Read from Sovrel: [sovrel] members = true in addon.toml.
  const org = await Sovrel.call("GET", "/org");
  if (org.status === 200) {
    const n = org.body.members === null ? "?" : org.body.members;
    $("org").textContent = `${n} members. Your characters: ${org.body.characters.join(", ")}.`;
  }

  // Borrows a Location token for your main ([sovrel] esi_categories), with your agreement.
  $("where").addEventListener("click", async () => {
    $("loc").textContent = "…";
    const r = await Sovrel.call("GET", "/where");
    $("loc").textContent = r.status === 200 ? `In ${r.body.system ?? r.body.system_id}.` : r.body.error;
  });
})();

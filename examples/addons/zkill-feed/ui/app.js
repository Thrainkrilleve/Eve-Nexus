// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// The kill feed page. It reaches the add-on through window.Sovrel only.
(async function () {
  const $ = (id) => document.getElementById(id);
  const theme = await Sovrel.theme();
  document.documentElement.style.setProperty("--accent", theme.accent);

  const isk = (v) => {
    for (const [n, u] of [[1e12, "T"], [1e9, "B"], [1e6, "M"], [1e3, "K"]]) {
      if (v >= n) return (v / n).toFixed(v / n >= 100 ? 0 : 1) + u;
    }
    return Math.round(v).toString();
  };
  const cell = (text, cls) => {
    const td = document.createElement("td");
    td.textContent = text ?? "";
    if (cls) td.className = cls;
    return td;
  };

  let show = "all";
  const load = async () => {
    const r = await Sovrel.call("GET", `/feed?show=${show}`);
    if (r.status !== 200) return ($("status").textContent = r.body.error ?? `Error ${r.status}`);
    const { kills, watching, updated_at, can_configure } = r.body;
    const names = watching.map((e) => e.name ?? `${e.kind} ${e.id}`);
    $("status").textContent = watching.length
      ? `Watching ${names.join(", ")}.` +
        (updated_at ? ` Updated ${new Date(updated_at * 1000).toISOString().slice(11, 16)} UTC.` : "")
      : "Not watching anyone yet. The first poll runs within 10 minutes of installing.";
    const rows = $("rows");
    rows.replaceChildren();
    for (const k of kills) {
      const tr = document.createElement("tr");
      tr.append(
        cell(k.time.replace("T", " ").slice(0, 16)),
        cell(k.loss ? "Loss" : "Kill", k.loss ? "loss" : "kill"),
      );
      const victim = cell(k.victim ?? k.victim_corp ?? "?");
      if (k.victim && k.victim_corp) {
        const sub = document.createElement("div");
        sub.className = "sub";
        sub.textContent = k.victim_corp;
        victim.append(sub);
      }
      tr.append(victim, cell(k.ship ?? k.ship_id), cell(k.system ?? k.system_id), cell(isk(k.value), "num"), cell(k.attackers, "num"));
      rows.append(tr);
    }
    $("empty").hidden = kills.length > 0;
    if (can_configure && $("settings").hidden) await settings();
  };

  const settings = async () => {
    const r = await Sovrel.call("GET", "/settings");
    if (r.status !== 200) return;
    const f = $("settings");
    f.discord.checked = r.body.discord;
    f.losses.checked = r.body.losses;
    f.min_isk.value = r.body.min_isk;
    f.hidden = false;
    f.addEventListener("submit", async (e) => {
      e.preventDefault();
      const body = { discord: f.discord.checked, losses: f.losses.checked, min_isk: Number(f.min_isk.value) || 0 };
      const s = await Sovrel.call("PUT", "/settings", body);
      $("saved").textContent = s.status === 200 ? "Saved." : s.body.error;
    });
  };

  document.querySelectorAll("[data-show]").forEach((b) =>
    b.addEventListener("click", () => {
      show = b.dataset.show;
      document.querySelectorAll("[data-show]").forEach((x) => x.classList.toggle("on", x === b));
      load();
    }),
  );
  await load();
})();

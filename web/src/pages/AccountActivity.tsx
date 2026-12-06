// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useState } from "react";
import { ChevronRight, Eye, Loader2, Skull, Swords } from "lucide-react";
import { apiGet, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";
import { PAGE_SIZE, Pager } from "../components/Pager";
import { Chip, Loading, NotShared, Note, QueryBox, Total, card, date, dateTime, isk, placeName, td, th, typeIcon, useTab } from "./Account";
import type { Go, Overview } from "./Account";

/* Types: mirror crates/core-api/src/account_activity.rs */

interface Tab<T, E = Record<string, never>> {
  characters: number[];
  rows: T[];
  total: number;
  page: number;
  names: Record<string, string>;
  types: Record<string, { name: string; group: string | null }>;
  extra: E;
}
interface Props {
  account: Overview;
  character: number | null;
  params: URLSearchParams;
  go: Go;
}

/** Loads one tab with the page, filter, search and character from the address bar. */
function useActivity<T, E>(account: Overview, character: number | null, params: URLSearchParams, path: string) {
  const query = new URLSearchParams();
  for (const k of ["page", "filter", "q"]) {
    const v = params.get(k);
    if (v) query.set(k, v);
  }
  if (character) query.set("character", String(character));
  return useTab<Tab<T, E>>(`/api/v1/accounts/${account.account_id}/${path}?${query}`);
}

/** Shared frame: errors, loading, nothing shared, the filter chips, the table and the pager. */
function Frame<T, E>({
  account,
  character,
  params,
  go,
  data,
  error,
  section,
  label,
  filters,
  search,
  summary,
  children,
  empty,
}: Props & {
  data: Tab<T, E> | null;
  error: string | null;
  section: string;
  label: string;
  filters?: readonly (readonly [string, string])[];
  search?: string;
  summary?: React.ReactNode;
  children: React.ReactNode;
  empty: string;
}) {
  if (error) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  if (data.characters.length === 0)
    return (
      <Note>
        No character on this account shares {label.toLowerCase()}. <NotShared account={account} section={section} label={label} />
      </Note>
    );
  const page = Number(params.get("page") ?? 0);
  return (
    <div className="space-y-3">
      {summary}
      {(filters || search) && (
        <div className="flex flex-wrap items-center gap-2">
          {filters?.map(([k, text]) => (
            <Chip key={k} active={(params.get("filter") ?? filters[0][0]) === k} onClick={() => go({ filter: k === filters[0][0] ? null : k, page: null }, true)}>
              {text}
            </Chip>
          ))}
          <span className="flex-1" />
          {search && <QueryBox key={`${section}-${character ?? "all"}`} params={params} go={go} placeholder={search} />}
        </div>
      )}
      <section className={card}>
        <div className="overflow-x-auto">{children}</div>
        {data.total === 0 && <p className="py-6 text-center text-xs text-slate-500">{empty}</p>}
        <Pager page={page} pages={Math.max(1, Math.ceil(data.total / PAGE_SIZE))} total={data.total} setPage={(p) => go({ page: p || null }, true)} />
      </section>
      <NotShared account={account} section={section} label={label} />
    </div>
  );
}

const charName = (account: Overview, id: number) => account.characters.find((c) => c.character_id === id)?.character_name ?? `#${id}`;
const nameOf = (names: Record<string, string>, account: Overview) => (id: number | null | undefined) =>
  id == null ? "—" : (names[id] ?? account.characters.find((c) => c.character_id === id)?.character_name ?? `#${id}`);
const words = (s: string) => s.charAt(0).toUpperCase() + s.slice(1).replace(/_/g, " ");

/* ------------------------------------------------------------------------ */
/* Market                                                                   */
/* ------------------------------------------------------------------------ */

interface Order {
  character_id: number;
  order_id: number;
  type_id: number;
  location_id: number;
  is_buy_order: boolean;
  price: number;
  volume_total: number;
  volume_remain: number;
  issued: string;
  duration: number;
  state: string;
  escrow: number | null;
  is_corporation: boolean;
}

export function MarketTab(props: Props) {
  const { account, character, params } = props;
  const { data, error } = useActivity<Order, { sell_value: number; buy_escrow: number; open: number }>(account, character, params, "market");
  const open = params.get("filter") !== "history";
  return (
    <Frame
      {...props}
      data={data}
      error={error}
      section="market"
      label="Market orders"
      filters={[
        ["open", "Open orders"],
        ["history", "Finished (last 90 days)"],
      ]}
      empty={open ? "No open orders." : "No finished orders in the last 90 days."}
      summary={
        data && (
          <section className={`${card} grid grid-cols-3 gap-3`}>
            <Total label="Open orders" value={data.extra.open} />
            <Total label="Sell orders worth" value={`${isk(data.extra.sell_value)} ISK`} />
            <Total label="Held in buy escrow" value={`${isk(data.extra.buy_escrow)} ISK`} />
          </section>
        )
      }
    >
      {data && (
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-line">
              <th className={th}>Item</th>
              {character == null && <th className={th}>Character</th>}
              <th className={`${th} text-right`}>Price</th>
              <th className={`${th} text-right`}>Remaining</th>
              <th className={th}>Where</th>
              <th className={th}>Issued</th>
              {!open && <th className={th}>Ended</th>}
            </tr>
          </thead>
          <tbody>
            {data.rows.map((o) => (
              <tr key={`${o.character_id}-${o.order_id}`} className="border-b border-line/50">
                <td className={`${td} text-xs text-slate-200`}>
                  <span className="flex items-center gap-1.5">
                    <img src={typeIcon(o.type_id)} alt="" className="h-5 w-5 rounded" loading="lazy" />
                    {data.types[o.type_id]?.name ?? `#${o.type_id}`}
                    <span className={`rounded px-1 text-[10px] ${o.is_buy_order ? "bg-red-500/10 text-red-300" : "bg-emerald-500/10 text-emerald-300"}`}>{o.is_buy_order ? "BUY" : "SELL"}</span>
                    {o.is_corporation && <span className="rounded bg-accent/15 px-1 text-[10px] text-accent">CORP</span>}
                  </span>
                </td>
                {character == null && <td className={`${td} text-xs text-slate-400`}>{charName(account, o.character_id)}</td>}
                <td className={`${td} text-right font-mono-tabular text-slate-300`}>{isk(o.price)}</td>
                <td className={`${td} text-right font-mono-tabular text-slate-400`}>
                  {o.volume_remain.toLocaleString()} / {o.volume_total.toLocaleString()}
                </td>
                <td className={`${td} text-xs text-slate-400`}>{placeName(data.names, o.location_id)}</td>
                <td className={`${td} text-xs whitespace-nowrap text-slate-400`}>{date(o.issued)}</td>
                {!open && <td className={`${td} text-xs text-slate-400`}>{words(o.state)}</td>}
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Frame>
  );
}

/* ------------------------------------------------------------------------ */
/* Contracts                                                                */
/* ------------------------------------------------------------------------ */

interface Contract {
  character_id: number;
  contract_id: number;
  kind: string;
  status: string;
  availability: string;
  issuer_id: number;
  issuer_corporation_id: number;
  assignee_id: number | null;
  acceptor_id: number | null;
  for_corporation: boolean;
  date_issued: string;
  date_expired: string | null;
  date_completed: string | null;
  price: number | null;
  reward: number | null;
  collateral: number | null;
  buyout: number | null;
  volume: number | null;
  title: string | null;
  start_location_id: number | null;
  end_location_id: number | null;
}

const CONTRACT_KINDS: Record<string, string> = { item_exchange: "Item exchange", auction: "Auction", courier: "Courier", loan: "Loan", unknown: "Unknown" };

export function ContractsTab(props: Props) {
  const { account, character, params } = props;
  const { data, error } = useActivity<Contract, Record<string, never>>(account, character, params, "contracts");
  const name = nameOf(data?.names ?? {}, account);
  return (
    <Frame
      {...props}
      data={data}
      error={error}
      section="contracts"
      label="Contracts"
      filters={[
        ["all", "All"],
        ["outstanding", "Outstanding"],
        ["finished", "Finished"],
      ]}
      search="Find in title"
      empty="No contracts. EVE lists contracts from about the last 30 days."
    >
      {data && (
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-line">
              <th className={th}>Issued</th>
              <th className={th}>Type</th>
              <th className={th}>Title</th>
              <th className={th}>From → to</th>
              <th className={`${th} text-right`}>Price / reward</th>
              <th className={th}>Status</th>
            </tr>
          </thead>
          <tbody>
            {data.rows.map((c) => {
              const mine = account.characters.some((x) => x.character_id === c.issuer_id);
              const money = c.kind === "courier" ? c.reward : c.kind === "auction" ? (c.buyout ?? c.price) : c.price;
              return (
                <tr key={`${c.character_id}-${c.contract_id}`} className="border-b border-line/50 align-top">
                  <td className={`${td} text-xs whitespace-nowrap text-slate-400`}>{date(c.date_issued)}</td>
                  <td className={`${td} text-xs text-slate-300`}>
                    {CONTRACT_KINDS[c.kind] ?? words(c.kind)}
                    {c.for_corporation && <span className="ml-1 rounded bg-accent/15 px-1 text-[10px] text-accent">CORP</span>}
                  </td>
                  <td className={`${td} text-xs text-slate-200`}>
                    {c.title || <span className="text-slate-500">(no title)</span>}
                    {c.kind === "courier" && c.start_location_id && (
                      <span className="block text-[11px] text-slate-500">
                        {placeName(data.names, c.start_location_id)} → {c.end_location_id ? placeName(data.names, c.end_location_id) : "—"}
                        {c.collateral ? ` · collateral ${isk(c.collateral)}` : ""}
                      </span>
                    )}
                  </td>
                  <td className={`${td} text-xs text-slate-400`}>
                    {name(c.issuer_id)} → {c.assignee_id ? name(c.assignee_id) : c.availability === "public" ? "Public" : "—"}
                    {c.acceptor_id && c.acceptor_id !== c.assignee_id && <span className="block text-[11px] text-slate-500">accepted by {name(c.acceptor_id)}</span>}
                  </td>
                  <td className={`${td} text-right font-mono-tabular ${mine ? "text-emerald-300" : "text-red-300"}`}>{money ? isk(money) : "—"}</td>
                  <td className={`${td} text-xs text-slate-400`}>
                    {words(c.status)}
                    {c.date_completed && <span className="block text-[11px] text-slate-500">{date(c.date_completed)}</span>}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </Frame>
  );
}

/* ------------------------------------------------------------------------ */
/* Mail                                                                     */
/* ------------------------------------------------------------------------ */

interface Mail {
  character_id: number;
  mail_id: number;
  from_id: number | null;
  subject: string;
  timestamp: string;
  is_read: boolean | null;
  recipients: [number, string][];
}

export function MailTab(props: Props) {
  const { account, character, params } = props;
  const { data, error } = useActivity<Mail, { opening_is_logged: boolean }>(account, character, params, "mail");
  const [open, setOpen] = useState<string | null>(null);
  const [bodies, setBodies] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState<string | null>(null);
  const name = nameOf(data?.names ?? {}, account);

  const toggle = async (m: Mail) => {
    const k = `${m.character_id}-${m.mail_id}`;
    if (open === k) return setOpen(null);
    setOpen(k);
    if (bodies[k] != null) return;
    setLoading(k);
    try {
      const b = await apiGet<{ text: string }>(`/api/v1/accounts/${account.account_id}/mail/${m.character_id}/${m.mail_id}`);
      setBodies((x) => ({ ...x, [k]: b.text }));
    } catch (e) {
      setBodies((x) => ({ ...x, [k]: `Could not read this mail: ${errorMessage(e)}` }));
    } finally {
      setLoading(null);
    }
  };

  return (
    <Frame
      {...props}
      data={data}
      error={error}
      section="mail"
      label="Mail"
      search="Find by subject or sender"
      empty="No mail."
      summary={
        data?.extra.opening_is_logged && (
          <p className="flex items-center gap-1.5 text-xs text-amber-200/80">
            <Eye className="h-3.5 w-3.5" /> Every mail you open is written to the audit log.
          </p>
        )
      }
    >
      {data && (
        <ul className="divide-y divide-line/50">
          {data.rows.map((m) => {
            const k = `${m.character_id}-${m.mail_id}`;
            const to = m.recipients.map(([id, t]) => (t === "mailing_list" ? "a mailing list" : name(id)));
            return (
              <li key={k}>
                <button onClick={() => toggle(m)} className="grid w-full grid-cols-[1rem_9rem_1fr_7rem] items-baseline gap-3 px-1 py-2 text-left text-xs hover:bg-raised" aria-expanded={open === k}>
                  <ChevronRight className={`h-3.5 w-3.5 self-center text-slate-500 transition-transform ${open === k ? "rotate-90" : ""}`} />
                  <span className="truncate text-slate-400">{name(m.from_id)}</span>
                  <span className="truncate">
                    <span className={m.is_read === false ? "font-semibold text-slate-100" : "text-slate-200"}>{m.subject || "(no subject)"}</span>
                    <span className="text-slate-500">
                      {" "}
                      · to {to.slice(0, 3).join(", ")}
                      {to.length > 3 ? ` and ${to.length - 3} more` : ""}
                    </span>
                    {character == null && <span className="text-slate-600"> · {charName(account, m.character_id)}</span>}
                  </span>
                  <span className="text-right whitespace-nowrap text-slate-500">{dateTime(m.timestamp)}</span>
                </button>
                {open === k && (
                  <div className="mb-2 ml-7 rounded-lg bg-canvas p-3 text-xs leading-relaxed whitespace-pre-wrap text-slate-300">
                    {loading === k ? <Loader2 className="h-4 w-4 animate-spin text-slate-500" /> : bodies[k]}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </Frame>
  );
}

/* ------------------------------------------------------------------------ */
/* Notifications                                                            */
/* ------------------------------------------------------------------------ */

interface Notification {
  character_id: number;
  notification_id: number;
  kind: string;
  sender_id: number | null;
  sender_type: string | null;
  timestamp: string;
  is_read: boolean | null;
  text: string | null;
}

/** "StructureUnderAttack" → "Structure under attack". */
const spaced = (s: string) => {
  const w = s.replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase();
  return w.charAt(0).toUpperCase() + w.slice(1);
};

export function NotificationsTab(props: Props) {
  const { account, character, params, go } = props;
  const { data, error } = useActivity<Notification, { kinds: [string, number][] }>(account, character, params, "notifications");
  const [open, setOpen] = useState<number | null>(null);
  const name = nameOf(data?.names ?? {}, account);
  return (
    <Frame
      {...props}
      data={data}
      error={error}
      section="notifications"
      label="Notifications"
      empty="No notifications."
      summary={
        data &&
        data.extra.kinds.length > 0 && (
          <div className="flex flex-wrap items-center gap-2">
            <select
              className="rounded-lg border border-line bg-canvas px-3 py-1.5 text-sm text-slate-100"
              value={params.get("filter") ?? ""}
              onChange={(e) => go({ filter: e.target.value || null, page: null }, true)}
              aria-label="Notification type"
            >
              <option value="">All types</option>
              {data.extra.kinds.map(([k, n]) => (
                <option key={k} value={k}>
                  {spaced(k)} ({n})
                </option>
              ))}
            </select>
          </div>
        )
      }
    >
      {data && (
        <ul className="divide-y divide-line/50">
          {data.rows.map((n) => (
            <li key={`${n.character_id}-${n.notification_id}`}>
              <button
                onClick={() => setOpen((o) => (o === n.notification_id ? null : n.notification_id))}
                className="grid w-full grid-cols-[1rem_1fr_10rem_7rem] items-baseline gap-3 px-1 py-2 text-left text-xs hover:bg-raised"
                aria-expanded={open === n.notification_id}
              >
                <ChevronRight className={`h-3.5 w-3.5 self-center text-slate-500 transition-transform ${open === n.notification_id ? "rotate-90" : ""}`} />
                <span className="truncate">
                  <span className={n.is_read === false ? "font-semibold text-slate-100" : "text-slate-200"}>{spaced(n.kind)}</span>
                  {character == null && <span className="text-slate-600"> · {charName(account, n.character_id)}</span>}
                </span>
                <span className="truncate text-slate-400">{name(n.sender_id)}</span>
                <span className="text-right whitespace-nowrap text-slate-500">{dateTime(n.timestamp)}</span>
              </button>
              {open === n.notification_id && (
                <pre className="mb-2 ml-7 overflow-x-auto rounded-lg bg-canvas p-3 text-[11px] whitespace-pre-wrap text-slate-400">{n.text || "(no details)"}</pre>
              )}
            </li>
          ))}
        </ul>
      )}
    </Frame>
  );
}

/* ------------------------------------------------------------------------ */
/* Contacts                                                                 */
/* ------------------------------------------------------------------------ */

interface Contact {
  character_id: number;
  other_id: number;
  other_type: string;
  standing: number;
  is_watched: boolean;
  is_blocked: boolean;
}

const standingColor = (s: number) => (s >= 5 ? "text-sky-300" : s > 0 ? "text-sky-400/80" : s <= -5 ? "text-red-300" : s < 0 ? "text-orange-300" : "text-slate-400");
const portraitKind: Record<string, "characters" | "corporations" | "alliances"> = {
  character: "characters",
  agent: "characters",
  corporation: "corporations",
  npc_corp: "corporations",
  alliance: "alliances",
};

export function ContactsTab(props: Props) {
  const { account, character, params } = props;
  const { data, error } = useActivity<Contact, { contacts: number; positive: number; negative: number; standings: number }>(account, character, params, "contacts");
  const name = nameOf(data?.names ?? {}, account);
  const npc = params.get("filter") === "standings";
  return (
    <Frame
      {...props}
      data={data}
      error={error}
      section="contacts"
      label="Contacts"
      filters={[
        ["contacts", "Contacts"],
        ["standings", "NPC standings"],
      ]}
      empty={npc ? "No NPC standings." : "No contacts."}
      summary={
        data && (
          <section className={`${card} grid grid-cols-4 gap-3`}>
            <Total label="Contacts" value={data.extra.contacts} />
            <Total label="Positive" value={<span className="text-sky-300">{data.extra.positive}</span>} />
            <Total label="Negative" value={<span className="text-red-300">{data.extra.negative}</span>} />
            <Total label="NPC standings" value={data.extra.standings} />
          </section>
        )
      }
    >
      {data && (
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-line">
              <th className={th}>{npc ? "From" : "Contact"}</th>
              <th className={th}>Kind</th>
              {character == null && <th className={th}>Character</th>}
              <th className={`${th} text-right`}>Standing</th>
            </tr>
          </thead>
          <tbody>
            {data.rows.map((c) => {
              const kind = portraitKind[c.other_type];
              return (
                <tr key={`${c.character_id}-${c.other_id}`} className="border-b border-line/50">
                  <td className={`${td} text-slate-200`}>
                    <span className="flex items-center gap-2">
                      {kind && <img src={evePortrait(kind, c.other_id, 32)} alt="" className="h-5 w-5 rounded" loading="lazy" />}
                      {name(c.other_id)}
                      {c.is_watched && <span className="rounded bg-sky-500/10 px-1 text-[10px] text-sky-300">WATCHED</span>}
                      {c.is_blocked && <span className="rounded bg-red-500/10 px-1 text-[10px] text-red-300">BLOCKED</span>}
                    </span>
                  </td>
                  <td className={`${td} text-xs text-slate-400`}>{words(c.other_type.replace("npc_corp", "NPC corporation"))}</td>
                  {character == null && <td className={`${td} text-xs text-slate-400`}>{charName(account, c.character_id)}</td>}
                  <td className={`${td} text-right font-mono-tabular ${standingColor(c.standing)}`}>{c.standing > 0 ? `+${c.standing.toFixed(1)}` : c.standing.toFixed(1)}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </Frame>
  );
}

/* ------------------------------------------------------------------------ */
/* Kills                                                                    */
/* ------------------------------------------------------------------------ */

interface Kill {
  character_id: number;
  killmail_id: number;
  killmail_time: string;
  solar_system_id: number;
  victim_character_id: number | null;
  victim_corporation_id: number | null;
  victim_alliance_id: number | null;
  ship_type_id: number;
  attackers: number;
  final_blow: boolean;
  value: number | null;
  loss: boolean;
}

export function KillsTab(props: Props) {
  const { account, character, params } = props;
  const { data, error } = useActivity<Kill, { kills: number; kills_value: number; losses: number; losses_value: number; not_read_yet: number; unavailable?: string }>(
    account,
    character,
    params,
    "kills",
  );
  const name = nameOf(data?.names ?? {}, account);
  return (
    <Frame
      {...props}
      data={data}
      error={error}
      section="killmails"
      label="Killmails"
      filters={[
        ["all", "Kills and losses"],
        ["kills", "Kills"],
        ["losses", "Losses"],
      ]}
      empty="No kills or losses yet."
      summary={
        data && (
          <section className={card}>
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
              <Total label="Kills" value={<span className="text-emerald-300">{data.extra.kills}</span>} />
              <Total label="ISK destroyed (est.)" value={`${isk(data.extra.kills_value)} ISK`} />
              <Total label="Losses" value={<span className="text-red-300">{data.extra.losses}</span>} />
              <Total label="ISK lost (est.)" value={`${isk(data.extra.losses_value)} ISK`} />
            </div>
            {data.extra.unavailable && <p className="mt-2 text-xs text-slate-300">{data.extra.unavailable}</p>}
            {data.extra.not_read_yet > 0 && <p className="mt-2 text-[11px] text-slate-500">{data.extra.not_read_yet} more killmails are still being read from EVE.</p>}
          </section>
        )
      }
    >
      {data && (
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-line">
              <th className={th}>When</th>
              <th className={th}>Ship</th>
              <th className={th}>Victim</th>
              <th className={th}>Where</th>
              {character == null && <th className={th}>Character</th>}
              <th className={`${th} text-right`}>Value (est.)</th>
            </tr>
          </thead>
          <tbody>
            {data.rows.map((k) => (
              <tr key={`${k.character_id}-${k.killmail_id}`} className="border-b border-line/50">
                <td className={`${td} text-xs whitespace-nowrap text-slate-400`}>{dateTime(k.killmail_time)}</td>
                <td className={`${td} text-xs text-slate-200`}>
                  <span className="flex items-center gap-1.5">
                    {k.loss ? <Skull className="h-3.5 w-3.5 text-red-400" aria-label="Loss" /> : <Swords className="h-3.5 w-3.5 text-emerald-400" aria-label="Kill" />}
                    <img src={typeIcon(k.ship_type_id)} alt="" className="h-5 w-5 rounded" loading="lazy" />
                    {data.types[k.ship_type_id]?.name ?? `#${k.ship_type_id}`}
                  </span>
                </td>
                <td className={`${td} text-xs text-slate-300`}>
                  {k.victim_character_id ? name(k.victim_character_id) : "(structure or NPC)"}
                  <span className="block text-[11px] text-slate-500">
                    {name(k.victim_corporation_id)}
                    {k.victim_alliance_id ? ` · ${name(k.victim_alliance_id)}` : ""}
                  </span>
                </td>
                <td className={`${td} text-xs text-slate-400`}>
                  {placeName(data.names, k.solar_system_id)}
                  <span className="block text-[11px] text-slate-500">
                    {k.attackers} attacker{k.attackers === 1 ? "" : "s"}
                    {k.final_blow ? " · final blow" : ""}
                  </span>
                </td>
                {character == null && <td className={`${td} text-xs text-slate-400`}>{charName(account, k.character_id)}</td>}
                <td className={`${td} text-right font-mono-tabular ${k.loss ? "text-red-300" : "text-emerald-300"}`}>{k.value != null ? isk(k.value) : "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Frame>
  );
}

/* ------------------------------------------------------------------------ */
/* History                                                                  */
/* ------------------------------------------------------------------------ */

interface HistoryView {
  characters: {
    character_id: number;
    birthday: string | null;
    security_status: number | null;
    corporations: [number, string, boolean][];
    fetched_at: string | null;
  }[];
  names: Record<string, string>;
}

const span = (from: string, to: string | null) => {
  const days = Math.max(0, Math.floor(((to ? new Date(to).getTime() : Date.now()) - new Date(from).getTime()) / 864e5));
  return days >= 365 ? `${(days / 365).toFixed(1)} years` : `${days} days`;
};

export function HistoryTab({ account, character }: { account: Overview; character: number | null }) {
  const q = character ? `?character=${character}` : "";
  const { data, error } = useTab<HistoryView>(`/api/v1/accounts/${account.account_id}/history${q}`);
  if (error) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  return (
    <div className="grid gap-3 lg:grid-cols-2">
      {data.characters.map((c) => (
        <section key={c.character_id} className={card}>
          <header className="mb-3 flex items-center gap-3">
            <img src={evePortrait("characters", c.character_id, 64)} alt="" className="h-10 w-10 rounded-xl" />
            <div className="flex-1">
              <h3 className="text-sm font-semibold text-slate-100">{charName(account, c.character_id)}</h3>
              <p className="text-[11px] text-slate-500">
                Created {date(c.birthday)}
                {c.birthday ? ` (${span(c.birthday, null)} ago)` : ""}
                {c.security_status != null && (
                  <>
                    {" "}
                    · security <span className={c.security_status < 0 ? "text-red-300" : "text-sky-300"}>{c.security_status.toFixed(2)}</span>
                  </>
                )}
              </p>
            </div>
          </header>
          {c.corporations.length === 0 ? (
            <p className="text-xs text-slate-500">{c.fetched_at ? "No corporation history." : "Not read yet. The public record is read once a day."}</p>
          ) : (
            <ol className="relative space-y-2 border-l border-line pl-4">
              {c.corporations.map(([corp, start, deleted], i) => (
                <li key={`${corp}-${start}`} className="text-xs">
                  <span className={`absolute -left-[5px] mt-1 h-2.5 w-2.5 rounded-full ${i === 0 ? "bg-accent" : "bg-line"}`} />
                  <span className="flex items-center gap-2">
                    <img src={evePortrait("corporations", corp, 32)} alt="" className="h-5 w-5 rounded" loading="lazy" />
                    <span className="text-slate-200">{data.names[corp] ?? `#${corp}`}</span>
                    {deleted && <span className="text-[10px] text-slate-500">(closed)</span>}
                  </span>
                  <span className="text-[11px] text-slate-500">
                    {date(start)} – {i === 0 ? "now" : date(c.corporations[i - 1][1])} · {span(start, i === 0 ? null : c.corporations[i - 1][1])}
                  </span>
                </li>
              ))}
            </ol>
          )}
        </section>
      ))}
    </div>
  );
}

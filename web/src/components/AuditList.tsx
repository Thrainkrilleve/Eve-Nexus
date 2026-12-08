// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useState } from "react";
import { ChevronRight } from "lucide-react";

/** Mirrors crates/core-api/src/audit.rs `Entry`. */
export interface AuditEntry {
  id: number;
  created_at: string;
  action: string;
  actor_account_id: string | null;
  actor_name: string | null;
  target_type: string;
  target_id: string;
  target_label: string | null;
  metadata: Record<string, unknown>;
  client_ip: string | null;
}

/** Plain words for the actions Sovrel writes. Unknown actions show their code. */
const ACTION_TEXT: Record<string, string> = {
  "user.state_changed": "State changed",
  "account.main_changed": "Main changed",
  "account.viewed": "Account overview opened",
  "tunnel.configured": "Tunnel set up",
  "tunnel.restarted": "Tunnel restarted",
  "tunnel.enabled": "Tunnel turned on",
  "tunnel.disabled": "Tunnel turned off",
  "tunnel.removed": "Tunnel removed",
  "emergency.revoke": "ESI grants revoked",
  "emergency.character_revoked": "Character grant revoked at CCP",
  "emergency.maintenance": "Maintenance mode changed",
  "account.rechecked": "State re-checked",
  "account.discord_resync": "Discord re-sync",
  "account.signed_out": "Signed out everywhere",
  "account.superadmin_granted": "Made superadmin",
  "account.superadmin_removed": "Superadmin removed",
  "local_admin.created": "Local admin account created",
  "local_admin.enabled": "Local admin account enabled",
  "local_admin.disabled": "Local admin account disabled",
  "local_admin.login": "Local admin signed in",
  "local_admin.recovery_used": "Local admin signed in with a recovery code",
  "local_admin.locked": "Local admin sign-in locked",
  "local_admin.password_changed": "Local admin password changed",
  "local_admin.mfa_reset": "Local admin factors reset",
  "local_admin.recovery_codes": "Local admin recovery codes replaced",
  "structures.connected": "Structures connected",
  "structures.disconnected": "Structures disconnected",
  "structures.webhook_set": "Structure alerts webhook set",
  "structures.webhook_removed": "Structure alerts webhook removed",
  "timers.created": "Timer added",
  "timers.updated": "Timer changed",
  "timers.deleted": "Timer deleted",
  "timers.webhook_set": "Timer reminders webhook set",
  "timers.webhook_removed": "Timer reminders webhook removed",
  "timers.webhook_settings": "Timer reminder settings changed",
  "group.member_added": "Added to group",
  "group.member_removed": "Removed from group",
  "group.joined": "Joined group",
  "group.left": "Left group",
  "group.requested": "Asked to join group",
  "character.profile_viewed": "Character page viewed",
  "leadership.members_exported": "Member list exported",
  "consent.category_allowed": "Data category switched on",
  "consent.category_restricted": "Data category switched off",
  "discord.linked": "Discord linked",
  "discord.unlinked": "Discord unlinked",
  "group.created": "Group created",
  "group.deleted": "Group deleted",
  "group.updated": "Group changed",
  "group.manager_set": "Group manager changed",
  "group.request_approved": "Group request approved",
  "group.request_rejected": "Group request rejected",
  "group.request_withdrawn": "Group request withdrawn",
  "home.about_updated": "Home page about changed",
  "home.post_created": "Update posted",
  "home.post_updated": "Update edited",
  "home.post_deleted": "Update deleted",
  "org.alliance_added": "Alliance added",
  "org.root_created": "Organisation created",
  "org.scope_categories_updated": "Requested data changed",
  "org.unit_updated": "Page changed",
  "org.unit_deleted": "Page removed",
  "state.created": "State created",
  "state.deleted": "State deleted",
  "state.updated": "State changed",
  "state.rule_added": "State rule added",
  "state.rule_removed": "State rule removed",
  "character.owner_changed": "Character sold or transferred",
  "discord.roles_synced": "Discord roles synced",
  "token.revoked": "Token lost",
};

export const actionText = (a: string) => ACTION_TEXT[a] ?? a;

function when(s: string) {
  const d = new Date(s);
  return `${d.toLocaleDateString()} ${d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`;
}

function Row({ e, onAccount }: { e: AuditEntry; onAccount?: (id: string) => void }) {
  const [open, setOpen] = useState(false);
  const meta = Object.keys(e.metadata ?? {}).length > 0;
  const actor = e.actor_account_id ? (
    onAccount ? (
      <button onClick={() => onAccount(e.actor_account_id!)} className="text-slate-200 hover:text-accent">
        {e.actor_name ?? (e.metadata?.via === "cli" ? "the server command line" : "an account")}
      </button>
    ) : (
      <span className="text-slate-200">{e.actor_name ?? (e.metadata?.via === "cli" ? "the server command line" : "an account")}</span>
    )
  ) : (
    <span className="text-slate-500">Sovrel</span>
  );
  const target = e.target_label ?? `${e.target_type} ${e.target_id.length > 12 ? e.target_id.slice(0, 8) + "…" : e.target_id}`;
  return (
    <li className="px-3 py-2 text-xs">
      <div className="flex flex-wrap items-baseline gap-x-2">
        <span className="w-32 shrink-0 font-mono-tabular text-slate-500">{when(e.created_at)}</span>
        <span className="font-semibold text-slate-100">{actionText(e.action)}</span>
        <span className="text-slate-400">
          {e.target_type === "account" && onAccount ? (
            <button onClick={() => onAccount(e.target_id)} className="hover:text-accent">
              {target}
            </button>
          ) : (
            target
          )}
        </span>
        <span className="text-slate-500">by {actor}</span>
        {meta && (
          <button onClick={() => setOpen((o) => !o)} className="ml-auto text-slate-500 hover:text-slate-200" aria-expanded={open}>
            <ChevronRight className={`inline h-3.5 w-3.5 transition ${open ? "rotate-90" : ""}`} /> details
          </button>
        )}
      </div>
      {open && (
        <pre className="mt-1.5 overflow-x-auto rounded-md bg-canvas p-2 text-[11px] text-slate-300">
          {JSON.stringify(e.metadata, null, 2)}
          {e.client_ip && `\nIP ${e.client_ip}`}
          {`\n${e.action} · ${e.target_type} ${e.target_id}`}
        </pre>
      )}
    </li>
  );
}

export function AuditList({ entries, onAccount, empty = "Nothing recorded." }: { entries: AuditEntry[]; onAccount?: (id: string) => void; empty?: string }) {
  if (entries.length === 0) return <p className="text-xs text-slate-500">{empty}</p>;
  return (
    <ul className="divide-y divide-line rounded-xl border border-line">
      {entries.map((e) => (
        <Row key={e.id} e={e} onAccount={onAccount} />
      ))}
    </ul>
  );
}

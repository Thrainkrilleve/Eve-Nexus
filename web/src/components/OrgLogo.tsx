// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { Crown } from "lucide-react";

/** An alliance or corporation logo from CCP's image server; a crown for the coalition. */
export function OrgLogo({ unit, size = "h-10 w-10" }: { unit: { kind: string; eve_id: number | null }; size?: string }) {
  if (unit.kind === "coalition" || !unit.eve_id) {
    return (
      <span className={`grid ${size} shrink-0 place-items-center rounded-lg bg-accent/12 text-accent`}>
        <Crown className="h-1/2 w-1/2" />
      </span>
    );
  }
  const path = unit.kind === "alliance" ? "alliances" : "corporations";
  return <img src={`https://images.evetech.net/${path}/${unit.eve_id}/logo?size=64`} alt="" className={`${size} shrink-0 rounded-lg`} />;
}

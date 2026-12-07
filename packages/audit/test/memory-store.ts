import { GENESIS_HASH } from "../src/chain.ts";
import {
  DEFAULT_AUDIT_SETTINGS,
  type AuditEventInput,
  type AuditQuery,
  type AuditRecord,
  type AuditSettings,
  type AuditStats,
  type AuditStore,
} from "../src/types.ts";

/**
 * An in-memory AuditStore for tests. It follows the contract: appends serialise through the chain callback, list
 * orders by (at, id) descending with keyset paging, and purge deletes a prefix by age.
 */
export class MemoryStore implements AuditStore {
  rows: AuditRecord[] = [];
  settings: AuditSettings = structuredClone(DEFAULT_AUDIT_SETTINGS);
  names: Record<string, string> = {};
  settingsReads = 0;
  private nextId = 1;
  /** Test hook: make append fail. */
  failAppend = false;

  async append(
    e: AuditEventInput & { at: Date },
    chain: (
      prevHash: string,
      seq: number,
    ) => Promise<{ seq: number; prevHash: string; hash: string }>,
  ): Promise<AuditRecord> {
    if (this.failAppend) throw new Error("append failed");
    const last = this.rows[this.rows.length - 1];
    const { seq, prevHash, hash } = await chain(last?.hash ?? GENESIS_HASH, last?.seq ?? 0);
    const actorId = e.actorId;
    const record: AuditRecord = {
      id: String(this.nextId++).padStart(8, "0"),
      at: e.at.toISOString(),
      seq,
      actor: actorId === null ? null : { id: actorId, name: this.names[actorId] ?? null },
      area: e.area,
      action: e.action,
      targetKind: e.targetKind,
      targetId: e.targetId,
      scope: e.scope ?? null,
      detail: structuredClone(e.detail ?? {}),
      ip: e.ip ?? null,
      userAgent: e.userAgent ?? null,
      requestId: e.requestId ?? null,
      prevHash,
      hash,
    };
    this.rows.push(record);
    return record;
  }

  private matching(q: AuditQuery): AuditRecord[] {
    const needle = q.q?.toLowerCase();
    return this.rows.filter((r) => {
      if (q.area !== undefined && r.area !== q.area) return false;
      if (q.action !== undefined && r.action !== q.action) return false;
      if (q.actor !== undefined && r.actor?.id !== q.actor) return false;
      if (q.scope !== undefined && r.scope !== q.scope) return false;
      if (q.targetKind !== undefined && r.targetKind !== q.targetKind) return false;
      if (q.targetId !== undefined && r.targetId !== q.targetId) return false;
      if (q.after !== undefined && r.at < q.after) return false;
      if (q.before !== undefined && r.at >= q.before) return false;
      if (needle !== undefined) {
        const hay = `${r.action} ${r.targetId} ${JSON.stringify(r.detail)}`.toLowerCase();
        if (!hay.includes(needle)) return false;
      }
      return true;
    });
  }

  private sorted(q: AuditQuery): AuditRecord[] {
    const desc = this.matching(q).sort((a, b) =>
      a.at === b.at ? (a.id < b.id ? 1 : a.id > b.id ? -1 : 0) : a.at < b.at ? 1 : -1,
    );
    const cursor = q.cursor;
    if (cursor === undefined) return desc;
    return desc.filter((r) => r.at < cursor.at || (r.at === cursor.at && r.id < cursor.id));
  }

  async list(q: AuditQuery): Promise<AuditRecord[]> {
    return this.sorted(q).slice(0, q.limit);
  }

  async *stream(q: AuditQuery): AsyncIterable<AuditRecord> {
    let cursor: AuditQuery["cursor"] | undefined = q.cursor;
    for (;;) {
      const page = await this.list({ ...q, ...(cursor ? { cursor } : {}), limit: 2 });
      for (const r of page) yield r;
      const last = page[page.length - 1];
      if (page.length < 2 || last === undefined) return;
      cursor = { at: last.at, id: last.id };
    }
  }

  async chain(fromSeq: number, limit: number): Promise<AuditRecord[]> {
    return this.rows
      .filter((r) => r.seq > fromSeq)
      .sort((a, b) => a.seq - b.seq)
      .slice(0, limit);
  }

  async stats(q: AuditQuery): Promise<AuditStats> {
    const rows = this.matching(q);
    const tally = <K>(keyOf: (r: AuditRecord) => K) => {
      const m = new Map<K, number>();
      for (const r of rows) m.set(keyOf(r), (m.get(keyOf(r)) ?? 0) + 1);
      return m;
    };
    const byArea = [...tally((r) => r.area)].map(([key, count]) => ({ key, count }));
    const byActor = [...tally((r) => r.actor?.id ?? "")].map(([key, count]) => ({
      key,
      name: key === "" ? null : (this.names[key] ?? null),
      count,
    }));
    const byDay = [...tally((r) => r.at.slice(0, 10))].map(([day, count]) => ({ day, count }));
    return { byArea, byActor, byDay };
  }

  async count(q: AuditQuery): Promise<number> {
    return this.matching(q).length;
  }

  async getSettings(): Promise<AuditSettings> {
    this.settingsReads += 1;
    return structuredClone(this.settings);
  }

  async putSettings(s: AuditSettings): Promise<void> {
    this.settings = structuredClone(s);
  }

  async purge(area: string | "*", olderThan: Date): Promise<number> {
    const cutoff = olderThan.toISOString();
    const before = this.rows.length;
    this.rows = this.rows.filter((r) => !((area === "*" || r.area === area) && r.at < cutoff));
    return before - this.rows.length;
  }
}

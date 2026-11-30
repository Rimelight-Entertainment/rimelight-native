/**
 * Single-use live tickets (Space CV.3, decision 0045), kept in a Durable Object's SQLite storage. The canvas rooms and
 * the mail ticket room both use it, so the storage, the expiry (TICKET_TTL_MS) and the single use are one rule. A
 * ticket is removed when it is presented, whether or not it is still valid. Pure over a SQL-like handle, so it is tested
 * without a Durable Object.
 */
import { newHexId, TICKET_TTL_MS } from "./canvas-room-logic.ts";

/** The part of a Durable Object's SQL storage that tickets use (SqlStorage satisfies it). */
export type TicketSql = {
  exec(query: string, ...bindings: unknown[]): { toArray(): Record<string, unknown>[] };
};

const TICKETS_TABLE =
  "CREATE TABLE IF NOT EXISTS tickets (ticket TEXT PRIMARY KEY, data TEXT NOT NULL, expires_at INTEGER NOT NULL)";

/** Creates the tickets table. Call it once, when the Durable Object starts. */
export function createTicketTable(sql: TicketSql): void {
  sql.exec(TICKETS_TABLE);
}

/** Stores data under a new random ticket that lasts TICKET_TTL_MS, and returns the ticket. */
export function issueTicket(sql: TicketSql, data: object, now: number): string {
  const ticket = newHexId(32);
  sql.exec("DELETE FROM tickets WHERE expires_at < ?", now);
  sql.exec(
    "INSERT INTO tickets (ticket, data, expires_at) VALUES (?, ?, ?)",
    ticket,
    JSON.stringify(data),
    now + TICKET_TTL_MS,
  );
  return ticket;
}

/**
 * Single use: the ticket is removed whether or not it is valid. Returns the data it was issued with, or null when the
 * ticket is unknown, already used, or expired.
 */
export function redeemTicket<T>(sql: TicketSql, ticket: string, now: number): T | null {
  const found = sql.exec("SELECT data, expires_at FROM tickets WHERE ticket = ?", ticket).toArray();
  sql.exec("DELETE FROM tickets WHERE ticket = ?", ticket);
  const row = found[0];
  if (row === undefined || Number(row["expires_at"]) < now) return null;
  return JSON.parse(String(row["data"])) as T;
}

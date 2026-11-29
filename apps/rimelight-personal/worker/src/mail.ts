import { env as workerEnv } from "cloudflare:workers";
import { eq } from "drizzle-orm";
import { Hono } from "hono";
import { z } from "zod";
import {
  createMailApi,
  notifyStored,
  type InboxId,
  type MailContext,
  type MailEnv,
  type MailHost,
  type StoredMessage,
} from "@rimelight/mail";
import { db } from "#db";
import { mailInboxes } from "#db/schema";
import { ownerId } from "#api/lib/owner";

/** The catch-all row's address. It is a marker: the catch-all takes every address on DOMAINS. */
const CATCHALL_ADDRESS = "*";

/** The body of both routes that create a named inbox: POST /registry and POST /registry/promote. */
const namedInboxBody = z.object({
  address: z.email(),
  displayName: z.string().min(1).max(120).optional(),
});

/** The domains this instance receives mail for, from the comma-separated DOMAINS variable. */
function configuredDomains(e: Env): string[] {
  return String(e.DOMAINS ?? "")
    .split(",")
    .map((d) => d.trim().toLowerCase())
    .filter(Boolean);
}

function domainOf(address: string): string {
  return address.slice(address.lastIndexOf("@") + 1).toLowerCase();
}

/** The catch-all inbox id, created the first time it is needed. */
async function catchAllId(): Promise<InboxId> {
  const find = () =>
    db
      .select({ id: mailInboxes.id })
      .from(mailInboxes)
      .where(eq(mailInboxes.kind, "catchall"))
      .limit(1);
  const [existing] = await find();
  if (existing) return existing.id;
  await db
    .insert(mailInboxes)
    .values({ id: crypto.randomUUID(), address: CATCHALL_ADDRESS, displayName: "Catch-all", kind: "catchall" })
    .onConflictDoNothing();
  const [created] = await find();
  if (!created) throw new Error("catch-all inbox could not be created");
  return created.id;
}

/** Every inbox id in the registry, for the scheduled send. */
export async function allInboxIds(): Promise<InboxId[]> {
  const rows = await db.select({ id: mailInboxes.id }).from(mailInboxes);
  return rows.map((r) => r.id);
}

/** The Personal MailHost: recipients and send-as come from the mail_inboxes registry. */
export function personalMailHost(e: Env): MailHost {
  const inboxRow = async (inboxId: InboxId) => {
    const [row] = await db.select().from(mailInboxes).where(eq(mailInboxes.id, inboxId)).limit(1);
    return row;
  };

  return {
    async resolveRecipient(address) {
      const lower = address.trim().toLowerCase();
      const [exact] = await db
        .select({ id: mailInboxes.id })
        .from(mailInboxes)
        .where(eq(mailInboxes.address, lower))
        .limit(1);
      if (exact) return [exact.id];
      if (!configuredDomains(e).includes(domainOf(lower))) return [];
      return [await catchAllId()];
    },
    async sendAsAddresses(inboxId) {
      const row = await inboxRow(inboxId);
      if (!row || row.kind !== "named") return [];
      return [{ name: row.displayName ?? undefined, address: row.address }];
    },
    async allowsSendAs(inboxId, address) {
      const row = await inboxRow(inboxId);
      if (!row) return false;
      const lower = address.trim().toLowerCase();
      if (row.kind === "catchall") return configuredDomains(e).includes(domainOf(lower));
      return row.address === lower;
    },
    async onStored(inboxId, message: StoredMessage) {
      await notifyStored(e as unknown as MailEnv, [ownerId()], inboxId, message);
    },
  };
}

/** Creates a named inbox from the request body. Both routes share it, so the validation and defaults are the same. */
async function createNamedInbox(c: MailContext): Promise<Response> {
  const parsed = namedInboxBody.safeParse(await c.req.json().catch(() => undefined));
  if (!parsed.success) return c.json({ error: "invalid_body" }, 400);
  return addNamedInbox(c, parsed.data.address, parsed.data.displayName);
}

/** Creates a named inbox for an address on a configured domain. */
async function addNamedInbox(c: MailContext, address: string, displayName?: string): Promise<Response> {
  const lower = address.trim().toLowerCase();
  if (!configuredDomains(workerEnv).includes(domainOf(lower))) {
    return c.json({ error: "domain_not_configured" }, 400);
  }
  const [existing] = await db
    .select({ id: mailInboxes.id })
    .from(mailInboxes)
    .where(eq(mailInboxes.address, lower))
    .limit(1);
  if (existing) return c.json({ error: "address_exists" }, 409);
  const row = {
    id: crypto.randomUUID(),
    address: lower,
    displayName: displayName ?? null,
    kind: "named" as const,
  };
  await db.insert(mailInboxes).values(row);
  return c.json({ inbox: row }, 201);
}

/**
 * The mail API, mounted at /api/mail. The inbox routes come from @rimelight/mail; the registry routes manage which
 * addresses exist. Access already guards /api, and this instance has one owner, so every user may access every inbox.
 */
export function personalMailApi(): Hono<{ Bindings: MailEnv }> {
  const app = createMailApi({
    host: personalMailHost(workerEnv),
    listInboxes: async () => {
      const rows = await db.select().from(mailInboxes);
      return rows.map((r) => ({
        id: r.id,
        address: { name: r.displayName ?? undefined, address: r.address },
        kind: r.kind,
      }));
    },
    canAccess: async () => true,
    userKey: () => ownerId(),
  });

  // Registry: which addresses exist. Deleting an inbox removes its row only; stored messages are not touched.

  app.get("/registry", async (c) => {
    const inboxes = await db.select().from(mailInboxes);
    return c.json({ inboxes });
  });

  app.post("/registry", async (c) => {
    return createNamedInbox(c);
  });

  app.delete("/registry", async (c) => {
    const id = c.req.query("id");
    if (!id) return c.json({ error: "missing_id" }, 400);
    await db.delete(mailInboxes).where(eq(mailInboxes.id, id));
    return c.json({ ok: true });
  });

  // Promote a catch-all address: give it a named inbox, so new mail for it no longer lands in the catch-all.
  // Mail already stored in the catch-all stays there.

  app.post("/registry/promote", async (c) => {
    return createNamedInbox(c);
  });

  return app;
}

import type { Context, MiddlewareHandler } from "hono";
import { routePath } from "hono/route";
import type { AuditEventInput, Recorder } from "./types.ts";

export type RequestMeta = { ip: string | null; userAgent: string | null; requestId: string };

/** IP, user agent and request id for a request: cf-connecting-ip, user-agent, and cf-ray (or a generated id). */
export function requestMeta(c: Context): RequestMeta {
  return {
    ip: c.req.header("cf-connecting-ip") ?? null,
    userAgent: c.req.header("user-agent") ?? null,
    requestId: c.req.header("cf-ray") ?? crypto.randomUUID(),
  };
}

export type AuditMiddlewareOptions = {
  record: Recorder;
  area: string;
  actor: (c: Context) => string | null;
  action?: (c: Context) => string | null;
  target?: (c: Context) => { kind: string; id: string } | null;
};

const WRITE_METHODS = new Set(["POST", "PUT", "PATCH", "DELETE"]);

/** The value of the first `:param` segment of a route pattern, read from the matching request path segment. */
export function firstRouteParam(pattern: string, path: string): string | null {
  const patternParts = pattern.split("/");
  const pathParts = path.split("/");
  for (let i = 0; i < patternParts.length; i += 1) {
    if (patternParts[i]?.startsWith(":")) {
      const raw = pathParts[i];
      if (raw === undefined || raw === "") return null;
      try {
        return decodeURIComponent(raw);
      } catch {
        return raw;
      }
    }
  }
  return null;
}

/**
 * Records one event after a successful (2xx) write request. Defaults: action `${method} ${routePath}` lower-cased
 * method, target kind "route" with the first route parameter (or the path) as id. Recording goes through
 * executionCtx.waitUntil when the runtime provides it, so the response is not held up.
 */
export function auditMiddleware(opts: AuditMiddlewareOptions): MiddlewareHandler {
  return async (c, next) => {
    await next();
    const method = c.req.method.toUpperCase();
    const status = c.res.status;
    if (!WRITE_METHODS.has(method) || status < 200 || status > 299) return;

    const meta = requestMeta(c);
    const explicitTarget = opts.target?.(c) ?? null;
    const pattern = routePath(c, -1);
    const target = explicitTarget ?? {
      kind: "route",
      id: firstRouteParam(pattern, c.req.path) ?? c.req.path,
    };
    const event: AuditEventInput = {
      actorId: opts.actor(c),
      area: opts.area,
      action: opts.action?.(c) ?? `${method.toLowerCase()} ${pattern}`,
      targetKind: target.kind,
      targetId: target.id,
      ip: meta.ip,
      userAgent: meta.userAgent,
      requestId: meta.requestId,
    };

    const pending = opts.record(event);
    try {
      c.executionCtx.waitUntil(pending);
    } catch {
      // No execution context (tests, Node): wait for the write instead.
      await pending;
    }
  };
}

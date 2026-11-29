import type { AuthVerdict } from "../types.ts";

type Method = "spf" | "dkim" | "dmarc";

const SPF_VALUES: readonly AuthVerdict["spf"][] = ["pass", "fail", "softfail", "neutral", "none"];
const DKIM_DMARC_VALUES: readonly ("pass" | "fail" | "none")[] = ["pass", "fail", "none"];

/** Finds the first `method=result` token in an Authentication-Results header, or undefined. */
function findResult(header: string, method: Method): string | undefined {
  for (const segment of header.split(";")) {
    const match = /^\s*([a-z]+)\s*=\s*([a-z]+)/i.exec(segment);
    const name = match?.[1];
    const value = match?.[2];
    if (name && value && name.toLowerCase() === method) {
      return value.toLowerCase();
    }
  }
  return undefined;
}

function normalize<T extends string>(value: string | undefined, allowed: readonly T[]): T {
  const found = allowed.find((candidate) => candidate === value);
  return found ?? ("none" as T);
}

/** The only authserv-id Cloudflare Email Routing writes into the headers it adds. */
export const CLOUDFLARE_AUTHSERV_ID = "mx.cloudflare.net";

/**
 * The authserv-id of an Authentication-Results value: the first token after comments are removed,
 * without its version number. Comparison is done by the caller, case-insensitively.
 */
export function authservIdOf(value: string): string {
  const withoutComments = value.replace(/\([^)]*\)/g, " ");
  const beforeResults = withoutComments.split(";")[0] ?? "";
  return beforeResults.trim().split(/\s+/)[0] ?? "";
}

/**
 * Only the first Authentication-Results header is trusted, and only when its authserv-id is exactly
 * mx.cloudflare.net (case-insensitive). Email Routing prepends its own header. Any other header
 * may come from the sender, including a forged header placed above the real one, so those give null.
 */
export function trustedAuthResults(headers: readonly { key: string; value: string }[]): string | null {
  const first = headers.find((h) => h.key === "authentication-results");
  if (!first) return null;
  return authservIdOf(first.value).toLowerCase() === CLOUDFLARE_AUTHSERV_ID ? first.value : null;
}

/**
 * The value of the topmost Authentication-Results header, without checking its authserv-id.
 * Prefer trustedAuthResults; this is kept for callers that do their own check.
 */
export function topmostAuthResults(headers: readonly { key: string; value: string }[]): string | null {
  return headers.find((h) => h.key === "authentication-results")?.value ?? null;
}

/** Parses the spf, dkim and dmarc results from an Authentication-Results header. Missing results are "none". */
export function parseAuthResults(headerValue: string | null): AuthVerdict {
  const header = headerValue ?? "";
  return {
    spf: normalize(findResult(header, "spf"), SPF_VALUES),
    dkim: normalize(findResult(header, "dkim"), DKIM_DMARC_VALUES),
    dmarc: normalize(findResult(header, "dmarc"), DKIM_DMARC_VALUES),
  };
}

/** Returns a spam reason when authentication failed badly enough to route the message to spam. */
export function spamVerdict(v: AuthVerdict): string | undefined {
  if (v.dmarc === "fail") return "dmarc_fail";
  if (v.spf === "fail" && v.dkim === "fail") return "spf_dkim_fail";
  return undefined;
}

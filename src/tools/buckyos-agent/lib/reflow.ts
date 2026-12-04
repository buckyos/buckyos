// The address rules the Spider library (lib/site/) and the Desktop's Agent
// Browser share: the normalized URL, `<site>`, `<page>` (an article's id) and
// the match rules of a source. Rules: design/opendan/protocol/Agent Browser
// Protocol.md §5.1; both sides are checked against
// test/opendan/fixtures/reflow_vectors.json.

export class ReflowError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ReflowError";
  }
}

// ── site, normalized URL, page ─────────────────────────────────────────────

export interface ReflowAddress {
  /** The normalized URL. */
  url: string;
  /** Its host name: lower case, no port, no trailing dot. */
  host: string;
  /** Its path, as the normalized URL spells it (percent-encoded). */
  path: string;
  site: string;
  page: string;
}

/** `www.example.com` → `www-example-com`; a name without a dash gets `-host`. */
export function siteOfHost(host: string): string {
  const name = host.toLowerCase().replace(/\.$/, "");
  if (!/^[a-z0-9._-]+$/.test(name)) {
    throw new ReflowError(`unsupported host name: ${host}`);
  }
  const site = name.replaceAll(".", "-");
  return site.includes("-") ? site : `${site}-host`;
}

/** WHATWG serialization without fragment and credentials; http(s) only. */
export function normalizeUrl(
  input: string,
): { url: string; host: string; path: string } {
  let url: URL;
  try {
    url = new URL(input.trim());
  } catch {
    throw new ReflowError(`not a URL: ${input}`);
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    throw new ReflowError(`not an http(s) page: ${input}`);
  }
  url.hash = "";
  url.username = "";
  url.password = "";
  return {
    url: url.href,
    host: url.hostname.replace(/\.$/, ""),
    path: url.pathname,
  };
}

/** The first 16 hex characters of the SHA-256 of the normalized URL. */
export async function pageOf(normalizedUrl: string): Promise<string> {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(normalizedUrl),
  );
  return Array.from(
    new Uint8Array(digest).slice(0, 8),
    (b) => b.toString(16).padStart(2, "0"),
  ).join("");
}

export async function reflowAddress(input: string): Promise<ReflowAddress> {
  const { url, host, path } = normalizeUrl(input);
  return { url, host, path, site: siteOfHost(host), page: await pageOf(url) };
}

// ── match rules ────────────────────────────────────────────────────────────

/** `host` is a lower-case host name; `path` a pattern (none: every page of the host). */
export interface MatchRule {
  host: string;
  path?: string;
}

/** `*` matches any run of characters, `/` included; the rest is literal. */
export function pathMatches(pattern: string, path: string): boolean {
  const parts = pattern.split("*");
  if (parts.length === 1) return pattern === path;
  if (!path.startsWith(parts[0])) return false;
  let at = parts[0].length;
  for (const part of parts.slice(1, -1)) {
    const found = path.indexOf(part, at);
    if (found < 0) return false;
    at = found + part.length;
  }
  const last = parts[parts.length - 1];
  return path.length - at >= last.length && path.endsWith(last);
}

/** Whether one of the rules takes the address: a source's `match` of a reading site is a list of them. */
export function rulesMatch(
  rules: MatchRule[],
  address: { host: string; path: string },
): boolean {
  return rules.some((rule) =>
    rule.host === address.host && pathMatches(rule.path ?? "/*", address.path)
  );
}

/** The web type of a file by its extension: what it is stored in a bucket and served with. */
export function contentTypeOf(name: string): string {
  const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1).toLowerCase() : "";
  switch (ext) {
    case "html":
    case "htm":
      return "text/html; charset=utf-8";
    case "js":
    case "mjs":
      return "text/javascript; charset=utf-8";
    case "css":
      return "text/css; charset=utf-8";
    case "json":
    case "map":
      return "application/json";
    case "txt":
    case "md":
      return "text/plain; charset=utf-8";
    case "svg":
      return "image/svg+xml";
    case "png":
      return "image/png";
    case "jpg":
    case "jpeg":
      return "image/jpeg";
    case "gif":
      return "image/gif";
    case "webp":
      return "image/webp";
    case "avif":
      return "image/avif";
    case "ico":
      return "image/x-icon";
    case "woff":
      return "font/woff";
    case "woff2":
      return "font/woff2";
    case "ttf":
      return "font/ttf";
    case "wasm":
      return "application/wasm";
    case "pdf":
      return "application/pdf";
    case "eml":
      return "message/rfc822";
    case "mhtml":
    case "mht":
      return "multipart/related";
    default:
      return "application/octet-stream";
  }
}

export function errorCode(err: unknown): string | undefined {
  const code = (err as { code?: unknown } | null)?.code;
  return typeof code === "string" ? code : undefined;
}

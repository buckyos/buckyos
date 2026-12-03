import {
  contentTypeOf,
  normalizeUrl,
  pathMatches,
  reflowAddress,
  ReflowError,
  rulesMatch,
  siteOfHost,
} from "./reflow.ts";

function assertEquals(actual: unknown, expected: unknown, what = ""): void {
  const actualJson = JSON.stringify(actual);
  const expectedJson = JSON.stringify(expected);
  if (actualJson !== expectedJson) {
    throw new Error(`${what} expected ${expectedJson}, got ${actualJson}`);
  }
}

async function assertRejects(fn: () => Promise<unknown>, includes: string): Promise<ReflowError> {
  try {
    await fn();
  } catch (err) {
    if (!(err instanceof ReflowError) || !err.message.includes(includes)) {
      throw new Error(`expected a ReflowError with ${JSON.stringify(includes)}, got ${err}`);
    }
    return err;
  }
  throw new Error(`expected a ReflowError with ${JSON.stringify(includes)}`);
}

// The vectors the Desktop's Agent Browser is checked against as well.
const VECTORS = JSON.parse(
  await Deno.readTextFile(
    new URL("../../../../doc/opendan/protocol/fixtures/reflow_vectors.json", import.meta.url),
  ),
) as {
  normalize: { url: string; normalized: string; site: string; page: string }[];
  invalid: string[];
  match: { manifest_match: { host: string; path?: string }[]; url: string; matches: boolean }[];
};

Deno.test("site, normalized URL and page follow the shared vectors", async () => {
  for (const vector of VECTORS.normalize) {
    const address = await reflowAddress(vector.url);
    assertEquals([address.url, address.site, address.page], [vector.normalized, vector.site, vector.page], vector.url);
  }
  for (const url of VECTORS.invalid) {
    await assertRejects(() => reflowAddress(url), "");
  }
});

Deno.test("match rules follow the shared vectors", async () => {
  for (const vector of VECTORS.match) {
    assertEquals(
      rulesMatch(vector.manifest_match, await reflowAddress(vector.url)),
      vector.matches,
      `${JSON.stringify(vector.manifest_match)} ${vector.url}`,
    );
  }
});

Deno.test("a site is a host name with dashes; one without a dash gets -host", () => {
  assertEquals(siteOfHost("www.facebook.com"), "www-facebook-com");
  assertEquals(siteOfHost("localhost"), "localhost-host");
  assertEquals(siteOfHost("WWW.Example.com."), "www-example-com");
  assertEquals(normalizeUrl("https://www.example.com:443/a#b").url, "https://www.example.com/a");
  assertEquals(pathMatches("/news/*", "/news/2026/a"), true);
  assertEquals(pathMatches("/news/*", "/news"), false);
  for (const host of ["[::1]", "a/b", "a b", ""]) {
    try {
      siteOfHost(host);
    } catch (err) {
      if (err instanceof ReflowError) continue;
    }
    throw new Error(`${host} must not be a site`);
  }
});

Deno.test("files are served with their web types", () => {
  assertEquals(contentTypeOf("index.html"), "text/html; charset=utf-8");
  assertEquals(contentTypeOf("fetch.mjs"), "text/javascript; charset=utf-8");
  assertEquals(contentTypeOf("a/b/style.CSS"), "text/css; charset=utf-8");
  assertEquals(contentTypeOf("site.json"), "application/json");
  assertEquals(contentTypeOf("blob"), "application/octet-stream");
});

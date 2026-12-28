// `ctx.jsonld`: the schema.org nodes of a page (JSON-LD, found the way the Agent browser's page hint finds
// articles: top level, arrays, `@graph`) as records: `Product` / `Offer` / `AggregateOffer` as `cyprod`
// data, `Event` as `cyevent` data (CYFS 标准对象 §20, §22). Mechanical, no model. Prices become integers in
// the currency's minor unit.

import { ndn } from "buckyos";
import type { RecordDraft } from "./types.ts";

// deno-lint-ignore no-explicit-any
type Node = Record<string, any>;
type Money = { amount: number; currency: string };

const PRODUCTS = ["Product", "ProductModel", "IndividualProduct", "ProductGroup"];
const EVENTS = [
  "Event",
  "BusinessEvent",
  "ChildrensEvent",
  "ComedyEvent",
  "CourseInstance",
  "DanceEvent",
  "EducationEvent",
  "ExhibitionEvent",
  "Festival",
  "FoodEvent",
  "Hackathon",
  "LiteraryEvent",
  "MusicEvent",
  "PublicationEvent",
  "SaleEvent",
  "ScreeningEvent",
  "SocialEvent",
  "SportsEvent",
  "TheaterEvent",
  "VisualArtsEvent",
];

const AVAILABILITY: Record<string, string> = {
  InStock: "in_stock",
  InStoreOnly: "in_stock",
  OnlineOnly: "in_stock",
  LimitedAvailability: "limited",
  OutOfStock: "out_of_stock",
  SoldOut: "out_of_stock",
  PreOrder: "preorder",
  PreSale: "preorder",
  BackOrder: "backorder",
  Discontinued: "discontinued",
};
const CONDITION: Record<string, string> = {
  NewCondition: "new",
  UsedCondition: "used",
  RefurbishedCondition: "refurbished",
  DamagedCondition: "damaged",
};
const EVENT_STATUS: Record<string, string> = {
  EventScheduled: "confirmed",
  EventRescheduled: "confirmed",
  EventMovedOnline: "confirmed",
  EventCancelled: "cancelled",
  EventPostponed: "postponed",
};
const ATTENDANCE: Record<string, string> = {
  OfflineEventAttendanceMode: "offline",
  OnlineEventAttendanceMode: "online",
  MixedEventAttendanceMode: "mixed",
};

const isNode = (value: unknown): value is Node => !!value && typeof value === "object" && !Array.isArray(value);
const list = (value: unknown): unknown[] => value === undefined || value === null ? [] : [value].flat();
const typesOf = (node: Node): string[] => list(node["@type"]).map((t) => String(t).replace(/^https?:\/\/schema\.org\//, ""));
/** `https://schema.org/InStock` → `InStock`. */
const enumName = (value: unknown): string => String(isNode(value) ? value["@id"] ?? value.name ?? "" : value ?? "")
  .replace(/^https?:\/\/schema\.org\//, "").trim();
const text = (value: unknown): string | undefined => {
  if (typeof value === "string") return value;
  if (typeof value === "number") return String(value);
  if (isNode(value)) return text(value.name ?? value["@value"]);
  if (Array.isArray(value)) return text(value[0]);
  return undefined;
};
const line = (value: unknown, max: number) => ndn.cleanLine(text(value), max) as string | undefined;

function absolute(value: unknown, base: string | undefined): string | undefined {
  const href = typeof value === "string" ? value : isNode(value) ? value.url ?? value.contentUrl ?? value["@id"] : undefined;
  if (typeof href !== "string" || !href.trim()) return undefined;
  try {
    const url = new URL(href.trim(), base);
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : undefined;
  } catch {
    return undefined;
  }
}

/** Every node of the page's JSON-LD, nested ones included (`@graph`, arrays, `itemListElement.item`). */
export function jsonldNodes(doc: Document): Node[] {
  const out: Node[] = [];
  const walk = (value: unknown, depth: number) => {
    if (depth > 6) return;
    if (Array.isArray(value)) return value.forEach((item) => walk(item, depth + 1));
    if (!isNode(value)) return;
    if (value["@type"]) out.push(value);
    walk(value["@graph"], depth + 1);
    if (value.mainEntity) walk(value.mainEntity, depth + 1);
    for (const element of list(value.itemListElement)) walk(isNode(element) && element.item ? element.item : element, depth + 1);
  };
  for (const script of Array.from(doc.querySelectorAll('script[type="application/ld+json"]'))) {
    try {
      walk(JSON.parse((script as Element).textContent ?? ""), 0);
    } catch {
      // A page with a broken block still has the others.
    }
  }
  return out;
}

function money(price: unknown, currency: unknown): Money | undefined {
  if (price === undefined || price === null || currency === undefined) return undefined;
  if (typeof price !== "number" && typeof price !== "string") return undefined;
  return ndn.moneyFromDecimal(price, String(currency)) ?? undefined;
}

function offerMoney(offer: Node): Money | undefined {
  const spec = list(offer.priceSpecification).find((s) => isNode(s) && !/List|Strikethrough/i.test(enumName(s.priceType))) as
    | Node
    | undefined;
  return money(offer.price ?? spec?.price, offer.priceCurrency ?? spec?.priceCurrency);
}

function listPrice(offer: Node): Money | undefined {
  const spec = list(offer.priceSpecification).find((s) => isNode(s) && /List|Strikethrough/i.test(enumName(s.priceType))) as
    | Node
    | undefined;
  return spec ? money(spec.price, spec.priceCurrency ?? offer.priceCurrency) : undefined;
}

function shipping(offer: Node): Money | undefined {
  for (const details of list(offer.shippingDetails)) {
    if (!isNode(details)) continue;
    const rate = isNode(details.shippingRate) ? details.shippingRate : undefined;
    const found = rate && money(rate.value, rate.currency ?? offer.priceCurrency);
    if (found) return found;
  }
  return undefined;
}

/** Offers of a product or tickets of an event: one price, or a range when the source shows no single one. */
function priceSet(offers: Node[]): { price?: Money; low_price?: Money; high_price?: Money; first?: Node } {
  const aggregate = offers.find((o) => typesOf(o).includes("AggregateOffer"));
  if (aggregate) {
    const inner = list(aggregate.offers).filter(isNode) as Node[];
    const low = money(aggregate.lowPrice, aggregate.priceCurrency);
    const high = money(aggregate.highPrice, aggregate.priceCurrency);
    if (low && high && low.amount === high.amount) return { price: low, first: inner[0] ?? aggregate };
    if (low || high) return { low_price: low, high_price: high, first: inner[0] ?? aggregate };
    return priceSet(inner);
  }
  const priced = offers.map((o) => ({ offer: o, money: offerMoney(o) })).filter((o) => o.money);
  if (!priced.length) return { first: offers[0] };
  const amounts = new Set(priced.map((o) => o.money!.amount));
  const currencies = new Set(priced.map((o) => o.money!.currency));
  if (amounts.size === 1 || currencies.size > 1) return { price: priced[0].money, first: priced[0].offer };
  const sorted = [...priced].sort((a, b) => a.money!.amount - b.money!.amount);
  return { low_price: sorted[0].money, high_price: sorted[sorted.length - 1].money, first: sorted[0].offer };
}

function siteOf(url: string | undefined): string | undefined {
  return url ? ndn.recordSiteOf(url) as string | undefined : undefined;
}

function language(pageLang: string | undefined, node: Node): string | undefined {
  const tag = text(node.inLanguage) ?? pageLang;
  return tag && /^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*$/.test(tag.trim()) ? tag.trim() : undefined;
}

function images(node: Node, base: string | undefined): string[] {
  const urls = list(node.image).map((image) => absolute(image, base)).filter((u): u is string => !!u);
  return [...new Set(urls)].slice(0, 9);
}

function variantOf(node: Node): Record<string, string> | undefined {
  const variant: Record<string, string> = {};
  for (const key of ["color", "size", "material", "pattern"]) {
    const value = line(node[key], 120);
    if (value) variant[key] = value;
  }
  for (const property of list(node.additionalProperty)) {
    if (Object.keys(variant).length >= 8 || !isNode(property)) continue;
    const name = line(property.name, 64);
    const value = line(property.value, 120);
    if (name && value && !(name in variant)) variant[name] = value;
  }
  return Object.keys(variant).length ? variant : undefined;
}

function productOf(node: Node, pageLang: string | undefined, base: string | undefined): RecordDraft | null {
  const offers = list(node.offers).filter(isNode) as Node[];
  const prices = priceSet(offers);
  const first = prices.first ?? {};
  const url = absolute(node.url, base) ?? absolute(first.url, base) ?? base;
  const site = siteOf(url);
  const name = line(node.name, 300);
  if (!url || !site || !name) return null;
  const rating = isNode(node.aggregateRating) ? node.aggregateRating : undefined;
  const ratingValue = Number(rating?.ratingValue);
  const best = Number(rating?.bestRating ?? 5);
  const gtin = ["gtin14", "gtin13", "gtin12", "gtin8", "gtin", "isbn"].map((k) => ndn.normalizeGtin(text(node[k])))
    .find(Boolean);
  const offer = {
    price: prices.price,
    low_price: prices.low_price,
    high_price: prices.high_price,
    list_price: listPrice(first),
    availability: AVAILABILITY[enumName(first.availability)],
    condition: CONDITION[enumName(first.itemCondition ?? node.itemCondition)],
    seller: line(first.seller, 120),
    shipping: shipping(first),
  };
  const data = ndn.pruneEmpty({
    site,
    site_id: line(node.sku ?? node.productID ?? first.sku, 128),
    url,
    name,
    brand: line(node.brand ?? node.manufacturer, 120),
    mpn: line(node.mpn, 64),
    gtin,
    variant: variantOf(node),
    category: line(list(node.category).map(text).filter(Boolean).join(" > "), 300),
    offer,
    rating_permille: Number.isFinite(ratingValue) && best > 0
      ? Math.max(0, Math.min(1000, Math.round(ratingValue / best * 1000)))
      : undefined,
    lang: language(pageLang, node),
  });
  return { type: "product", data, images: images(node, base), via: "jsonld" };
}

/** `2026-12-12T18:30:00-08:00` → the wall clock and a zone that keeps the instant exact. */
function when(value: unknown): { date: string } | { local: string; tz?: string } | null {
  const s = text(value)?.trim();
  if (!s) return null;
  if (/^\d{4}-\d{2}-\d{2}$/.test(s)) return ndn.isRecordDate(s) ? { date: s } : null;
  const m = /^(\d{4}-\d{2}-\d{2})[T ](\d{2}):(\d{2})(?::(\d{2}))?(?:\.\d+)?(Z|[+-]\d{2}:?\d{2})?$/.exec(s);
  if (!m) return null;
  const local = `${m[1]}T${m[2]}:${m[3]}:${m[4] ?? "00"}`;
  if (!ndn.isLocalDatetime(local)) return null;
  const offset = m[5];
  if (!offset) return { local };
  if (offset === "Z") return { local, tz: "UTC" };
  const sign = offset[0] === "-" ? -1 : 1;
  const [h, mi] = [Number(offset.slice(1, 3)), Number(offset.slice(-2))];
  if (mi === 0) return { local, tz: h === 0 ? "UTC" : `Etc/GMT${sign > 0 ? "-" : "+"}${h}` };
  // A zone off the whole hour: the same instant in UTC.
  const utc = new Date(Date.parse(`${local}Z`) - sign * (h * 60 + mi) * 60_000).toISOString().slice(0, 19);
  return { local: utc, tz: "UTC" };
}

/** Whether `part` is already a word or words of `text` (a street address that holds the city, as Eventbrite's do). */
function mentions(text: string, part: string): boolean {
  const escaped = part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(^|[^\\p{L}\\p{N}])${escaped}($|[^\\p{L}\\p{N}])`, "iu").test(text);
}

function placeOf(value: unknown): Node | undefined {
  const place = list(value).find((p) => isNode(p) && !typesOf(p).includes("VirtualLocation")) as Node | undefined;
  if (!place) return undefined;
  const address = isNode(place.address) ? place.address : undefined;
  const street = line(address?.streetAddress, 300);
  const locality = line(address?.addressLocality, 120);
  const region = line(address?.addressRegion, 120);
  const postal = line(address?.postalCode, 32);
  const countryText = line(address?.addressCountry, 60);
  const country = countryText && /^[A-Za-z]{2}$/.test(countryText) ? countryText.toUpperCase() : undefined;
  const oneLine = address
    ? [locality, [region, postal].filter(Boolean).join(" "), country ? undefined : countryText].reduce(
      (parts: string[], part) => part && !parts.some((done) => mentions(done, part)) ? [...parts, part] : parts,
      street ? [street] : [],
    ).join(", ")
    : line(place.address, 500);
  const lat = Number(place.geo?.latitude);
  const lon = Number(place.geo?.longitude);
  const geo = Number.isFinite(lat) && Number.isFinite(lon) && Math.abs(lat) <= 90 && Math.abs(lon) <= 180
    ? { lat: Math.round(lat * 1e6) / 1e6, lon: Math.round(lon * 1e6) / 1e6 }
    : undefined;
  const placed = ndn.pruneEmpty({
    name: line(place.name, 300),
    address: ndn.cleanLine(oneLine, 500),
    locality,
    region,
    country,
    postal_code: postal,
    geo,
  });
  return placed.name || placed.address ? placed : undefined;
}

function partyOf(value: unknown, base: string | undefined, role?: string): Node | undefined {
  const node = isNode(value) ? value : typeof value === "string" ? { name: value } : undefined;
  if (!node) return undefined;
  const party = ndn.pruneEmpty({
    name: line(node.name, 200),
    email: ndn.cleanLine(text(node.email)?.replace(/^mailto:/i, "").toLowerCase(), 254),
    url: absolute(node.url, base),
    role,
  });
  return party.name || party.email || party.url ? party : undefined;
}

/** `<site>/<the event's number>`, or the normalized URL when the page gives no number (§5.4). */
function eventUid(node: Node, url: string, site: string): string {
  const id = text(node.identifier);
  if (id && /^[A-Za-z0-9._-]{1,128}$/.test(id)) return `${site}/${id}`;
  const digits = /(\d{5,})\/?$/.exec(new URL(url).pathname)?.[1];
  return digits ? `${site}/${digits}` : url;
}

function eventOf(node: Node, pageLang: string | undefined, base: string | undefined): RecordDraft | null {
  const url = absolute(node.url, base) ?? base;
  const site = siteOf(url);
  const title = line(node.name, 300);
  const start = when(node.startDate);
  if (!url || !site || !title || !start) return null;
  const end = when(node.endDate);
  const times: Node = "date" in start
    ? { all_day: true, start_date: start.date, end_date: end && "date" in end && end.date > start.date ? end.date : undefined }
    : {
      start: start.local,
      end: end && "local" in end && (end.tz ?? start.tz) === start.tz && end.local >= start.local ? end.local : undefined,
      tz: start.tz,
    };
  const status = enumName(node.eventStatus);
  const online = list(node.location).find((p) => isNode(p) && typesOf(p).includes("VirtualLocation")) as Node | undefined;
  const offers = list(node.offers).filter(isNode) as Node[];
  const tickets = offers.slice(0, 10).map((offer) => {
    const prices = priceSet(typesOf(offer).includes("AggregateOffer") ? [offer] : [offer]);
    return ndn.pruneEmpty({
      name: line(offer.name, 120),
      price: prices.price,
      low_price: prices.low_price,
      high_price: prices.high_price,
      availability: AVAILABILITY[enumName(offer.availability)],
    });
  }).filter((ticket) => Object.keys(ticket).length);
  const data = ndn.pruneEmpty({
    uid: eventUid(node, url, site),
    url,
    title,
    summary: ndn.cleanPara(text(node.description), 1000),
    ...times,
    status: EVENT_STATUS[status],
    attendance: status === "EventMovedOnline" ? "online" : ATTENDANCE[enumName(node.eventAttendanceMode)],
    place: placeOf(node.location),
    online_url: absolute(online?.url, base),
    organizer: partyOf(list(node.organizer)[0], base),
    performers: list(node.performer ?? node.performers).slice(0, 50).map((p) => partyOf(p, base, "performer"))
      .filter(Boolean),
    tickets,
    categories: list(node.keywords ?? node.genre).map((c) => line(c, 120)).filter(Boolean).slice(0, 8),
    lang: language(pageLang, node),
  });
  return { type: "event", data, images: images(node, base), via: "jsonld" };
}

/** The products and events a page describes (`ctx.jsonld`). `base` is the page's URL. */
export function jsonldRecords(doc: Document, base?: string): RecordDraft[] {
  return nodeRecords(jsonldNodes(doc), base, doc.documentElement?.getAttribute("lang") ?? undefined);
}

/** The products and events of JSON-LD nodes read from a page (`base`, in `pageLang`). */
export function nodeRecords(nodes: unknown[], base?: string, pageLang?: string): RecordDraft[] {
  const out: RecordDraft[] = [];
  for (const node of nodes.filter(isNode)) {
    const types = typesOf(node);
    const record = types.some((t) => PRODUCTS.includes(t))
      ? productOf(node, pageLang, base)
      : types.some((t) => EVENTS.includes(t))
      ? eventOf(node, pageLang, base)
      : null;
    if (record) out.push(record);
  }
  return out;
}

import { ndn } from "buckyos";
import { loadDom } from "./extract.ts";
import { jsonldNodes, jsonldRecords } from "./jsonld.ts";
import { assertEquals } from "./testing.ts";

const page = (blocks: unknown[], lang = "en") =>
  `<html lang="${lang}"><head>${
    blocks.map((b) => `<script type="application/ld+json">${typeof b === "string" ? b : JSON.stringify(b)}</script>`).join("")
  }</head><body></body></html>`;

export const PRODUCT_LD = {
  "@context": "https://schema.org",
  "@type": "Product",
  name: "DJI Mini 4 Pro",
  sku: "CP.MA.00000735.01",
  gtin13: "6941565967305",
  brand: { "@type": "Brand", name: "DJI" },
  image: ["/img/mini4.jpg", "https://cdn.shop.example/img/mini4-side.jpg"],
  aggregateRating: { "@type": "AggregateRating", ratingValue: "4.6", reviewCount: "812" },
  offers: {
    "@type": "Offer",
    url: "https://shop.example/p/mini-4-pro",
    price: "759.00",
    priceCurrency: "USD",
    availability: "https://schema.org/InStock",
    itemCondition: "https://schema.org/NewCondition",
    seller: { "@type": "Organization", name: "Shop Example" },
    priceSpecification: { "@type": "UnitPriceSpecification", priceType: "https://schema.org/ListPrice", price: 799, priceCurrency: "USD" },
  },
};

export const EVENT_LD = {
  "@context": "https://schema.org",
  "@type": "MusicEvent",
  name: "Home Gardening Meetup",
  url: "https://www.eventbrite.com/e/home-gardening-meetup-tickets-1234567890",
  startDate: "2026-12-12T18:30:00-08:00",
  endDate: "2026-12-12T21:00:00-08:00",
  eventStatus: "https://schema.org/EventScheduled",
  eventAttendanceMode: "https://schema.org/OfflineEventAttendanceMode",
  description: "Bring seeds to swap.",
  location: {
    "@type": "Place",
    name: "Community Hall",
    address: { "@type": "PostalAddress", streetAddress: "1 Main St", addressLocality: "Palo Alto", addressRegion: "CA", postalCode: "94301", addressCountry: "US" },
    geo: { "@type": "GeoCoordinates", latitude: 37.44, longitude: -122.16 },
  },
  organizer: { "@type": "Organization", name: "Garden Club", url: "https://garden.example/" },
  performer: [{ "@type": "Person", name: "Kim" }],
  offers: [
    { "@type": "Offer", name: "General", price: "15", priceCurrency: "USD", availability: "https://schema.org/InStock" },
    { "@type": "AggregateOffer", name: "Donation", lowPrice: "0", highPrice: "50", priceCurrency: "USD" },
  ],
};

Deno.test("the nodes of a page: top level, lists, @graph, mainEntity; a block that is not JSON says nothing", async () => {
  const dom = await loadDom();
  const doc = dom.html(page([
    "{ not json",
    [{ "@type": "BreadcrumbList" }, { "@graph": [{ "@type": "WebPage", mainEntity: { "@type": "Product", name: "x" } }] }],
  ]));
  assertEquals(jsonldNodes(doc).map((n) => n["@type"]), ["BreadcrumbList", "WebPage", "Product"]);
});

Deno.test("a product page: money in minor units, list price, rating, the site from the address", async () => {
  const doc = (await loadDom()).html(page([{ "@graph": [{ "@type": "Organization", name: "Shop" }, PRODUCT_LD] }]));
  const [record] = jsonldRecords(doc, "https://www.shop.example/p/mini-4-pro?utm_source=x");
  assertEquals(record, {
    type: "product",
    data: {
      site: "shop.example",
      site_id: "CP.MA.00000735.01",
      url: "https://shop.example/p/mini-4-pro",
      name: "DJI Mini 4 Pro",
      brand: "DJI",
      gtin: "06941565967305",
      offer: {
        price: { amount: 75900, currency: "USD" },
        list_price: { amount: 79900, currency: "USD" },
        availability: "in_stock",
        condition: "new",
        seller: "Shop Example",
      },
      rating_permille: 920,
      lang: "en",
    },
    images: ["https://www.shop.example/img/mini4.jpg", "https://cdn.shop.example/img/mini4-side.jpg"],
    via: "jsonld",
  });
  assertEquals(ndn.recordKey("cyprod", record.data), "prod:shop.example/CP.MA.00000735.01");
  ndn.recordObjectFromJsonChecked("cyprod", record.data);
});

Deno.test("price ranges and yen: an AggregateOffer gives low and high, JPY has no minor unit", async () => {
  const doc = (await loadDom()).html(page([{
    "@type": "ProductGroup",
    name: "Tシャツ",
    url: "https://store.example.jp/t",
    offers: { "@type": "AggregateOffer", lowPrice: 1990, highPrice: "2,490", priceCurrency: "JPY" },
  }], "ja"));
  const [record] = jsonldRecords(doc, "https://store.example.jp/t");
  assertEquals(record.data.offer, { low_price: { amount: 1990, currency: "JPY" }, high_price: { amount: 2490, currency: "JPY" } });
  assertEquals(record.data.lang, "ja");
});

Deno.test("an event page: the offset kept as a zone, place, organizer, performers, tickets", async () => {
  const doc = (await loadDom()).html(page([EVENT_LD]));
  const [record] = jsonldRecords(doc, EVENT_LD.url);
  assertEquals(record.type, "event");
  assertEquals(record.data, {
    uid: "eventbrite.com/1234567890",
    url: EVENT_LD.url,
    title: "Home Gardening Meetup",
    summary: "Bring seeds to swap.",
    start: "2026-12-12T18:30:00",
    end: "2026-12-12T21:00:00",
    tz: "Etc/GMT+8",
    status: "confirmed",
    attendance: "offline",
    place: { name: "Community Hall", address: "1 Main St, Palo Alto, CA 94301", locality: "Palo Alto", region: "CA", country: "US", postal_code: "94301", geo: { lat: 37.44, lon: -122.16 } },
    organizer: { name: "Garden Club", url: "https://garden.example/" },
    performers: [{ name: "Kim", role: "performer" }],
    tickets: [
      { name: "General", price: { amount: 1500, currency: "USD" }, availability: "in_stock" },
      { name: "Donation", low_price: { amount: 0, currency: "USD" }, high_price: { amount: 5000, currency: "USD" } },
    ],
    lang: "en",
  });
  ndn.recordObjectFromJsonChecked("cyevent", record.data);
  const cancelled = (await loadDom()).html(page([{ ...EVENT_LD, eventStatus: "https://schema.org/EventCancelled" }]));
  assertEquals(jsonldRecords(cancelled, EVENT_LD.url)[0].data.status, "cancelled");
});

Deno.test("a street address that already holds the city and the region is not repeated", async () => {
  const location = {
    "@type": "Place",
    name: "HeartLab",
    address: { "@type": "PostalAddress", streetAddress: "3095 21st Street, San Francisco, CA 94110", addressLocality: "San Francisco", addressRegion: "CA", addressCountry: "US" },
  };
  const [record] = jsonldRecords((await loadDom()).html(page([{ ...EVENT_LD, location }])), EVENT_LD.url);
  assertEquals((record.data as { place: unknown }).place, {
    name: "HeartLab",
    address: "3095 21st Street, San Francisco, CA 94110",
    locality: "San Francisco",
    region: "CA",
    country: "US",
  });
});

// Shop Example (a sample of a shop source, not a real shop): what is in the owner's cart, and the owner's
// orders, through the Agent's browser with the owner's sign-in. A product in the cart is read from its public
// page: its JSON-LD when the page has one, the page's own markup when it does not. The cart is listed
// completely each time, so a product taken out of it is removed; orders are never judged gone. An order that
// reached its last state is not fetched again.

// deno-lint-ignore-file no-explicit-any
const FINAL = ["delivered", "cancelled", "returned", "refunded"];
const SHIPMENT: Record<string, string> = { shipped: "shipped", in_transit: "shipped", delivered: "delivered", returned: "returned" };

const cents = (text: string | null | undefined) => {
  const value = Number((text ?? "").replace(/[^0-9.]/g, ""));
  return text && Number.isFinite(value) ? Math.round(value * 100) : undefined;
};
const usd = (text: string | null | undefined) => {
  const amount = cents(text);
  return amount === undefined ? undefined : { amount, currency: "USD" };
};
const line = (el: Element | null | undefined) => el?.textContent?.replace(/\s+/g, " ").trim() || undefined;
const attr = (el: Element | null | undefined, name: string) => el?.getAttribute(name)?.trim() || undefined;

/** A product page without JSON-LD: the same fields its JSON-LD would give. */
function productFromPage(doc: any, url: string) {
  const main = doc.querySelector("main.product");
  if (!main) throw new SiteError("program", `${url}: no "main.product" in the page`);
  const abs = (href: string) => new URL(href, url).href;
  const rating = Number(attr(main.querySelector(".rating"), "data-value"));
  const gtin = attr(main, "data-gtin");
  return {
    type: "product",
    data: {
      site_id: attr(main, "data-sku"),
      url: attr(doc.querySelector('link[rel="canonical"]'), "href") ?? url,
      name: line(main.querySelector("h1.name")),
      brand: line(main.querySelector(".brand")),
      gtin: gtin ? gtin.padStart(14, "0") : undefined,
      offer: {
        price: usd(line(main.querySelector(".price-now"))),
        list_price: usd(line(main.querySelector(".price-was"))),
        availability: attr(main.querySelector(".stock"), "data-state"),
        condition: attr(main.querySelector(".condition"), "data-state"),
        seller: line(main.querySelector(".seller")),
      },
      rating_permille: Number.isFinite(rating) && rating > 0 ? Math.round(rating / 5 * 1000) : undefined,
      lang: doc.documentElement?.getAttribute("lang") || undefined,
    },
    images: [...main.querySelectorAll("img.gallery")].map((img: Element) => abs(img.getAttribute("src")!)),
    via: "dom",
  };
}

function orderFromPage(doc: any, url: string, documents: any[]) {
  const main = doc.querySelector("main.order");
  if (!main) throw new SiteError("program", `${url}: no "main.order" in the page`);
  const abs = (href: string | undefined) => href ? new URL(href, url).href : undefined;
  const ship = main.querySelector("address.ship-to");
  const part = (name: string) => line(ship?.querySelector(`.${name}`));
  const payment = main.querySelector(".payment");
  const charges = [...main.querySelectorAll("table.charges tr")].map((row: Element) => ({
    label: line(row.querySelector("th")),
    kind: attr(row, "data-kind"),
    amount: usd(line(row.querySelector("td"))),
  }));
  return {
    type: "order",
    data: {
      order_id: attr(main, "data-id"),
      url,
      placed_on: attr(main, "data-placed"),
      status: attr(main, "data-status"),
      seller: { name: "Shop Example" },
      items: [...main.querySelectorAll("li.item")].map((item: Element) => ({
        name: line(item.querySelector("a")),
        site_id: attr(item, "data-sku"),
        url: abs(attr(item.querySelector("a"), "href")),
        image: abs(attr(item.querySelector("img"), "src")),
        quantity: Number(attr(item, "data-qty") ?? 1),
        unit_price: usd(line(item.querySelector(".unit"))),
      })),
      total: usd(line(main.querySelector(".total td"))),
      charges,
      payments: payment ? [{ method: line(payment), last4: attr(payment, "data-last4"), amount: usd(line(main.querySelector(".total td"))) }] : [],
      ship_to: ship
        ? {
          name: part("name"),
          phone: part("phone")?.replace(/[^\d+]/g, ""),
          place: {
            address: [part("street"), part("city"), `${part("region") ?? ""} ${part("zip") ?? ""}`.trim()].filter(Boolean).join(", "),
            locality: part("city"),
            region: part("region"),
            postal_code: part("zip"),
            country: part("country"),
          },
        }
        : undefined,
      shipments: [...main.querySelectorAll(".shipment")].map((s: Element) => ({
        carrier: attr(s, "data-carrier"),
        tracking: attr(s, "data-tracking"),
        status: SHIPMENT[attr(s, "data-status") ?? ""],
        shipped_on: attr(s, "data-shipped"),
        expected_on: attr(s, "data-expected"),
        delivered_on: attr(s, "data-delivered"),
      })),
    },
    documents,
    via: "dom",
  };
}

export default async function extract(ctx: any) {
  const home = ctx.source.home_url;
  const records: any[] = [];

  const cart = await ctx.browser(null, "fetch.mjs", { url: `${home}cart` });
  const cartDoc = ctx.html(cart.html);
  if (cartDoc.querySelector('input[type="password"]')) throw new SiteError("auth", "Shop Example asks to sign in");
  const lines = [...cartDoc.querySelectorAll("ul.cart li.line a")];
  if (!cartDoc.querySelector("ul.cart")) throw new SiteError("program", `${home}cart: no "ul.cart" in the page`);
  for (const a of lines) {
    const url = new URL(a.getAttribute("href"), home).href;
    const page = await ctx.fetch(url);
    if (page.status !== 200) throw new SiteError("transient", `${url} answered HTTP ${page.status}`);
    const doc = ctx.html(page.text);
    const found = ctx.jsonld(doc, page.url).find((r: any) => r.type === "product");
    records.push({ ...(found ?? productFromPage(doc, page.url)), section: "cart" });
  }

  const done = new Set<string>(ctx.state?.done ?? []);
  const list = await ctx.browser(null, "fetch.mjs", { url: `${home}orders` });
  for (const a of ctx.html(list.html).querySelectorAll("a.order")) {
    const id = a.getAttribute("data-id");
    if (done.has(id)) continue;
    const url = new URL(a.getAttribute("href"), home).href;
    const links = [...ctx.html(list.html).querySelectorAll(`a.document[data-order="${id}"]`)].map((d: Element) => ({
      kind: d.getAttribute("data-kind"),
      number: d.getAttribute("data-number") ?? undefined,
      issued_on: d.getAttribute("data-issued") ?? undefined,
      name: d.textContent?.trim(),
      url: new URL(d.getAttribute("href")!, home).href,
    }));
    const got = await ctx.browser(null, "order.mjs", { url, documents: links });
    const order = orderFromPage(ctx.html(got.html), url, got.documents);
    records.push({ ...order, section: "orders" });
    if (FINAL.includes(order.data.status as string)) done.add(id);
  }

  return {
    list: [],
    items: [],
    records,
    sections: [{ section: "cart", complete: true }],
    state: { done: [...done].slice(-500) },
  };
}

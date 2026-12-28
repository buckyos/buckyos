# shop-example — a sample shop source (not a real shop)

A template for a shop the owner signs in to: the cart and the orders as records (`product`, `order`). `shop.example` does not exist; the fixtures are made up. Write a real one by changing the addresses and the selectors, then record its fixtures with `site try . --record`.

## How it is read

1. The cart, `<home>cart`, through the Agent's browser with the owner's cookies (`fetch.mjs`). A sign-in form instead of `ul.cart` ends the run as `auth`.
2. Each product in the cart from its public page with a plain request. The page's JSON-LD (`ctx.jsonld`) when it has a `Product`; otherwise the page's own markup (`main.product`, `data-sku`, `data-gtin`, `.price-now`, `.price-was`, `.stock[data-state]`, `.condition[data-state]`, `.seller`, `.rating[data-value]`, `img.gallery`), read into the same fields. The cart is declared listed completely (`sections`): a product taken out of it is removed.
3. The orders list, `<home>orders`, through the browser; each order not yet in its last state (`delivered`, `cancelled`, `returned`, `refunded`) is fetched again with `order.mjs`, which also fetches the order's documents (the list's `a.document`) with the owner's cookies and hands them back as `content_base64`. A document that is a page of the shop is kept as a single-file page (MHTML, `Page.captureSnapshot`). Orders are never judged gone.

Prices are US dollars written `$1,234.56`, turned into cents. The phone of the address is kept as digits and `+`.

Requests: two browser runs plus one per open order; one plain request per product in the cart, plus its pictures the first time.

## What to check

- `site try . --fixtures --no-translate`: 2 products (cart), 1 order with 2 items, 4 charges, a payment, the address, a shipment and the invoice (`documents`, a `cyfile`).
- The product page without JSON-LD gives the same object as the same page with it (`fixtures/variants/mini-4-pro-without-json-ld.html`); a field one of the two ways leaves out changes the ObjId and reads as a change.
- No field that changes on every visit (a counter, a "viewed N times", a session token in a URL): with four or more products in the cart, more than half changing in the same field fails the run as `program`.

## What goes wrong

- The shop asks to sign in again: `auth`, the owner signs in in the Agent's browser.
- The shop shows a bot check to the background tab: the run fails; space the syncs out (`every_secs`), never retry at once.
- A document larger than 8 MiB cannot come back from the browser (the run's result is at most 8 MiB): it is left out with a line in the log.

## Fixtures

`fixtures/index.json` has the two product pages and their pictures; `fixtures/browser/` the browser's answers (cart, orders, the order with its invoice). `fixtures/variants/` has the pages the tests change to: the price cut, the cart without the filters, the order delivered, the product page without JSON-LD.

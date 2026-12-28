import { ndn } from "buckyos";
import { mailParts, mailRecord } from "./mail.ts";
import { assertEquals } from "./testing.ts";

const PNG_BASE64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

/** A receipt: plain text and HTML, an inline logo, a remote tracking picture, a PDF attachment. */
export const RECEIPT_EML = [
  'From: "Shop Example" <Orders@Shop.example>',
  "To: Alice <alice@example.com>, team: bob@example.com, carol@example.com;",
  "Subject: =?UTF-8?B?5L2g5aW9?= Your receipt",
  "Date: Fri, 04 Dec 2026 10:00:00 +0000",
  "Message-ID: <m1@shop.example>",
  "References: <a@x> <b@x>",
  "In-Reply-To: <b@x>",
  "List-Id: <news.shop.example>",
  "MIME-Version: 1.0",
  'Content-Type: multipart/mixed; boundary="mix"',
  "",
  "--mix",
  'Content-Type: multipart/related; boundary="rel"',
  "",
  "--rel",
  'Content-Type: multipart/alternative; boundary="alt"',
  "",
  "--alt",
  "Content-Type: text/plain; charset=utf-8",
  "",
  "Thanks for your order.",
  "--alt",
  "Content-Type: text/html; charset=utf-8",
  "",
  '<p>Thanks <img src="cid:logo@shop"> <img src="https://tracker.shop.example/open.gif"></p>',
  "--alt--",
  "--rel",
  "Content-Type: image/png",
  "Content-ID: <logo@shop>",
  "Content-Transfer-Encoding: base64",
  "",
  PNG_BASE64,
  "--rel--",
  "--mix",
  'Content-Type: application/pdf; name="receipt.pdf"',
  'Content-Disposition: attachment; filename="receipt.pdf"',
  "Content-Transfer-Encoding: base64",
  "",
  "JVBERi0xLjQK",
  "--mix--",
  "",
].join("\r\n");

Deno.test("a mail from its original: addresses, encoded subject, thread headers, text", async () => {
  const record = await mailRecord(RECEIPT_EML);
  assertEquals([record.type, record.via, record.raw === RECEIPT_EML], ["email", "mime", true]);
  assertEquals(record.data, {
    message_id: "<m1@shop.example>",
    from: { name: "Shop Example", email: "orders@shop.example" },
    to: [{ name: "Alice", email: "alice@example.com" }, { email: "bob@example.com" }, { email: "carol@example.com" }],
    subject: "你好 Your receipt",
    date_ms: Date.UTC(2026, 11, 4, 10),
    in_reply_to: "<b@x>",
    references: ["<a@x>", "<b@x>"],
    list_id: "<news.shop.example>",
    text: "Thanks for your order.",
  });
  ndn.recordObjectFromJsonChecked("cymail", record.data);
  assertEquals(ndn.recordKey("cymail", record.data), "mail:<m1@shop.example>");
});

Deno.test("the parts stored as files: the HTML as it came, the inline picture and the attachment", async () => {
  const parts = await mailParts(RECEIPT_EML);
  assertEquals(parts.html, '<p>Thanks <img src="cid:logo@shop"> <img src="https://tracker.shop.example/open.gif"></p>');
  assertEquals(parts.full_text, null);
  assertEquals(parts.attachments.map(({ bytes, ...rest }) => ({ ...rest, bytes: bytes?.length })), [
    { name: undefined, mime: "image/png", size: 70, cid: "logo@shop", bytes: 70 },
    { name: "receipt.pdf", mime: "application/pdf", size: 9, cid: undefined, bytes: 9 },
  ]);
});

Deno.test("a long text is cut in the object and kept whole as a file; no sender gives a placeholder", async () => {
  const body = "word ".repeat(3000).trim();
  const parts = await mailParts(`Subject: long\r\nContent-Type: text/plain\r\n\r\n${body}\r\n`);
  assertEquals([Array.from(parts.data.text as string).length <= 8000, parts.full_text, parts.data.from], [true, body, { name: "(unknown sender)" }]);
});

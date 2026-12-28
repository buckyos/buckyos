// `ctx.mail`: a mail from its original (RFC 5322) as `cymail` data (CYFS 标准对象 §23), parsed mechanically with
// postal-mime (MIT-0, no dependencies; owner's Q14). With the original every field comes from it, so the same
// mail gives the same object whoever fetched it. Remote pictures of the HTML are never fetched: that would tell
// the sender the mail was opened.

import { ndn } from "buckyos";
import type { RecordDraft } from "./types.ts";

export const MAIL_TEXT_CHARS = 8000;
/** Attachments up to this size are stored; larger ones keep their name, type and size (Q10). */
export const MAX_ATTACHMENT_BYTES = 8 * 1024 * 1024;
const MAX_ATTACHMENTS = 32;
const MAX_REFERENCES = 20;

interface Address {
  name?: string;
  address?: string;
  group?: Address[];
}

/** What this file reads of a postal-mime `Email`. */
interface ParsedMail {
  from?: unknown;
  sender?: unknown;
  replyTo?: unknown;
  to?: unknown;
  cc?: unknown;
  bcc?: unknown;
  subject?: string;
  messageId?: string;
  inReplyTo?: string;
  date?: string;
  headers: { key: string; value: string }[];
  text?: string;
  html?: string;
  attachments: { filename: string | null; mimeType: string; contentId?: string; content: unknown }[];
}

type ParseMail = (raw: string, options: { attachmentEncoding: "arraybuffer" }) => Promise<ParsedMail>;

let parser: Promise<ParseMail> | undefined;

/** postal-mime, loaded when a mail is first parsed. */
function loadParser(): Promise<ParseMail> {
  // A distributed copy imports the bundle in vendor/, which has no types: the entry point is typed here.
  parser ??= import("postal-mime").then((module) => {
    const PostalMime = (module as unknown as { default: { parse: ParseMail } }).default;
    return (raw, options) => PostalMime.parse(raw, options);
  });
  return parser;
}

export interface MailParts {
  data: Record<string, unknown>;
  /** The plain text whole, when `data.text` had to be cut. */
  full_text: string | null;
  html: string | null;
  attachments: { name?: string; mime?: string; size: number; cid?: string; bytes: Uint8Array | null }[];
}

function party(address: Address | undefined) {
  if (!address) return undefined;
  const email = address.address?.trim().toLowerCase();
  const name = ndn.cleanLine(address.name, 200);
  const out = ndn.pruneEmpty({
    name: name && name.toLowerCase() !== email ? name : undefined,
    email: email && email.includes("@") ? ndn.cleanLine(email, 254) : undefined,
  });
  return Object.keys(out).length ? out : undefined;
}

const parties = (list: Address[] | undefined) =>
  (list ?? []).flatMap((a) => a.group ?? [a]).map(party).filter(Boolean).slice(0, 200);

const header = (headers: { key: string; value: string }[], key: string) =>
  headers.find((h) => h.key === key)?.value?.trim();

/** The whole of a mail: its data (no ObjIds yet) and the parts the pipeline stores as files. */
export async function mailParts(raw: string): Promise<MailParts> {
  const parse = await loadParser();
  const mail = await parse(raw, { attachmentEncoding: "arraybuffer" });
  const text = (mail.text ?? "").replace(/\r\n?/g, "\n");
  const cut = ndn.cleanPara(text, MAIL_TEXT_CHARS);
  const whole = ndn.cleanPara(text, Number.MAX_SAFE_INTEGER);
  const date = mail.date ? Date.parse(mail.date) : NaN;
  const from = party(mail.from as Address) ?? { name: "(unknown sender)" };
  const sender = party(mail.sender as Address);
  const references = (header(mail.headers, "references") ?? "").split(/\s+/).filter((r) => /^<.+>$/.test(r));
  const listId = header(mail.headers, "list-id");
  const data = ndn.pruneEmpty({
    message_id: ndn.cleanLine(mail.messageId, 998),
    from,
    sender: sender && JSON.stringify(sender) !== JSON.stringify(from) ? sender : undefined,
    reply_to: parties(mail.replyTo as Address[]),
    to: parties(mail.to as Address[]),
    cc: parties(mail.cc as Address[]),
    bcc: parties(mail.bcc as Address[]),
    subject: ndn.cleanLine(mail.subject, 998),
    date_ms: Number.isFinite(date) && date >= 0 ? date : undefined,
    in_reply_to: ndn.cleanLine(mail.inReplyTo, 998),
    references: references.slice(-MAX_REFERENCES).map((r) => ndn.cleanLine(r, 998)),
    list_id: ndn.cleanLine(listId, 998),
    text: cut,
  });
  const attachments = mail.attachments.slice(0, MAX_ATTACHMENTS).map((a) => {
    const bytes = new Uint8Array(a.content as ArrayBuffer);
    return {
      name: ndn.cleanLine(a.filename ?? undefined, 255),
      mime: ndn.cleanLine(a.mimeType, 255),
      size: bytes.length,
      cid: ndn.cleanLine(a.contentId?.replace(/^<|>$/g, ""), 998),
      bytes: bytes.length <= MAX_ATTACHMENT_BYTES ? bytes : null,
    };
  });
  return {
    data,
    full_text: whole && whole !== cut ? whole : null,
    html: mail.html ?? null,
    attachments,
  };
}

/** `ctx.mail(raw)`: the record of one mail; the pipeline stores its original, HTML and attachments. */
export async function mailRecord(raw: string): Promise<RecordDraft> {
  const { data } = await mailParts(raw);
  return { type: "email", data, raw, via: "mime" };
}

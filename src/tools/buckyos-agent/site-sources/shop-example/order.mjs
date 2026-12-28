// An order's page and its documents (args.documents: the links extract.ts found), fetched with the browser's
// cookies; a document that is a page of the shop is kept as a single-file page (MHTML).
export default async ({ page, request, args }) => {
  const response = await request.get(args.url, { maxRedirects: 0 });
  const status = response.status();
  if (status !== 200) throw Object.assign(new Error(`${args.url} asks to sign in (HTTP ${status})`), { code: "auth" });
  const documents = [];
  for (const doc of args.documents) {
    const got = await request.get(doc.url);
    const mime = (got.headers()["content-type"] ?? "").split(";")[0];
    if (mime === "text/html") {
      await page.goto(doc.url);
      const cdp = await page.context().newCDPSession(page);
      const { data } = await cdp.send("Page.captureSnapshot", { format: "mhtml" });
      documents.push({ ...doc, mime: "multipart/related", name: `${doc.name}.mhtml`, content_base64: btoa(unescape(encodeURIComponent(data))) });
    } else {
      const bytes = new Uint8Array(await got.body());
      let binary = "";
      for (const b of bytes) binary += String.fromCharCode(b);
      documents.push({ ...doc, mime, content_base64: btoa(binary) });
    }
  }
  return { url: response.url(), html: await response.text(), documents };
};

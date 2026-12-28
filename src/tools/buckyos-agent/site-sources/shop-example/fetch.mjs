// A page for the signed-in owner, with the browser's cookies; a page that sends the reader to sign in ends the run as auth.
export default async ({ request, args }) => {
  const response = await request.get(args.url, { maxRedirects: 0 });
  const status = response.status();
  if (status === 401 || status === 403 || (status >= 300 && status < 400)) {
    throw Object.assign(new Error(`${args.url} asks to sign in (HTTP ${status})`), { code: "auth" });
  }
  return { status, url: response.url(), html: await response.text() };
};

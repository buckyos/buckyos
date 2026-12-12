// src/open_app.ts
var wellFormed = (value) => {
  if (/[\x00-\x1f\x7f]/.test(value))
    return false;
  try {
    encodeURIComponent(value);
  } catch {
    return false;
  }
  return true;
};
var isAppId = (value) => typeof value === "string" && /^[\w.@-]{1,255}$/.test(value);
var isWindowPath = (value) => typeof value === "string" && value.length <= 512 && wellFormed(value);
var isZoneHost = (value) => /^[a-z0-9]([a-z0-9.-]*[a-z0-9])?(:\d{1,5})?$/i.test(value);
function isAppPath(value) {
  return typeof value === "string" && value.length <= 4096 && /^\/(?![\/\\])/.test(value) && wellFormed(value);
}
function readAppOpenRequest(value) {
  if (!value || typeof value !== "object")
    return void 0;
  const v = value;
  if (!isAppId(v.app))
    return void 0;
  const request = { app: v.app };
  if (v.zone !== void 0) {
    if (typeof v.zone !== "string" || !v.zone || v.zone.length > 255 || !wellFormed(v.zone))
      return void 0;
    request.zone = v.zone;
  }
  if (v.path !== void 0) {
    if (!isAppPath(v.path))
      return void 0;
    request.path = v.path;
  }
  if (v.window !== void 0) {
    if (!isWindowPath(v.window))
      return void 0;
    request.window = v.window;
  }
  if (v.mode !== void 0) {
    if (v.mode !== "reuse" && v.mode !== "new")
      return void 0;
    request.mode = v.mode;
  }
  return request;
}
var query = (params) => params.flatMap(([key, value]) => value === void 0 ? [] : [`${key}=${encodeURIComponent(value)}`]).join("&");
function systemAppUrl(systemOrigin, request) {
  const path = request.path === "/" ? "" : request.path?.replace(/^\/(?=[?#])/, "") ?? "";
  return new URL(`/app/${request.app}${path}`, systemOrigin).href;
}
function parseBuckyosUrl(url) {
  const match = /^buckyos:\/\/([a-z0-9-]+(?:\.[a-z0-9-]+)*)\/?(?:\?([^#]*))?(?:#.*)?$/i.exec(url.trim());
  if (!match)
    return void 0;
  const params = new URLSearchParams(match[2] ?? "");
  const version = params.get("v") ?? "";
  if (!/^[1-9]\d{0,8}$/.test(version))
    return void 0;
  return { action: match[1].toLowerCase(), version: Number(version), params };
}
var APP_OPEN_ACTION = "app.open";
function formatAppOpenUrl(link) {
  return `buckyos://${APP_OPEN_ACTION}?${query([["v", "1"], ["zone", link.zoneHost], ["app", link.app], ["path", link.path], ["window", link.window]])}`;
}
function parseAppOpenUrl(url) {
  const parsed = parseBuckyosUrl(url);
  if (!parsed || parsed.action !== APP_OPEN_ACTION || parsed.version !== 1)
    return void 0;
  const zoneHost2 = parsed.params.get("zone")?.toLowerCase();
  if (!zoneHost2 || !isZoneHost(zoneHost2))
    return void 0;
  const request = readAppOpenRequest({
    app: parsed.params.get("app") ?? void 0,
    path: parsed.params.get("path") ?? void 0,
    window: parsed.params.get("window") ?? void 0
  });
  if (!request)
    return void 0;
  return { zoneHost: zoneHost2, app: request.app, ...request.path !== void 0 ? { path: request.path } : {}, ...request.window !== void 0 ? { window: request.window } : {} };
}

// src/invoke.ts
var DEFAULT_JUMP_BASE_URL = "https://jump.buckyos.org";
var JUMP_ACTION_PATHS = Object.freeze({
  "app.install": "/sysdlg/app_installer",
  "file.saveas": "/sysdlg/saveas"
});
var encoder = new TextEncoder();
function check(ok) {
  if (!ok)
    throw new Error("Invalid BuckyOS invocation");
}
function bounded(value, max = 8192) {
  check(typeof value === "string" && !/[\u0000-\u001f\u007f\ufffd]/.test(value) && encoder.encode(value).length <= max);
  return value;
}
function normalizeZoneHostname(input) {
  if (typeof input !== "string")
    return null;
  const host = input.trim().toLowerCase().replace(/\.$/, "");
  if (!host.includes(".") || host.length > 253 || !/^[a-z0-9.-]+$/.test(host))
    return null;
  if (host.split(".").some((label) => !label || label.length > 63 || label.startsWith("-") || label.endsWith("-")))
    return null;
  try {
    return new URL("https://" + host).hostname === host ? host : null;
  } catch {
    return null;
  }
}
function zoneHost(value) {
  const host = normalizeZoneHostname(value);
  check(host && !/^(jump|share)\./.test(host) && host !== "buckyos.org" && !/^sys\.(jump|share|sys)\./.test(host));
  return host;
}
function isDialogAction(action) {
  return Object.prototype.hasOwnProperty.call(JUMP_ACTION_PATHS, action);
}
function fields(query2) {
  const result = /* @__PURE__ */ Object.create(null);
  query2.forEach((value, key) => {
    check(!(key in result));
    result[key] = bounded(value);
  });
  return result;
}
function only(p, allowed) {
  check(Object.keys(p).every((k) => allowed.includes(k)));
}
function webUrl(value) {
  check(/^https?:\/\/[^/\\\s]/i.test(bounded(value, 4096)) && !value.includes("\\"));
  const url = new URL(value);
  check(!url.username && !url.password && url.hostname);
}
function dialogParams(action, source) {
  const p = fields(source);
  check(isDialogAction(action));
  if (action === "app.install") {
    only(p, ["identifier", "ref"]);
    const id = bounded(p.identifier, 4096).trim();
    check(id && !/^(?:[/{]|pikg-stage-)/.test(id) && !(id.startsWith("eyJ") && id.split(".").length === 3));
    if (p.ref !== void 0)
      check(bounded(p.ref, 2048).trim());
  } else {
    only(p, ["url", "name", "page_url"]);
    webUrl(p.url);
    if (p.page_url !== void 0)
      webUrl(p.page_url);
    if (p.name !== void 0)
      check(bounded(p.name, 200).trim() && !/[/\\]|^\.{1,2}$/.test(p.name));
  }
  return p;
}
function zoneActionUrl(hostname, action) {
  if (!isDialogAction(action))
    return null;
  try {
    return `https://${zoneHost(hostname)}${JUMP_ACTION_PATHS[action]}`;
  } catch {
    return null;
  }
}
function zoneDialogUrl(host, action, params) {
  const base = zoneActionUrl(host, action);
  check(base);
  const query2 = new URLSearchParams(params);
  for (const key of ["zone", "v", "choose"])
    query2.delete(key);
  dialogParams(action, query2);
  return bounded(base + "?" + query2);
}
function decode(raw) {
  check(!bounded(raw).includes("#") && /^buckyos:\/\/[a-z0-9.-]+\/?\?/.test(raw));
  const parsed = parseBuckyosUrl(raw);
  check(parsed?.version === 1);
  const { action, params } = parsed;
  const { v, ...p } = fields(params);
  check(v === "1");
  if (isDialogAction(action)) {
    const { zone: zone2, choose, ...data2 } = p;
    if (zone2 !== void 0)
      zoneHost(zone2);
    check(choose === void 0 || choose === "1");
    dialogParams(action, new URLSearchParams(data2));
    return { action, params: p };
  }
  const { zone, ...data } = p;
  const targetHost = zoneHost(zone);
  switch (action) {
    case "app.open": {
      only(data, ["app", "path", "window"]);
      check(parseAppOpenUrl(raw) && !/^\.{1,2}$/.test(data.app));
      const path = bounded(data.path ?? "/", 4096).split(/[?#]/)[0];
      check(!path.includes("\\") && !path.split("/").some((part) => /^(?:\.|%2e){1,2}$/i.test(part)));
      bounded(data.window ?? "", 512);
      break;
    }
    case "share.open":
      only(data, ["token"]);
      check(!targetHost.startsWith("sys.") && data.token && /^[\w-]{1,64}$/.test(data.token));
      break;
    case "owner.reset":
      only(data, []);
      break;
    case "dialog.open": {
      const { intent, direct, ...business } = data;
      check(direct === void 0 || direct === "1");
      dialogParams(intent, new URLSearchParams(business));
      break;
    }
    default:
      throw new Error("Unsupported action");
  }
  return { action, targetHost, params: data };
}
function parseInvokeUrl(raw) {
  try {
    return decode(raw);
  } catch {
    return void 0;
  }
}
function formatInvokeUrl(action, params, targetHost) {
  let name = action;
  let values = params;
  if (targetHost !== void 0) {
    check(!("zone" in params) && !("choose" in params));
    const zone = zoneHost(targetHost);
    if (isDialogAction(action)) {
      dialogParams(action, new URLSearchParams(params));
      name = "dialog.open";
      values = { zone, intent: action, ...params };
    } else
      values = { zone, ...params };
  }
  check(!("v" in values));
  const query2 = new URLSearchParams({ v: "1", ...values });
  const raw = `buckyos://${name}?${query2}`;
  const call = decode(raw);
  if (call.action === "app.open") {
    const app = formatAppOpenUrl({ zoneHost: call.targetHost, app: values.app, path: values.path, window: values.window });
    return bounded("buckyos://app.open?" + new URLSearchParams(app.split("?")[1]));
  }
  return raw;
}
function publicOrigin(base = DEFAULT_JUMP_BASE_URL) {
  const url = new URL(base);
  check(url.protocol === "https:" && !url.username && !url.password && url.pathname === "/" && !url.search && !url.hash);
  return url.origin;
}
function buildJumpUrl(action, params, options = {}) {
  const { targetHost, jumpBase } = options;
  const raw = formatInvokeUrl(action, params, targetHost);
  if (targetHost === void 0) {
    check(isDialogAction(action));
    return bounded(`${publicOrigin(jumpBase)}/go/${action}#${raw.split("?")[1]}`);
  }
  const host = zoneHost(targetHost);
  const root = zoneHost(host.replace(/^sys\./, ""));
  check(root.length <= 248 && (action !== "dialog.open" || params.direct === "1"));
  const marker = host === root ? {} : { desktop: "sys" };
  return bounded(`https://jump.${root}/go/${action}#${new URLSearchParams({ v: "1", ...marker, ...params })}`);
}
function jumpToInvoke(raw, jumpBase) {
  const match = /^https:\/\/([^/?#]+)\/go\/([a-z0-9.-]+)#([^#]+)$/.exec(bounded(raw));
  check(match);
  const [, host, action, hash] = match;
  if ("https://" + host === publicOrigin(jumpBase)) {
    check(isDialogAction(action));
    const link = `buckyos://${action}?${hash}`;
    decode(link);
    return link;
  }
  check(host.startsWith("jump.") && host !== "jump.buckyos.org" && !host.startsWith("jump.sys."));
  const { v, desktop, ...p } = fields(new URLSearchParams(hash));
  check(v === "1" && (desktop === void 0 || desktop === "sys"));
  check(action !== "dialog.open" || p.direct === "1");
  return formatInvokeUrl(action, p, (desktop ? "sys." : "") + host.slice(5));
}
function invokeToJump(raw, jumpBase) {
  const { action, params, targetHost } = decode(raw);
  if (isDialogAction(action))
    return bounded(`${publicOrigin(jumpBase)}/go/${action}#${raw.split("?")[1]}`);
  if (action === "dialog.open" && !params.direct) {
    const { intent, ...business } = params;
    return buildJumpUrl(intent, business, { targetHost });
  }
  return buildJumpUrl(action, params, { targetHost });
}
function invokeToZoneUrl(raw, selectedHost) {
  const { action, params, targetHost } = decode(raw);
  const host = targetHost ?? zoneHost(selectedHost);
  switch (action) {
    case "app.open":
      return systemAppUrl("https://" + host, { app: params.app, path: params.path });
    case "share.open":
      return `https://share.${host}/s/${params.token}`;
    case "owner.reset":
      return `https://${host}/login#forgot-password`;
    case "dialog.open": {
      const { intent, direct, ...business } = params;
      return zoneDialogUrl(host, intent, business) + (direct ? "#direct" : "");
    }
    default:
      return zoneDialogUrl(host, action, params);
  }
}
function zoneUrlToInvoke(raw) {
  const url = new URL(bounded(raw));
  check(url.protocol === "https:" && !url.username && !url.password && !url.port && raw.startsWith(url.origin + url.pathname));
  const { hostname, pathname, search, hash } = url;
  if (hostname.startsWith("share.")) {
    const share = /^\/s\/([\w-]+)$/.exec(pathname);
    check(share && !search && !hash);
    return formatInvokeUrl("share.open", { token: share[1] }, hostname.slice(6));
  }
  if (pathname === "/login" && !search && hash === "#forgot-password")
    return formatInvokeUrl("owner.reset", {}, hostname);
  const app = /^\/app\/([^/]+)(\/.*)?$/.exec(pathname);
  if (app)
    return formatInvokeUrl("app.open", { app: app[1], path: (app[2] || "/") + search + hash }, hostname);
  const intent = Object.keys(JUMP_ACTION_PATHS).find((a) => isDialogAction(a) && JUMP_ACTION_PATHS[a] === pathname);
  check(intent && (!hash || hash === "#direct"));
  return formatInvokeUrl("dialog.open", { intent, direct: "1", ...dialogParams(intent, url.searchParams) }, hostname);
}
export {
  DEFAULT_JUMP_BASE_URL,
  JUMP_ACTION_PATHS,
  buildJumpUrl,
  dialogParams,
  formatInvokeUrl,
  invokeToJump,
  invokeToZoneUrl,
  isDialogAction,
  jumpToInvoke,
  normalizeZoneHostname,
  parseInvokeUrl,
  zoneActionUrl,
  zoneDialogUrl,
  zoneUrlToInvoke
};

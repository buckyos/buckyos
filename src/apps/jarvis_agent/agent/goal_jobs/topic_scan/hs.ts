// The owner's HomeStation and the Zone's models as this Agent reaches them, from a Goal job or from a session's shell:
// the SDK, the runtime settings and the model client of the buckyos-agent commands (`lib/runtime_config.ts`,
// `lib/model.ts`), loaded from where this machine keeps those commands, so that this directory needs no `deno.json`
// of its own. Calls go to `/kapi/homestation` with `home: <owner>` (HomeStation protocol, Agent calls). A copy of
// `goal_jobs/hs_scan/hs.ts`: each job directory is installed alone.
//
// As a command, for the goal that follows the Topics (goal skill topic_desk) and for conversations (ui_core):
//
//   deno run -A hs.ts <method> [<params as JSON> | @<file> | -]
//
// prints the result as JSON; HomeStation decides what an Agent may call (`threads.list|get|draft|create|set_follow`,
// `reading.list`, `inbox.search`, `rules.list|put|test`, …).

export interface Connection {
  /** The owner's Zone user name. */
  home: string;
  call(method: string, params?: Record<string, unknown>): Promise<unknown>;
  /** A `MeteredModel` of `lib/model.ts`: tokens logged to `OPENDAN_USAGE_LOG`, `OPENDAN_MODEL_BUDGET` kept. */
  model: { ask(request: unknown): Promise<{ text: string }>; tokens: number };
}

type Env = Record<string, string | undefined>;

const join = (...parts: string[]) => parts.join("/").replace(/\\/g, "/").replace(/\/+/g, "/");
const fileUrl = (path: string) => new URL(`file://${path.startsWith("/") ? "" : "/"}${path.replace(/\\/g, "/")}`);

function isFile(path: string): boolean {
  try {
    return Deno.statSync(path).isFile;
  } catch {
    return false;
  }
}

/**
 * Where the buckyos-agent commands are: in the agent image (`$BUCKYOS_ROOT/bin/opendan/buckyos-agent`), on a host
 * install (`$BUCKYOS_ROOT/libexec/buckyos-agent`), else in the source tree this directory is part of (development).
 */
export function toolsDir(env: Env = Deno.env.toObject()): string {
  const root = env.BUCKYOS_ROOT?.trim() || (Deno.build.os === "windows" ? "C:/buckyos" : "/opt/buckyos");
  const here = new URL(".", import.meta.url);
  const candidates = [
    join(root, "bin/opendan/buckyos-agent"),
    join(root, "libexec/buckyos-agent"),
    ...(here.protocol === "file:" ? [decodeURIComponent(new URL("../../../../../tools/buckyos-agent", here).pathname)] : []),
  ];
  const found = candidates.find((dir) => isFile(join(dir, "deno.json")) && isFile(join(dir, "lib/model.ts")));
  if (!found) throw new Error(`no buckyos-agent commands here (looked in ${candidates.join(", ")})`);
  return found;
}

/** The runtime of the Agent (its session token in the environment), and its owner's HomeStation. */
export async function connect(env: Env = Deno.env.toObject(), tools = toolsDir(env)): Promise<Connection> {
  const config = fileUrl(join(tools, "deno.json"));
  const sdkPath = JSON.parse(await Deno.readTextFile(config))?.imports?.buckyos;
  if (typeof sdkPath !== "string") throw new Error(`${config.pathname} names no buckyos SDK`);
  const sdk = await import(new URL(sdkPath, config).href);
  const { resolveRuntimeConnection } = await import(fileUrl(join(tools, "lib/runtime_config.ts")).href);
  const { aiccModel, MeteredModel, usageEnv } = await import(fileUrl(join(tools, "lib/model.ts")).href);
  const c = resolveRuntimeConnection(env);
  const home = env.HOME ?? "";
  await sdk.buckyos.initBuckyOS(c.appId, {
    appId: c.appId,
    ownerUserId: c.ownerUserId,
    runtimeType: sdk.RuntimeType.AppClient,
    zoneHost: c.zoneHost,
    defaultProtocol: c.defaultProtocol,
    sessionToken: c.sessionToken,
    privateKeySearchPaths: [env.BUCKYOS_APP_CLIENT_DIR, "/opt/buckyos/etc/.buckycli", "/opt/buckyos/etc", `${home}/.buckycli`, `${home}/.buckyos`]
      .filter((p): p is string => !!p),
    autoRenew: false,
  });
  // A key of its own signs a token that is valid from the next second on.
  if (!c.usesInjectedSession) await new Promise((r) => setTimeout(r, 1100));
  const account = await sdk.buckyos.login();
  if (!account?.session_token) throw new Error("the Agent's runtime gave no session token");
  const owner: string = sdk.buckyos.getBuckyOSConfig()?.ownerUserId ?? c.ownerUserId;
  const rpc = sdk.buckyos.getServiceRpcClient("homestation");
  return {
    home: owner,
    call: (method, params = {}) => rpc.call(method, { ...params, home: owner }),
    model: new MeteredModel(aiccModel(sdk.buckyos.getAiccClient()), usageEnv(env)),
  };
}

async function params(arg: string | undefined): Promise<Record<string, unknown>> {
  if (!arg) return {};
  const text = arg === "-"
    ? await new Response(Deno.stdin.readable).text()
    : arg.startsWith("@")
    ? await Deno.readTextFile(arg.slice(1))
    : arg;
  const value = JSON.parse(text);
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("the params are a JSON object");
  return value;
}

if (import.meta.main) {
  const [method, arg, ...rest] = Deno.args;
  const help = method === "--help" || method === "-h";
  if (!method || help || rest.length) {
    console.log("usage: deno run -A hs.ts <method> [<params as JSON> | @<file> | -]\n" +
      "Calls a method of the owner's HomeStation as this Agent (`home` is added) and prints the result as JSON.\n" +
      "e.g. hs.ts rules.list '{\"list\":\"feed\"}'  |  hs.ts rules.test @rule.json  |  hs.ts scan.pending '{\"limit\":5}'");
    Deno.exit(help ? 0 : 2);
  }
  try {
    const hs = await connect();
    console.log(JSON.stringify(await hs.call(method, await params(arg)), null, 2));
  } catch (err) {
    console.error(`hs.ts ${method}: ${(err as Error)?.message ?? err}`);
    Deno.exit(1);
  }
}

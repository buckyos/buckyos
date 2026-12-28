import { join } from "node:path";
import { createHash } from "node:crypto";
import schemas from "./rdb_upgrade_schema.json" with { type: "json" };

const [out, mode, rows, last] = Deno.args;
if (
  !out || !["offline", "progressive"].includes(mode) ||
  !["5000", "50000"].includes(rows) ||
  !(last === "2" || last === "3" && mode === "progressive")
) {
  throw Error(
    "usage: rdb_upgrade_package.ts OUT offline|progressive 5000|50000 2|3",
  );
}
const name = `luz-test-${mode}-${rows}-${last}`;
const script = await Deno.readTextFile(
  new URL("./rdb_upgrade.ts", import.meta.url),
);
const dist = new URL("./node_modules/buckyos/dist/", import.meta.url);
if (
  !(await Deno.readTextFile(new URL("node.mjs", dist))).includes(
    "prepareRdbUpgrade",
  )
) {
  throw Error("build buckyos-websdk with RDB upgrade support first");
}

for (let target = 1; target <= Number(last); target++) {
  const version = `${target}.0.0`;
  const dir = join(out, `v${target}`);
  const meta = join(dir, "dapp_meta");
  const pkg = join(dir, "script");
  const bundled = join(pkg, "node_modules/buckyos/dist");
  await Deno.mkdir(dir);
  await Deno.mkdir(meta);
  await Deno.mkdir(bundled, { recursive: true });
  for await (const file of Deno.readDir(dist)) {
    if (file.isFile && file.name.endsWith(".mjs")) {
      await Deno.copyFile(new URL(file.name, dist), join(bundled, file.name));
    }
  }
  await Deno.writeTextFile(join(pkg, "rdb_upgrade.ts"), script);
  await Deno.writeTextFile(
    join(pkg, "rdb_upgrade_schema.json"),
    JSON.stringify(schemas),
  );
  await Deno.writeTextFile(
    join(pkg, "main.ts"),
    `
import * as sdk from "./node_modules/buckyos/dist/node.mjs"
import { runRdbUpgradeSelftest } from "./rdb_upgrade.ts"
await sdk.buckyos.initBuckyOS()
await sdk.buckyos.login()
let result
const serve = () => Deno.serve({ port: Number(Deno.env.get("BUCKYOS_SERVICE_PORT")) }, () =>
  Response.json(result ?? { ready: true, verifying: true }))
result = await runRdbUpgradeSelftest(sdk, ${rows}, ${
      target === 2 && last === "3"
    }, serve)
console.log("RDB_UPGRADE " + JSON.stringify(result))
`,
  );
  const readable = Array.from({ length: target - 1 }, (_, i) => i + 1);
  const steps = readable.map((from) => ({
    from,
    to: from + 1,
    id: `split-${from}`,
    digest: "sha256:" +
      createHash("sha256").update(script).update(String(from)).digest("hex"),
  }));
  const app = {
    schema_version: 1,
    did: `did:bns:${name}.alice`,
    name,
    version,
    owner: "did:bns:alice",
    author: "did:bns:alice",
    show_name: name,
    categories: ["dapp"],
    permissions: [],
    selector_type: "single",
    service_config_tips: {
      service_endpoints: {
        www: { protocol: "http", inner_port: 3000, required: true },
      },
      rdb_instances: {
        library: {
          backend: "sqlite",
          version: target,
          partitions: ["user_data"],
          schema: { sqlite: schemas[String(target) as keyof typeof schemas] },
        },
      },
      rdb_upgrade: {
        mode,
        resources: [{
          name: "library",
          partition: "user_data",
          target,
          readable,
          steps,
        }],
      },
    },
  };
  const pikg = {
    schema_version: 1,
    output_dir: "../dapp_dist",
    pikg_file: `${name}-${version}.pikg`,
    sub_pkgs: {
      script: { required: true, source: { type: "path", path: "../script" } },
    },
  };
  await Deno.writeTextFile(
    join(meta, "app.json"),
    JSON.stringify(app, null, 2),
  );
  await Deno.writeTextFile(
    join(meta, "pikg.json"),
    JSON.stringify(pikg, null, 2),
  );
}
